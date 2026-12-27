//! Front end: source text -> ferrobol's AST, by way of cobfront.
//!
//! cobfront (git dependency, github.com/cobolverse/cobfront) reads the
//! source formats, expands COPY/REPLACE and parses into its own AST, with
//! ferrobol's dialect switched on (`Extensions::ferrobol()`). This module
//! lowers that AST to the subset `bytecode` compiles, and fails loudly on
//! anything outside it: an unsupported clause or statement is an error,
//! never ignored.
//!
//! Numbers are scaled by 100 here, as everywhere in ferrobol: a literal
//! keeps at most two fraction digits (the rest are dropped).

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

use crate::ast::*;
use cobfront::ast as cf;
use cobfront::{CopyLoader, Pos};

/// Intrinsic functions `bytecode` evaluates inside expressions.
const FUNCS: &[&str] = &[
    "LENGTH", "INTEGER", "INTEGER-PART", "MAX", "MIN", "SUM", "MEAN", "NUMVAL", "MOD",
    "REM", "ABS", "STORED-CHAR-LENGTH",
];

/// Intrinsic functions with an alphanumeric result, lowered to a hidden
/// item that statements before the one using it compute.
const STR_FUNCS: &[&str] = &["TRIM", "UPPER-CASE", "LOWER-CASE"];

type R<T> = Result<T, String>;

/// (paragraph name, statements, source line of each statement)
type Paragraphs = Vec<(String, Vec<Stmt>, Vec<u32>)>;

/// What lowering a statement needs to know about its program.
#[derive(Default)]
struct Ctx {
    /// Statements that must run before the statement being lowered: they
    /// compute the hidden items holding its intrinsic functions' results.
    pre: Vec<Stmt>,
    /// Length of each alphanumeric item, to size figurative constants.
    alnum_len: HashMap<String, usize>,
    /// Groups that end with an OCCURS DEPENDING ON table: (bytes without
    /// the table, bytes of one entry, entries at most, the DEPENDING ON
    /// item). Such a group is as long as its table is now.
    odo_group: HashMap<String, (usize, usize, usize, String)>,
    /// The statement being lowered, for errors from places with no position.
    pos: Pos,
    /// Hidden data items the statements need (a CALL literal argument's
    /// storage), appended to the program's data after its procedure.
    hidden: Vec<DataItem>,
    /// PROGRAM-IDs of the source file's units: a CALL of any other name is
    /// a call of a C function.
    units: Vec<String>,
    /// Counter for unique hidden item names.
    hidden_seq: usize,
    /// An 88 with several VALUEs is one condition per value: the first
    /// keeps the name, the others are hidden 88s listed here under it.
    cond_alts: HashMap<String, Vec<String>>,
    /// A PROCEDURE DIVISION SECTION's last paragraph, by the section's
    /// name: PERFORM of a section performs it through that paragraph.
    section_last: HashMap<String, String>,
}

/// Declare a hidden data item and return its name. Names start with `__`,
/// which no COBOL word can.
fn add_hidden(mut d: DataItem) -> String {
    CTX.with(|c| {
        let mut c = c.borrow_mut();
        c.hidden_seq += 1;
        d.name = format!("__{}{}", d.name, c.hidden_seq);
        let name = d.name.clone();
        c.hidden.push(d);
        name
    })
}

thread_local! {
    static CTX: RefCell<Ctx> = RefCell::new(Ctx::default());
}

fn cur_pos() -> Pos {
    CTX.with(|c| c.borrow().pos)
}

fn is_unit(name: &str) -> bool {
    CTX.with(|c| c.borrow().units.iter().any(|u| u.eq_ignore_ascii_case(name)))
}

/// `odo_group` for a program's data: each group whose last subordinate
/// item, at every level down, is a one-dimensional OCCURS DEPENDING ON.
fn odo_groups(data: &[DataItem]) -> HashMap<String, (usize, usize, usize, String)> {
    let parents = crate::ast::layout_parents(data);
    let mut out = HashMap::new();
    for (k, d) in data.iter().enumerate() {
        let (Some(dep), [max]) = (&d.odo, d.occurs.as_slice()) else { continue };
        let max = (*max).max(1) as usize;
        let elem = d.elem_size();
        let mut child = k;
        while let Some(p) = parents[child] {
            // the table (or the group holding it) must come last in p
            let last = (child + 1..data.len()).all(|j| {
                let mut a = parents[j];
                while let Some(x) = a {
                    if x == child {
                        return true;
                    }
                    a = parents[x];
                }
                parents[j] != Some(p)
            });
            if !last {
                break;
            }
            let len = data[p].len.max(0) as usize;
            if len < max * elem {
                break;
            }
            out.insert(data[p].name.clone(), (len - max * elem, elem, max, dep.clone()));
            child = p;
        }
    }
    out
}

/// A group item as long as its OCCURS DEPENDING ON table is now: the
/// group's bytes up to that length.
fn odo_item(name: &str) -> Option<Item> {
    let (fixed, elem, _, dep) = CTX.with(|c| c.borrow().odo_group.get(name).cloned())?;
    let len = Expr::Bin {
        op: '+',
        lhs: Box::new(Expr::Num(Dec::int(fixed as i64))),
        rhs: Box::new(Expr::Bin {
            op: '*',
            lhs: Box::new(Expr::Var(dep)),
            rhs: Box::new(Expr::Num(Dec::int(elem as i64))),
        }),
    };
    Some(Item::RefMod(RefMod { name: name.to_string(), subs: None, start: Expr::Num(Dec::int(1)), len: Some(len) }))
}

fn alnum_len(name: &str) -> Option<usize> {
    CTX.with(|c| c.borrow().alnum_len.get(name).copied())
}

fn err<T>(pos: Pos, msg: impl Into<String>) -> R<T> {
    Err(format!("line {}: {}", pos.line, msg.into()))
}

/// Parse a source file. COPY books are looked up next to it and in its
/// `copybooks/` subdirectory (then `$COBCPY`), as NAME, NAME.cpy, ...
pub fn parse_file(path: &Path) -> R<Vec<Program>> {
    let bytes =
        std::fs::read(path).map_err(|e| format!("cannot read {}: {}", path.display(), e))?;
    let text = cobfront::source::decode(&bytes);
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut loader = cobfront::FsLoader {
        include_dirs: vec![dir.join("copybooks")],
        ..Default::default()
    };
    parse_with(&text, &path.display().to_string(), &mut loader)
}

/// Parse source text that has no files around it (the browser build):
/// a COPY statement is an error.
pub fn parse_text(text: &str) -> R<Vec<Program>> {
    parse_with(text, "<source>", &mut cobfront::MemLoader::default())
}

/// Micro Focus compiler directives in the source: `$SET CONSTANT NAME
/// value` (or `NAME(value)`), and `$IF NAME = value` / `$IF NAME
/// [NOT] DEFINED`, `$ELSE`, `$END` keeping or dropping the lines between.
/// A directive line, and a dropped one, becomes an empty line, so line
/// numbers stay as written. Other `$` lines (`$SET` options) are dropped.
fn directives(text: &str) -> std::borrow::Cow<'_, str> {
    let is_dir = |l: &str| l.trim_start().starts_with('$')
        || l.chars().nth(6) == Some('$');
    if !text.lines().any(is_dir) {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut consts: HashMap<String, String> = HashMap::new();
    // per open $IF: (this branch is kept, an earlier branch was kept)
    let mut stack: Vec<(bool, bool)> = Vec::new();
    let mut out = String::with_capacity(text.len());
    let unq = |v: &str| v.trim().trim_matches(|c| c == '"' || c == '\'').to_ascii_uppercase();
    for line in text.split_inclusive('\n') {
        let nl = if line.ends_with('\n') { "\n" } else { "" };
        let live = stack.iter().all(|&(k, _)| k);
        if !is_dir(line) {
            out.push_str(if live { line } else { nl });
            continue;
        }
        let d = line.trim_start();
        let d = d[d.find('$').unwrap_or(0) + 1..].trim().to_ascii_uppercase();
        let mut w = d.split_whitespace();
        match w.next().unwrap_or("") {
            "SET" if live => {
                let rest: Vec<&str> = w.collect();
                if rest.first() == Some(&"CONSTANT") {
                    let spec = rest[1..].join(" ");
                    let (name, val) = match spec.split_once('(') {
                        Some((n, v)) => (n.trim().to_string(), v.trim_end_matches(')').to_string()),
                        None => {
                            let mut p = spec.splitn(2, ' ');
                            (p.next().unwrap_or("").to_string(), p.next().unwrap_or("").to_string())
                        }
                    };
                    consts.insert(name, unq(&val));
                }
            }
            "IF" => {
                let rest: Vec<&str> = w.collect();
                let t = match rest.as_slice() {
                    [n, "DEFINED"] => consts.contains_key(*n),
                    [n, "NOT", "DEFINED"] => !consts.contains_key(*n),
                    [n, "=", v] => consts.get(*n).is_some_and(|c| *c == unq(v)),
                    [n, "NOT", "=", v] | [n, "<>", v] => consts.get(*n).is_none_or(|c| *c != unq(v)),
                    _ => false,
                };
                stack.push((t, t));
            }
            "ELSE" => {
                if let Some(top) = stack.last_mut() {
                    *top = (!top.1, true);
                }
            }
            "END" | "END-IF" => {
                stack.pop();
            }
            _ => {}
        }
        out.push_str(nl);
    }
    std::borrow::Cow::Owned(out)
}

fn parse_with(text: &str, path: &str, loader: &mut dyn CopyLoader) -> R<Vec<Program>> {
    let text = &*directives(text);
    let opts = cobfront::Options {
        ext: cobfront::Extensions::ferrobol(),
        // bytecode reports unknown names itself, naming what it was compiling
        resolve_names: false,
        ..Default::default()
    };
    let parsed = cobfront::parse_source(text, path, loader, &opts);
    let errors: Vec<String> = parsed
        .diagnostics
        .iter()
        .filter(|d| d.severity == cobfront::Severity::Error)
        .map(|d| d.render(&parsed.pre.files))
        .collect();
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    fn names(p: &cf::Program, out: &mut Vec<String>) {
        out.push(p.name.clone());
        p.nested.iter().for_each(|n| names(n, out));
    }
    let mut units = Vec::new();
    parsed.unit.programs.iter().for_each(|p| names(p, &mut units));
    CTX.with(|c| c.borrow_mut().units = units);
    let mut out = Vec::new();
    for p in &parsed.unit.programs {
        lower_unit(p, &mut out)?;
    }
    if out.is_empty() {
        return Err("no program unit in source".into());
    }
    Ok(out)
}

/// A program and the programs nested in it, in source order.
fn lower_unit(p: &cf::Program, out: &mut Vec<Program>) -> R<()> {
    out.push(lower_program(p)?);
    for n in &p.nested {
        lower_unit(n, out)?;
    }
    Ok(())
}

fn lower_program(p: &cf::Program) -> R<Program> {
    CTX.with(|c| { let mut c = c.borrow_mut(); c.cond_alts.clear(); c.section_last.clear(); });
    if p.is_function {
        return err(p.pos, format!("FUNCTION-ID {} is not supported", p.name));
    }
    let d = &p.data;
    if let Some((name, _)) = d.other_sections.first() {
        return err(p.pos, format!("{} SECTION is not supported", name));
    }
    if !d.local_storage.is_empty() {
        return err(
            d.local_storage[0].pos,
            "LOCAL-STORAGE SECTION is not supported",
        );
    }
    if !d.screen.is_empty() {
        return err(d.screen[0].pos, "SCREEN SECTION is not supported");
    }

    // Data items in source order, section by section (a section's position is
    // its first entry's; one that starts in a copybook goes last).
    let mut segments: Vec<(Pos, Vec<DataItem>)> = Vec::new();
    let mut files = Vec::new();
    for fd in &d.files {
        let (item, decl) = lower_fd(fd, &p.environment)?;
        segments.push((fd.pos, vec![item]));
        files.push(decl);
    }
    let mut index_names = Vec::new();
    for sect in [&d.working_storage, &d.linkage] {
        if let Some(first) = sect.first() {
            let mut items = Vec::new();
            for it in sect {
                lower_data(it, &mut items, &mut index_names, false)?;
            }
            segments.push((first.pos, items));
        }
    }
    let key = |p: &Pos| {
        if p.file == 0 {
            (p.line, p.col)
        } else {
            (u32::MAX, 0)
        }
    };
    segments.sort_by_key(|(p, _)| key(p));
    let mut data: Vec<DataItem> = segments.into_iter().flat_map(|(_, v)| v).collect();
    assign_group_sizes(&mut data);
    // INDEXED BY names are plain numeric items (SET lowers to MOVE/ADD/SUBTRACT)
    for name in index_names {
        data.push(plain_item(&name, 1, false, 9, 0, None));
    }
    CTX.with(|c| {
        let mut c = c.borrow_mut();
        c.alnum_len = data
            .iter()
            .filter(|d| d.alnum && d.level != 88)
            .map(|d| (d.name.clone(), d.len.max(0) as usize))
            .collect();
        c.odo_group = odo_groups(&data);
    });

    CTX.with(|c| c.borrow_mut().hidden.clear());
    let (paragraphs, linkage) = match &p.procedure {
        Some(pd) => {
            let linkage = if pd.using.is_empty() {
                d.linkage
                    .iter()
                    .filter(|it| it.level == 1)
                    .filter_map(|it| it.name.clone())
                    .collect()
            } else {
                let mut v = Vec::new();
                for u in &pd.using {
                    plain_name(&u.name)?;
                    v.push(u.name.name.clone());
                }
                v
            };
            if let Some(r) = &pd.returning {
                return err(r.pos, "PROCEDURE DIVISION RETURNING is not supported");
            }
            (lower_procedure(pd)?, linkage)
        }
        None => (
            vec![("MAIN".to_string(), Vec::new(), Vec::new())],
            Vec::new(),
        ),
    };
    data.extend(CTX.with(|c| std::mem::take(&mut c.borrow_mut().hidden)));
    Ok(Program {
        program_id: p.name.clone(),
        data,
        files,
        paragraphs,
        linkage,
        initial: p.attributes.iter().any(|a| a.eq_ignore_ascii_case("INITIAL")),
        collate: collating_sequence(&p.environment, p.pos)?,
    })
}

/// The weights PROGRAM COLLATING SEQUENCE IS name gives, from SPECIAL-NAMES
/// ALPHABET name IS ...: the characters listed (a literal, `a THRU b`, or
/// a number for the character at that position, 1 for X"00") come first,
/// in that order, and the rest after them in their own order.
fn collating_sequence(env: &cf::Environment, pos: Pos) -> R<Option<Vec<u8>>> {
    let words = |t: &str| -> Vec<String> {
        // words, and literals with their quotes
        let mut v = Vec::new();
        let mut cs = t.chars().peekable();
        while let Some(&c) = cs.peek() {
            if c.is_whitespace() || c == ',' || c == ';' {
                cs.next();
            } else if c == '"' || c == '\'' {
                let mut w = String::new();
                w.push(cs.next().unwrap());
                for d in cs.by_ref() {
                    w.push(d);
                    if d == c {
                        break;
                    }
                }
                v.push(w);
            } else {
                let mut w = String::new();
                while let Some(&d) = cs.peek() {
                    if d.is_whitespace() || d == ',' || d == ';' {
                        break;
                    }
                    w.push(d.to_ascii_uppercase());
                    cs.next();
                }
                v.push(w);
            }
        }
        v
    };
    let Some(oc) = &env.object_computer else { return Ok(None) };
    let ow = words(oc);
    let Some(k) = ow.iter().position(|w| w == "SEQUENCE") else { return Ok(None) };
    let name = match ow.get(k + 1).map(String::as_str) {
        Some("IS") => ow.get(k + 2),
        _ => ow.get(k + 1),
    };
    let Some(name) = name else { return Ok(None) };
    let def = env.special_names.other.iter().map(|o| words(o))
        .find(|w| w.first().map(String::as_str) == Some("ALPHABET") && w.get(1) == Some(name));
    let Some(def) = def else {
        return err(pos, format!("PROGRAM COLLATING SEQUENCE {}: no ALPHABET {}", name, name));
    };
    let mut rest = &def[2..];
    if rest.first().map(String::as_str) == Some("IS") {
        rest = &rest[1..];
    }
    let one = |w: &str| -> R<Vec<u8>> {
        if (w.starts_with('"') || w.starts_with('\'')) && w.len() >= 2 {
            Ok(w[1..w.len() - 1].bytes().collect())
        } else if let Ok(n) = w.parse::<u32>() {
            match n {
                1..=256 => Ok(vec![(n - 1) as u8]),
                _ => err(pos, format!("ALPHABET position {} is not 1 to 256", n)),
            }
        } else {
            err(pos, format!("ALPHABET {} {} is not supported", name, w))
        }
    };
    match rest {
        [w] if matches!(w.as_str(), "NATIVE" | "STANDARD-1" | "STANDARD-2" | "ASCII") => return Ok(None),
        _ => {}
    }
    let mut order: Vec<u8> = Vec::new();
    let mut i = 0;
    while i < rest.len() {
        let w = &rest[i];
        if w == "ALSO" {
            return err(pos, format!("ALPHABET {} ... ALSO is not supported", name));
        }
        let a = one(w)?;
        if matches!(rest.get(i + 1).map(String::as_str), Some("THRU" | "THROUGH")) {
            let b = one(rest.get(i + 2).map(String::as_str).unwrap_or(""))?;
            let (&[x], &[y]) = (a.as_slice(), b.as_slice()) else {
                return err(pos, format!("ALPHABET {}: THRU needs one character on each side", name));
            };
            if x <= y { order.extend(x..=y) } else { order.extend((y..=x).rev()) }
            i += 3;
        } else {
            order.extend(a);
            i += 1;
        }
    }
    let mut w = vec![0u8; 256];
    let mut seen = [false; 256];
    let mut rank = 0usize;
    for c in order.into_iter().chain(0..=255u8) {
        if !seen[c as usize] {
            seen[c as usize] = true;
            w[c as usize] = rank as u8;
            rank += 1;
        }
    }
    Ok(Some(w))
}

// ---------------------------------------------------------------- data

fn plain_item(
    name: &str,
    level: u8,
    alnum: bool,
    int_digits: i32,
    dec_digits: i32,
    value: Option<Item>,
) -> DataItem {
    DataItem {
        name: name.to_string(),
        level,
        alnum,
        int_digits,
        dec_digits,
        len: if alnum {
            int_digits
        } else {
            int_digits + dec_digits
        },
        rtrim: false,
        value,
        cond88: None,
        occurs: Vec::new(),
        odo: None,
        any_length: false,
        redefines: None,
        comp3: false,
        signed: false,
        usage: Usage::Display,
        bin_bytes: 0,
        group: false,
        external: false,
    }
}

/// Clauses ferrobol has no storage model for.
fn unsupported_clauses(it: &cf::DataItem) -> Option<&'static str> {
    if it.justified {
        Some("JUSTIFIED")
    } else if it.blank_when_zero {
        Some("BLANK WHEN ZERO")
    } else if it.synchronized {
        Some("SYNCHRONIZED")
    } else if it.global {
        Some("GLOBAL")
    } else if it.based {
        Some("BASED")
    } else if it.sign.is_some() {
        Some("SIGN")
    } else if it.false_value.is_some() {
        Some("VALUE ... FALSE")
    } else if it.constant.is_some() {
        Some("CONSTANT")
    } else {
        None
    }
}

/// `in_external`: the item is part of an EXTERNAL record, so it is shared
/// storage too.
fn lower_data(
    it: &cf::DataItem,
    out: &mut Vec<DataItem>,
    index_names: &mut Vec<String>,
    in_external: bool,
) -> R<()> {
    let name = it.name.clone().unwrap_or_else(|| "FILLER".to_string());
    if it.level == 66 || it.renames.is_some() {
        return err(
            it.pos,
            format!("66-level RENAMES ({}) is not supported", name),
        );
    }
    if it.level == 88 {
        if it.condition_any || it.condition_values.len() <= 1 {
            out.push(lower_88(it, &name, None)?);
            return Ok(());
        }
        // VALUES a b c: a condition per value, true when any is
        let mut alts = Vec::new();
        for (k, cv) in it.condition_values.iter().enumerate() {
            let n = if k == 0 { name.clone() } else { format!("__88{}~{}", k, name) };
            out.push(lower_88(it, &n, Some(cv))?);
            if k > 0 {
                alts.push(n);
            }
        }
        CTX.with(|c| c.borrow_mut().cond_alts.insert(name.clone(), alts));
        return Ok(());
    }
    if let Some(c) = unsupported_clauses(it) {
        return err(it.pos, format!("{} clause on {} is not supported", c, name));
    }
    let any_length = it.other.iter().any(|o| o == "ANY LENGTH");
    if let Some(o) = it.other.iter().find(|o| *o != "ANY LENGTH") {
        return err(it.pos, format!("{} clause on {} is not supported", o, name));
    }
    if any_length
        && !matches!(&it.picture, Some(p) if p.category == cf::PicCategory::Alphanumeric)
    {
        return err(
            it.pos,
            format!("ANY LENGTH on {} is supported on PIC X items only", name),
        );
    }

    let mut alnum = false;
    let mut signed = false;
    let mut int_digits = 0;
    let mut dec_digits = 0;
    if let Some(pic) = &it.picture {
        match pic.category {
            cf::PicCategory::Numeric => {
                if pic.scale < 0 || pic.scale as u32 > pic.digits {
                    return err(
                        it.pos,
                        format!("PICTURE {} (P scaling) is not supported", pic.text),
                    );
                }
                // more than two decimal places parse, but values keep two
                // (numbers are scaled by 100: README, Limits)
                int_digits = (pic.digits as i32) - pic.scale;
                dec_digits = pic.scale;
                signed = pic.signed;
            }
            cf::PicCategory::Alphanumeric => {
                alnum = true;
                int_digits = pic.size as i32;
            }
            _ => {
                return err(
                    it.pos,
                    format!(
                        "PICTURE {} of {} is not supported (only 9, S, V and X pictures)",
                        pic.text, name
                    ),
                );
            }
        }
    }
    let usage = match &it.usage {
        None | Some(cf::Usage::Display) | Some(cf::Usage::Index) => Usage::Display,
        Some(cf::Usage::Binary) => Usage::BinBig,
        Some(cf::Usage::NativeBinary { .. }) | Some(cf::Usage::FixedBinary { .. }) => {
            Usage::BinNative
        }
        Some(cf::Usage::Packed) | Some(cf::Usage::PackedUnsigned) => Usage::Packed,
        Some(u) => {
            return err(
                it.pos,
                format!("USAGE {:?} of {} is not supported", u, name),
            );
        }
    };
    let comp3 = match &it.usage {
        None | Some(cf::Usage::Display) | Some(cf::Usage::Index) => false,
        Some(cf::Usage::Binary)
        | Some(cf::Usage::NativeBinary { .. })
        | Some(cf::Usage::FixedBinary { .. }) => false,
        Some(cf::Usage::Packed) | Some(cf::Usage::PackedUnsigned) => true,
        Some(u) => {
            return err(
                it.pos,
                format!("USAGE {:?} of {} is not supported", u, name),
            );
        }
    };

    // BINARY-CHAR/SHORT/LONG/DOUBLE carry their size in the USAGE, not a PICTURE
    let mut sized_by_usage = false;
    let mut bin_bytes = 0;
    if let (None, Some(cf::Usage::FixedBinary { word, signed: sg })) = (&it.picture, &it.usage) {
        // digits: enough for the type's range (2^63-1 has 19, 2^64-1 has
        // 20). Values are i64 scaled by 100, so a 64-bit item holds up to
        // about 9.2e16 here (README, Limits).
        (int_digits, bin_bytes) = match (word.as_str(), *sg) {
            ("BINARY-CHAR", _) => (3, 1),
            ("BINARY-SHORT" | "SIGNED-SHORT" | "UNSIGNED-SHORT", _) => (5, 2),
            ("BINARY-LONG" | "SIGNED-INT" | "UNSIGNED-INT", _) => (10, 4),
            ("BINARY-DOUBLE" | "BINARY-C-LONG" | "SIGNED-LONG", true) => (19, 8),
            ("BINARY-DOUBLE" | "BINARY-C-LONG" | "UNSIGNED-LONG", _) => (20, 8),
            (w, _) => return err(it.pos, format!("USAGE {} of {} is not supported", w, name)),
        };
        signed = *sg;
        sized_by_usage = true;
    }
    // COMP-5 holds what its bytes hold, not just the PICTURE's digits;
    // COMP-X is unsigned big-endian binary, an X picture giving its bytes
    let mut usage = usage;
    if let Some(cf::Usage::NativeBinary { word }) = &it.usage {
        let w = word.to_ascii_uppercase();
        let x = w == "COMP-X" || w == "COMPUTATIONAL-X";
        let five = w == "COMP-5" || w == "COMPUTATIONAL-5";
        if x || five {
            let bytes = if alnum {
                int_digits
            } else {
                match int_digits + dec_digits {
                    0..=2 => 1,
                    3..=4 => 2,
                    5..=9 => 4,
                    _ => 8,
                }
            };
            if !matches!(bytes, 1 | 2 | 4 | 8) {
                return err(it.pos, format!("USAGE {} of {} needs 1, 2, 4 or 8 bytes", word, name));
            }
            if x {
                alnum = false;
                signed = false;
                dec_digits = 0;
                usage = Usage::BinBig;
            }
            let full = match (bytes, signed) {
                (1, _) => 3,
                (2, _) => 5,
                (4, _) => 10,
                (_, true) => 19,
                _ => 20,
            };
            int_digits = full - dec_digits;
            bin_bytes = bytes;
        }
    }
    let len_hint = if alnum { int_digits } else { 0 };
    let value = match &it.value {
        None => None,
        Some(v) => data_value(v, alnum, len_hint, it.pos)?,
    };
    // a group: no PICTURE, no USAGE that sizes it, subordinate items; its
    // storage is theirs (sized when the data is laid out)
    let group = it.picture.is_none()
        && !sized_by_usage
        && it.children.iter().any(|c| c.level != 88);
    if group {
        alnum = true;
        int_digits = 0;
    } else if it.picture.is_none() && !sized_by_usage {
        // no PICTURE (an item described by its VALUE)
        match &value {
            Some(Item::Str(s)) => {
                alnum = true;
                int_digits = s.chars().count() as i32;
            }
            Some(Item::Hex(b)) => {
                alnum = true;
                int_digits = b.len() as i32;
            }
            _ => {
                int_digits = 9;
                dec_digits = 2;
            }
        }
    }
    if comp3 && alnum {
        return err(
            it.pos,
            "USAGE COMP-3 requires a numeric PIC — an alphanumeric item cannot be packed",
        );
    }

    let mut occurs = Vec::new();
    let mut odo = None;
    for o in it.occurs.iter().chain(it.inner_occurs.iter()) {
        let dim = o.max.max(o.min);
        if dim < 1 {
            return err(it.pos, format!("bad OCCURS count on {}", name));
        }
        occurs.push(dim as i32);
        if let Some(dep) = &o.depending_on {
            plain_name(dep)?;
            odo = Some(dep.name.clone());
        }
        index_names.extend(o.indexed_by.iter().cloned());
    }
    if odo.is_some() && occurs.len() > 1 {
        return err(
            it.pos,
            "DEPENDING ON is not supported on nested (multi-dimensional) tables yet",
        );
    }

    let mut d = plain_item(&name, it.level, alnum, int_digits, dec_digits, value);
    d.occurs = occurs;
    d.odo = odo;
    d.any_length = any_length;
    d.redefines = it.redefines.clone();
    d.comp3 = comp3;
    d.signed = signed;
    d.usage = usage;
    d.bin_bytes = bin_bytes;
    d.group = group;
    d.external = in_external || it.external;
    if it.external && it.external_name.is_some() {
        return err(it.pos, format!("EXTERNAL AS on {} is not supported", name));
    }
    let external = d.external;
    out.push(d);
    for c in &it.children {
        lower_data(c, out, index_names, external)?;
    }
    Ok(())
}

/// A VALUE clause. Figurative constants fill an alphanumeric item; on a
/// numeric item (or a group, which is numeric here) only ZERO means anything,
/// and the others leave the default, as they always have.
fn data_value(v: &cf::Value, alnum: bool, len: i32, pos: Pos) -> R<Option<Item>> {
    let fill = |c: char| -> Option<Item> {
        if alnum {
            Some(Item::Str(c.to_string().repeat(len.max(1) as usize)))
        } else {
            None
        }
    };
    Ok(match v {
        cf::Value::Literal { lit } => Some(literal_item(lit, pos)?),
        cf::Value::Figurative { fig, all: _ } => match fig {
            cf::Figurative::Zero => Some(Item::Num(Dec::ZERO)),
            cf::Figurative::Space => fill(' '),
            // raw bytes: as a Str, the native backend would store U+00FF as
            // two UTF-8 bytes
            cf::Figurative::HighValue if alnum => Some(Item::Hex(vec![0xFF; len.max(1) as usize])),
            cf::Figurative::HighValue => None,
            cf::Figurative::LowValue => fill('\0'),
            cf::Figurative::Quote => fill('"'),
            cf::Figurative::Null => return err(pos, "VALUE NULL is not supported"),
        },
        cf::Value::AllLiteral { lit } => {
            if !alnum || lit.value.is_empty() {
                return err(
                    pos,
                    format!("VALUE ALL {} needs an alphanumeric PICTURE", lit.text),
                );
            }
            Some(all_fill(lit, len as usize, pos)?)
        }
    })
}

/// `ALL literal` repeated to fill `n` characters. A hex literal repeats the
/// bytes it stands for, not its hex digits.
fn all_fill(lit: &cf::Literal, n: usize, pos: Pos) -> R<Item> {
    if lit.kind == cf::LitKind::Hex {
        let b = hex_bytes(lit, pos)?;
        if b.is_empty() {
            return err(pos, format!("ALL {} needs at least one byte", lit.text));
        }
        return Ok(Item::Hex(b.iter().copied().cycle().take(n).collect()));
    }
    Ok(Item::Str(lit.value.chars().cycle().take(n).collect()))
}

fn lower_88(it: &cf::DataItem, name: &str, one: Option<&cf::CondValue>) -> R<DataItem> {
    let mut spec = Cond88Spec {
        any: it.condition_any,
        lo: None,
        hi: None,
        sval: None,
    };
    if !it.condition_any {
        let cv = match one {
            Some(cv) => cv,
            None if it.condition_values.len() == 1 => &it.condition_values[0],
            None => return err(it.pos, format!("88 {} has no VALUE", name)),
        };
        let num = |v: &cf::Value| -> R<Option<Dec>> {
            match v {
                cf::Value::Literal { lit } if lit.kind == cf::LitKind::Numeric => {
                    Ok(Some(scaled(lit, it.pos)?))
                }
                cf::Value::Figurative {
                    fig: cf::Figurative::Zero,
                    ..
                } => Ok(Some(Dec::ZERO)),
                _ => Ok(None),
            }
        };
        match (num(&cv.from)?, &cv.from) {
            (Some(n), _) => {
                spec.lo = Some(n);
                spec.hi = Some(n);
            }
            (None, cf::Value::Literal { lit }) if lit.kind == cf::LitKind::Alphanumeric => {
                spec.sval = Some(lit.value.clone());
            }
            _ => return err(it.pos, format!("88 {}: unsupported VALUE", name)),
        }
        if let Some(t) = &cv.thru {
            match (num(t)?, spec.lo) {
                (Some(n), Some(_)) => spec.hi = Some(n),
                _ => return err(it.pos, format!("88 {}: THRU needs numeric bounds", name)),
            }
        }
    }
    let mut d = plain_item(name, 88, false, 0, 0, None);
    d.cond88 = Some(spec);
    Ok(d)
}

/// An FD becomes one flat alphanumeric record area; its subordinate fields
/// only size it.
fn lower_fd(fd: &cf::FileDescription, env: &cf::Environment) -> R<(DataItem, FileDecl)> {
    if fd.sort {
        return err(fd.pos, format!("SD {} is not supported", fd.name));
    }
    let rec = match fd.records.as_slice() {
        [r] => r,
        [] => {
            return err(
                fd.pos,
                format!("file {} has no record description", fd.name),
            );
        }
        _ => {
            return err(
                fd.pos,
                format!("file {}: only one record description is supported", fd.name),
            );
        }
    };
    let rec_name = match &rec.name {
        Some(n) => n.clone(),
        None => return err(rec.pos, "file record has no name"),
    };
    fn size(it: &cf::DataItem) -> u32 {
        if it.level == 88 {
            return 0;
        }
        let own = match &it.picture {
            Some(p) => p.size,
            None => it.children.iter().map(size).sum(),
        };
        let times: u32 = it
            .occurs
            .iter()
            .chain(it.inner_occurs.iter())
            .map(|o| o.max.max(o.min).max(1))
            .product();
        own * times
    }
    let len = size(rec) as i32;
    if len <= 0 {
        return err(
            rec.pos,
            format!(
                "record '{}' has zero length — give it a PIC clause",
                rec_name
            ),
        );
    }
    // STATUS on the FD (ferrobol's form) or FILE STATUS on the SELECT
    let select = env.files.iter().find(|s| s.name == fd.name);
    let status = fd.file_status.as_ref().or_else(|| select.and_then(|s| s.file_status.as_ref()));
    let status = match status {
        Some(id) => {
            plain_name(id)?;
            Some(id.name.clone())
        }
        None => None,
    };
    let item = plain_item(&rec_name, 1, true, len, 0, None);
    Ok((
        item,
        FileDecl {
            name: fd.name.clone(),
            record: rec_name,
            status,
            path: select.and_then(|s| s.assign.first())
                .filter(|a| a.len() >= 2 && (a.starts_with('"') || a.starts_with('\'')))
                .map(|a| a[1..a.len() - 1].to_string()),
            line: select.is_some_and(|s| s.organization == cf::Organization::LineSequential),
            depending: match &fd.record_depending {
                Some(id) => Some(plain_name(id)?.to_string()),
                None => None,
            },
        },
    ))
}

// ---------------------------------------------------------------- literals

/// A numeric literal, with its own decimal places (at most 18 digits).
fn scaled(lit: &cf::Literal, pos: Pos) -> R<Dec> {
    if lit.kind != cf::LitKind::Numeric {
        return err(
            pos,
            format!("expected a numeric literal, found {}", lit.text),
        );
    }
    let v = lit.value.as_str();
    let (neg, v) = match v.as_bytes().first() {
        Some(b'-') => (true, &v[1..]),
        Some(b'+') => (false, &v[1..]),
        _ => (false, v),
    };
    let (ip, fp) = v.split_once('.').unwrap_or((v, ""));
    let ip = ip.trim_start_matches('0');
    let digits = format!("{}{}", ip, fp);
    if digits.len() > 18 || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return err(
            pos,
            format!("numeric literal {} is too large (18 digits at most)", lit.text),
        );
    }
    let m: i64 = if digits.is_empty() { 0 } else {
        digits.parse().map_err(|_| format!("line {}: bad numeric literal {}", pos.line, lit.text))?
    };
    Ok(Dec { m: if neg { -m } else { m }, s: fp.len() as i32 })
}

fn hex_bytes(lit: &cf::Literal, pos: Pos) -> R<Vec<u8>> {
    let h = lit.value.as_bytes();
    if !h.len().is_multiple_of(2) || !h.iter().all(|c| c.is_ascii_hexdigit()) {
        return err(
            pos,
            format!(
                "hex literal {} needs an even number of hex digits",
                lit.text
            ),
        );
    }
    Ok(h.chunks(2)
        .map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap(), 16).unwrap())
        .collect())
}

fn literal_item(lit: &cf::Literal, pos: Pos) -> R<Item> {
    match lit.kind {
        cf::LitKind::Numeric => Ok(Item::Num(scaled(lit, pos)?)),
        cf::LitKind::Alphanumeric => Ok(Item::Str(lit.value.clone())),
        cf::LitKind::Hex => Ok(Item::Hex(hex_bytes(lit, pos)?)),
        _ => err(pos, format!("literal {} is not supported", lit.text)),
    }
}

// ---------------------------------------------------------------- operands

/// An unqualified, unsubscripted, whole-item reference.
fn plain_name(id: &cf::Ident) -> R<&str> {
    if !id.qualifiers.is_empty() {
        return err(
            id.pos,
            format!(
                "qualified name {} OF {} is not supported",
                id.name,
                id.qualifiers.join(" OF ")
            ),
        );
    }
    if id.refmod.is_some() {
        return err(
            id.pos,
            format!("reference modification of {} is not supported", id.name),
        );
    }
    if !id.subscripts.is_empty() {
        return err(id.pos, format!("{} cannot be subscripted here", id.name));
    }
    Ok(&id.name)
}

/// A reference that may be subscripted: (name, subscripts or None).
fn ident_ref(id: &cf::Ident) -> R<(String, Option<Vec<Expr>>)> {
    if !id.qualifiers.is_empty() || id.refmod.is_some() {
        plain_name(id)?;
    }
    ident_subs(id)
}

/// The name and subscripts of a reference, its reference modification
/// left to the caller.
fn ident_subs(id: &cf::Ident) -> R<(String, Option<Vec<Expr>>)> {
    if !id.qualifiers.is_empty() {
        plain_name(id)?;
    }
    if id.subscripts.is_empty() {
        return Ok((id.name.clone(), None));
    }
    let mut v = Vec::new();
    for s in &id.subscripts {
        match s {
            cf::Subscript::Expr { expr } => v.push(lower_expr(expr)?),
            cf::Subscript::All => return err(id.pos, format!("{}(ALL) is not supported", id.name)),
        }
    }
    Ok((id.name.clone(), Some(v)))
}

/// (start, length) of a reference modification, lowered.
fn refmod_parts(r: &cf::RefMod) -> R<(Expr, Option<Expr>)> {
    let start = lower_expr(&r.start)?;
    let len = match &r.length {
        Some(l) => Some(lower_expr(l)?),
        None => None,
    };
    Ok((start, len))
}

fn ident_item(id: &cf::Ident) -> R<Item> {
    if let Some(r) = &id.refmod {
        let (name, subs) = ident_subs(id)?;
        let (start, len) = refmod_parts(r)?;
        return Ok(Item::RefMod(RefMod { name, subs, start, len }));
    }
    Ok(match ident_ref(id)? {
        (n, None) => Item::Var(n),
        (n, Some(s)) => Item::Sub(n, s),
    })
}

fn operand_pos(op: &cf::Operand) -> Pos {
    match op {
        cf::Operand::Ident { ident }
        | cf::Operand::LengthOf { ident }
        | cf::Operand::AddressOf { ident } => ident.pos,
        _ => Pos::default(),
    }
}

/// A figurative constant as `n` characters (`n` is the length of what it
/// is moved to or compared with, when that is known).
fn figurative(fig: cf::Figurative, n: usize, pos: Pos) -> R<Item> {
    let c = match fig {
        cf::Figurative::Zero => return Ok(Item::Num(Dec::ZERO)),
        cf::Figurative::Space => ' ',
        // raw bytes: as a Str, the native backend would store U+00FF as two
        // UTF-8 bytes
        cf::Figurative::HighValue => return Ok(Item::Hex(vec![0xFF; n.max(1)])),
        cf::Figurative::LowValue => '\u{0}',
        cf::Figurative::Quote => '"',
        cf::Figurative::Null => return err(pos, "NULL is not supported"),
    };
    Ok(Item::Str(c.to_string().repeat(n.max(1))))
}

/// The length a figurative constant takes next to this operand.
fn fig_len_for(op: &cf::Operand) -> Option<usize> {
    match op {
        // a slice is as long as its literal length, not its whole item
        cf::Operand::Ident { ident } => match &ident.refmod {
            Some(r) => match r.length.as_deref() {
                Some(cf::Expr::Operand { operand: cf::Operand::Literal { lit } })
                    if lit.kind == cf::LitKind::Numeric => lit.value.parse().ok(),
                _ => None,
            },
            None => alnum_len(&ident.name),
        },
        _ => None,
    }
}

fn expr_operand(e: &cf::Expr) -> Option<&cf::Operand> {
    match e {
        cf::Expr::Operand { operand } => Some(operand),
        _ => None,
    }
}

/// An operand, with a figurative constant `n` characters long.
fn item_len(op: &cf::Operand, pos: Pos, n: usize) -> R<Item> {
    match op {
        cf::Operand::Figurative { fig } => figurative(*fig, n, pos),
        _ => item(op, pos),
    }
}

fn item(op: &cf::Operand, pos: Pos) -> R<Item> {
    match op {
        cf::Operand::Ident { ident } => ident_item(ident),
        cf::Operand::Literal { lit } => literal_item(lit, pos),
        // ten characters when nothing says how many
        cf::Operand::Figurative { fig } => figurative(*fig, 10, pos),
        cf::Operand::AllLiteral { lit } => {
            err(pos, format!("ALL {} is not supported here", lit.text))
        }
        cf::Operand::Function { call } => fn_item(call, pos),
        cf::Operand::LengthOf { ident } => err(ident.pos, "LENGTH OF is not supported"),
        cf::Operand::AddressOf { ident } => err(ident.pos, "ADDRESS OF is not supported"),
    }
}

/// An arithmetic operand: a number or an unsubscripted numeric item.
fn arith_operand(op: &cf::Operand, pos: Pos) -> R<Operand> {
    match item(op, pos)? {
        Item::Num(n) => Ok(Operand::Num(n)),
        Item::Var(v) => Ok(Operand::Var(v)),
        Item::Sub(n, _) => err(
            pos,
            format!("subscripted operand {}(...) is not supported here", n),
        ),
        _ => err(pos, "expected a number or a numeric item"),
    }
}

fn round_mode(m: &str, pos: Pos) -> R<RoundMode> {
    Ok(match m.to_ascii_uppercase().as_str() {
        "AWAY-FROM-ZERO" => RoundMode::AwayFromZero,
        "NEAREST-AWAY-FROM-ZERO" => RoundMode::NearestAwayFromZero,
        "NEAREST-EVEN" => RoundMode::NearestEven,
        "NEAREST-TOWARD-ZERO" => RoundMode::NearestTowardZero,
        "TOWARD-GREATER" => RoundMode::TowardGreater,
        "TOWARD-LESSER" => RoundMode::TowardLesser,
        "TRUNCATION" => RoundMode::Truncation,
        _ => return err(pos, format!("ROUNDED MODE IS {} is not supported", m)),
    })
}

/// A target that may be a table element.
fn target_ref(t: &cf::Target) -> R<(String, Option<Vec<Expr>>)> {
    if t.rounded.as_ref().is_some_and(|r| r.mode.is_some()) {
        return err(t.ident.pos, "ROUNDED MODE is supported on COMPUTE only");
    }
    ident_ref(&t.ident)
}

/// An item, or a table element, as an expression.
fn ref_expr(var: &str, sub: &Option<Vec<Expr>>) -> Expr {
    match sub {
        None => Expr::Var(var.to_string()),
        Some(s) => Expr::Subscript { name: var.to_string(), indexes: s.clone() },
    }
}

fn bin(op: char, a: Expr, b: Expr) -> Expr {
    Expr::Bin { op, lhs: Box::new(a), rhs: Box::new(b) }
}

fn operand_expr(o: &cf::Operand) -> R<Expr> {
    lower_expr(&cf::Expr::Operand { operand: o.clone() })
}

/// Does an ADD, SUBTRACT, MULTIPLY or DIVIDE name a table element, so
/// that it has to be done as a COMPUTE?
fn needs_compute(operands: &[cf::Operand], targets: &[&[cf::Target]]) -> bool {
    let sub_op = |o: &cf::Operand| matches!(o, cf::Operand::Ident { ident } if !ident.subscripts.is_empty());
    operands.iter().any(sub_op)
        || targets.iter().any(|ts| ts.iter().any(|t| !t.ident.subscripts.is_empty()))
}

fn target_name(t: &cf::Target) -> R<String> {
    if t.rounded.as_ref().is_some_and(|r| r.mode.is_some()) {
        return err(t.ident.pos, "ROUNDED MODE is supported on COMPUTE only");
    }
    Ok(plain_name(&t.ident)?.to_string())
}

fn lower_expr(e: &cf::Expr) -> R<Expr> {
    match e {
        cf::Expr::Operand { operand } => {
            let pos = operand_pos(operand);
            match operand {
                cf::Operand::Function { call } => {
                    if STR_FUNCS.contains(&call.name.as_str()) {
                        // an alphanumeric result, as the argument of LENGTH,
                        // NUMVAL, ...: its hidden item
                        return match fn_item(call, pos)? {
                            Item::Var(v) => Ok(Expr::Var(v)),
                            _ => err(pos, format!("FUNCTION {} is not supported here", call.name)),
                        };
                    }
                    num_fn_expr(call, pos)
                }
                cf::Operand::Ident { ident } => Ok(match ident_ref(ident)? {
                    (n, None) => Expr::Var(n),
                    (n, Some(s)) => Expr::Subscript {
                        name: n,
                        indexes: s,
                    },
                }),
                _ => match item(operand, pos)? {
                    Item::Num(n) => Ok(Expr::Num(n)),
                    _ => err(
                        pos,
                        "only numbers and numeric items are allowed in arithmetic expressions",
                    ),
                },
            }
        }
        // -x is 0 - x: bytecode's `*` rescales its product, so (-1) * x
        // would be off by 100
        cf::Expr::Neg { expr } => match lower_expr(expr)? {
            Expr::Num(n) => Ok(Expr::Num(-n)),
            x => Ok(Expr::Bin {
                op: '-',
                lhs: Box::new(Expr::Num(Dec::ZERO)),
                rhs: Box::new(x),
            }),
        },
        cf::Expr::Plus { expr } => lower_expr(expr),
        cf::Expr::Binary { op, left, right } => {
            let op = match op {
                cf::BinOp::Add => '+',
                cf::BinOp::Sub => '-',
                cf::BinOp::Mul => '*',
                cf::BinOp::Div => '/',
                cf::BinOp::Pow => {
                    // x ** n for a whole-number literal n: n multiplications
                    // (1 / that for a negative n)
                    let x = lower_expr(left)?;
                    let n = match lower_expr(right)? {
                        Expr::Num(n) if n.whole().is_some_and(|w| w.abs() <= 64) => n.whole().unwrap(),
                        _ => return err(cur_pos(),
                            "exponentiation (**) needs a whole-number literal exponent"),
                    };
                    let mut e = Expr::Num(Dec::int(1));
                    for k in 0..n.abs() {
                        e = if k == 0 { x.clone() } else {
                            Expr::Bin { op: '*', lhs: Box::new(e), rhs: Box::new(x.clone()) }
                        };
                    }
                    if n < 0 {
                        e = Expr::Bin { op: '/', lhs: Box::new(Expr::Num(Dec::int(1))), rhs: Box::new(e) };
                    }
                    return Ok(e);
                }
            };
            Ok(Expr::Bin {
                op,
                lhs: Box::new(lower_expr(left)?),
                rhs: Box::new(lower_expr(right)?),
            })
        }
    }
}

// ---------------------------------------------------------------- functions

/// A numeric intrinsic function as an expression.
fn num_fn_expr(call: &cf::FunctionCall, pos: Pos) -> R<Expr> {
    if !FUNCS.contains(&call.name.as_str()) {
        return err(pos, format!("FUNCTION {} is not supported", call.name));
    }
    if call.refmod.is_some() || call.modifier.is_some() {
        return err(
            pos,
            format!("FUNCTION {} with a modifier is not supported", call.name),
        );
    }
    let args = call.args.iter().map(lower_expr).collect::<R<Vec<_>>>()?;
    Ok(Expr::Call {
        name: call.name.clone(),
        args,
    })
}

/// An intrinsic function used as an operand outside COMPUTE (MOVE source,
/// DISPLAY, STRING, a condition, a CALL argument...): a hidden item that
/// statements queued in `Ctx::pre` compute just before the statement.
fn fn_item(call: &cf::FunctionCall, pos: Pos) -> R<Item> {
    let name = call.name.as_str();
    if !STR_FUNCS.contains(&name) {
        // numeric result: COMPUTE it into a hidden numeric item
        let expr = num_fn_expr(call, pos)?;
        let integer = matches!(
            name,
            "LENGTH" | "INTEGER" | "INTEGER-PART" | "MOD" | "REM" | "STORED-CHAR-LENGTH"
        );
        // 18 digits; the code generator splits them between integer and
        // decimal places as the expression's own type does
        let mut d = plain_item("FN", 1, false, if integer { 18 } else { 16 },
                               if integer { 0 } else { 2 }, None);
        d.signed = !matches!(name, "LENGTH" | "STORED-CHAR-LENGTH");
        let var = add_hidden(d);
        push_pre(Stmt::Compute {
            var: var.clone(),
            sub: None,
            expr,
            rounded: false,
        });
        return Ok(Item::Var(var));
    }
    if call.refmod.is_some() {
        return err(
            pos,
            format!("reference modification of FUNCTION {} is not supported", name),
        );
    }
    if call.args.len() != 1 {
        return err(pos, format!("FUNCTION {} takes exactly 1 argument", name));
    }
    let (kind, rtrim) = match (name, call.modifier.as_deref()) {
        ("TRIM", None) => (Some(StrFnKind::LeftJustify), true),
        ("TRIM", Some("LEADING")) => (Some(StrFnKind::LeftJustify), false),
        ("TRIM", Some("TRAILING")) => (None, true),
        ("UPPER-CASE", None) => (Some(StrFnKind::Upper), false),
        ("LOWER-CASE", None) => (Some(StrFnKind::Lower), false),
        (_, Some(m)) => {
            return err(pos, format!("FUNCTION {} ... {} is not supported", name, m));
        }
        _ => unreachable!(),
    };
    let arg = cond_item_len(&call.args[0], pos, 1)?;
    // the argument's length, and whether it is itself a trimmed result
    let (len, arg_rtrim) = match &arg {
        Item::Str(t) => (t.chars().count(), false),
        Item::Hex(b) => (b.len(), false),
        // a number shows as at most 20 characters (sign and point included)
        Item::Num(_) => (20, false),
        Item::Var(v) | Item::Sub(v, _) => match alnum_len(v) {
            Some(n) => (n, hidden_rtrim(v)),
            None => (20, false),
        },
        Item::RefMod(r) => {
            let whole = alnum_len(&r.name).unwrap_or(20);
            let n = match (&r.start, &r.len) {
                (_, Some(Expr::Num(n))) => Some(n.at(0).max(1) as usize),
                (Expr::Num(s), None) => Some(whole.saturating_sub(s.at(0).max(1) as usize - 1)),
                _ => None,
            };
            match n {
                Some(n) => (n, false),
                // only a trimmed result can hide the unused end of its item
                None if rtrim => (whole, false),
                None => {
                    return err(pos, format!(
                        "FUNCTION {} of a reference modification whose length isn't a literal \
                         is not supported", name));
                }
            }
        }
    };
    let len = len.max(1);
    let mut d = plain_item("FN", 1, true, len as i32, 0, None);
    d.rtrim = rtrim || arg_rtrim;
    let var = add_hidden(d);
    CTX.with(|c| c.borrow_mut().alnum_len.insert(var.clone(), len));
    push_pre(Stmt::Move {
        src: arg,
        dst: var.clone(),
        sub: None,
        refmod: None,
    });
    if let Some(f) = kind {
        push_pre(Stmt::StrFn { var: var.clone(), f });
    }
    Ok(Item::Var(var))
}

fn push_pre(s: Stmt) {
    CTX.with(|c| c.borrow_mut().pre.push(s));
}

/// Is `name` a hidden FUNCTION TRIM result (shown without trailing spaces)?
fn hidden_rtrim(name: &str) -> bool {
    CTX.with(|c| c.borrow().hidden.iter().any(|d| d.name == name && d.rtrim))
}

/// Lower a loop condition, and take back the statements its functions
/// queued: the loop must recompute them before every test.
fn loop_cond(c: &cf::Cond, pos: Pos) -> R<(Cond, Vec<Stmt>)> {
    let mark = CTX.with(|x| x.borrow().pre.len());
    let cond = lower_cond(c, pos)?;
    let pre = CTX.with(|x| x.borrow_mut().pre.split_off(mark));
    Ok((cond, pre))
}

// ---------------------------------------------------------------- conditions

/// A condition operand: conditions compare items, not expressions.
fn cond_item(e: &cf::Expr, pos: Pos) -> R<Item> {
    cond_item_len(e, pos, 10)
}

fn cond_item_len(e: &cf::Expr, pos: Pos, n: usize) -> R<Item> {
    match e {
        cf::Expr::Operand { operand } => item_len(operand, pos, n),
        cf::Expr::Neg { expr } => match cond_item(expr, pos)? {
            Item::Num(n) => Ok(Item::Num(-n)),
            _ => err(
                pos,
                "arithmetic expressions in conditions are not supported",
            ),
        },
        cf::Expr::Plus { expr } => cond_item(expr, pos),
        _ => err(
            pos,
            "arithmetic expressions in conditions are not supported",
        ),
    }
}

fn cmp_op(op: cf::RelOp) -> CmpOp {
    match op {
        cf::RelOp::Eq => CmpOp::Eq,
        cf::RelOp::Ne => CmpOp::Ne,
        cf::RelOp::Lt => CmpOp::Lt,
        cf::RelOp::Le => CmpOp::Le,
        cf::RelOp::Gt => CmpOp::Gt,
        cf::RelOp::Ge => CmpOp::Ge,
    }
}

/// The two sides of a comparison; a figurative constant takes the length of
/// the other side.
fn relation(left: &cf::Expr, op: CmpOp, right: &cf::Expr, pos: Pos) -> R<Cond> {
    let arith = |e: &cf::Expr| matches!(e, cf::Expr::Binary { .. });
    if arith(left) || arith(right) {
        return Ok(Cond::CmpExpr {
            lhs: lower_expr(left)?,
            op,
            rhs: lower_expr(right)?,
        });
    }
    // SPACE compares as one space: the other side is padded with spaces
    // anyway, and a field-long run of spaces would cost a compare per byte
    let is_space = |e: &cf::Expr| matches!(expr_operand(e),
        Some(cf::Operand::Figurative { fig: cf::Figurative::Space }));
    let len_of = |e: &cf::Expr, fig: &cf::Expr| if is_space(fig) { 1 } else {
        expr_operand(e).and_then(fig_len_for).unwrap_or(10)
    };
    Ok(Cond::Cmp {
        lhs: cond_item_len(left, pos, len_of(right, left))?,
        op,
        rhs: cond_item_len(right, pos, len_of(left, right))?,
    })
}

/// A condition name: true when its item holds any of its VALUEs.
fn cond_name(ident: &cf::Ident) -> R<Cond> {
    let first = ident_item(ident)?;
    let alts = CTX.with(|c| c.borrow().cond_alts.get(&ident.name).cloned());
    let Some(alts) = alts else {
        return Ok(Cond::Test { item: first, not: false });
    };
    let mut c = Cond::Test { item: first.clone(), not: false };
    for a in alts {
        let item = match &first {
            Item::Sub(_, subs) => Item::Sub(a, subs.clone()),
            _ => Item::Var(a),
        };
        c = Cond::Or(Box::new(c), Box::new(Cond::Test { item, not: false }));
    }
    Ok(c)
}

fn lower_cond(c: &cf::Cond, pos: Pos) -> R<Cond> {
    Ok(match c {
        cf::Cond::Relation { left, op, right } => relation(left, cmp_op(*op), right, pos)?,
        cf::Cond::Name { ident } => cond_name(ident)?,
        cf::Cond::Not { cond } => match cond.as_ref() {
            cf::Cond::Name { ident } => Cond::Not(Box::new(cond_name(ident)?)),
            // NOT A > B and NOT (A > B) alike: compare with the opposite operator
            cf::Cond::Relation { left, op, right } => {
                relation(left, cmp_op(op.negate()), right, pos)?
            }
            other => Cond::Not(Box::new(lower_cond(other, pos)?)),
        },
        cf::Cond::And { left, right } => Cond::And(
            Box::new(lower_cond(left, pos)?),
            Box::new(lower_cond(right, pos)?),
        ),
        cf::Cond::Or { left, right } => Cond::Or(
            Box::new(lower_cond(left, pos)?),
            Box::new(lower_cond(right, pos)?),
        ),
        cf::Cond::Class { .. } => {
            return err(pos, "class conditions (IS NUMERIC, ...) are not supported");
        }
        cf::Cond::Sign { .. } => {
            return err(pos, "sign conditions (IS POSITIVE, ...) are not supported");
        }
        cf::Cond::Omitted { .. } => return err(pos, "IS OMITTED is not supported"),
    })
}

/// One WHEN condition of EVALUATE TRUE, as the AND of its leaves.
fn eval_when_cond(c: &cf::Cond, pos: Pos) -> R<EvalWhen> {
    fn leaves<'a>(c: &'a cf::Cond, out: &mut Vec<&'a cf::Cond>) {
        if let cf::Cond::And { left, right } = c {
            leaves(left, out);
            leaves(right, out);
        } else {
            out.push(c);
        }
    }
    let mut ls = Vec::new();
    leaves(c, &mut ls);
    let mut pairs = Vec::new();
    let mut tests = Vec::new();
    for l in ls {
        match lower_cond(l, pos)? {
            Cond::Cmp { lhs, op, rhs } => pairs.push((false, lhs, op, rhs)),
            Cond::Test { item, not } => tests.push((item, not)),
            _ => {
                return err(
                    pos,
                    "WHEN supports comparisons or condition names joined by AND",
                );
            }
        }
    }
    match (pairs.is_empty(), tests.is_empty()) {
        (false, true) => Ok(EvalWhen::Cond { pairs }),
        (true, false) => Ok(EvalWhen::Test { items: tests }),
        _ => err(pos, "mixed condition forms in WHEN"),
    }
}

// ---------------------------------------------------------------- statements

/// ON SIZE ERROR and NOT ON SIZE ERROR, the only handlers arithmetic
/// takes: (on, not on), or None without any.
fn size_handlers(h: &[cf::Handler], pos: Pos, verb: &str) -> R<Option<(Vec<Stmt>, Vec<Stmt>)>> {
    if h.is_empty() {
        return Ok(None);
    }
    let (mut on, mut not_on) = (Vec::new(), Vec::new());
    for x in h {
        if x.kind != cf::HandlerKind::SizeError {
            no_handlers(std::slice::from_ref(x), pos, verb)?;
        }
        let b = lower_body(&x.body)?;
        if x.not { not_on = b } else { on = b }
    }
    Ok(Some((on, not_on)))
}

/// Wrap arithmetic `out` (COMPUTEs) in its size-error handlers.
fn sized(out: Vec<Stmt>, h: Option<(Vec<Stmt>, Vec<Stmt>)>) -> Vec<Stmt> {
    match h {
        None => out,
        Some((on, not_on)) => vec![Stmt::SizeChecked { body: out, on, not_on }],
    }
}

fn no_handlers(h: &[cf::Handler], pos: Pos, verb: &str) -> R<()> {
    match h.first() {
        None => Ok(()),
        Some(x) => {
            let not = if x.not { "NOT " } else { "" };
            err(
                pos,
                format!("{} ... {}{:?} is not supported", verb, not, x.kind),
            )
        }
    }
}

fn lower_body(v: &[cf::Statement]) -> R<Vec<Stmt>> {
    let mut out = Vec::new();
    for s in v {
        out.extend(lower_stmt(s)?);
    }
    Ok(out)
}

fn lower_procedure(pd: &cf::ProcedureDivision) -> R<Paragraphs> {
    if let Some(s) = pd.declaratives.first() {
        return err(s.pos, "DECLARATIVES are not supported");
    }
    let mut paragraphs: Paragraphs = Vec::new();
    // a section is a paragraph of its own name (the sentences before its
    // first paragraph header), then its paragraphs
    for sect in pd.sections.iter().filter(|s| !s.name.is_empty()) {
        let last = sect.paragraphs.iter().rev().find(|p| !p.name.is_empty())
            .map(|p| p.name.clone()).unwrap_or_else(|| sect.name.clone());
        CTX.with(|c| c.borrow_mut().section_last.insert(sect.name.clone(), last));
    }
    for sect in &pd.sections {
        if !sect.name.is_empty()
            && sect.paragraphs.first().is_none_or(|p| !p.name.is_empty()) {
            paragraphs.push((sect.name.clone(), Vec::new(), Vec::new()));
        }
        for (k, para) in sect.paragraphs.iter().enumerate() {
            let name = if k == 0 && para.name.is_empty() && !sect.name.is_empty() {
                &sect.name
            } else {
                &para.name
            };
            let mut body = Vec::new();
            let mut lines = Vec::new();
            for sent in &para.sentences {
                for st in &sent.statements {
                    for s in lower_stmt(st)? {
                        body.push(s);
                        lines.push(st.pos.line);
                    }
                }
            }
            // statements before the first paragraph header form an unnamed
            // paragraph, kept only when it has statements
            if name.is_empty() && body.is_empty() && paragraphs.is_empty() {
                continue;
            }
            paragraphs.push((name.clone(), body, lines));
        }
    }
    if paragraphs.is_empty() {
        paragraphs.push(("MAIN".into(), Vec::new(), Vec::new()));
    }
    if paragraphs[0].0.is_empty() {
        paragraphs[0].0 = "MAIN".into();
    }
    Ok(paragraphs)
}

/// Lower one statement, preceded by the statements computing its
/// intrinsic functions' hidden results.
fn lower_stmt(st: &cf::Statement) -> R<Vec<Stmt>> {
    let outer = CTX.with(|c| std::mem::take(&mut c.borrow_mut().pre));
    let r = lower_stmt_one(st);
    let mut pre = CTX.with(|c| std::mem::replace(&mut c.borrow_mut().pre, outer));
    let body = r?;
    if pre.is_empty() {
        return Ok(body);
    }
    pre.extend(body);
    Ok(pre)
}

fn lower_stmt_one(st: &cf::Statement) -> R<Vec<Stmt>> {
    let pos = st.pos;
    CTX.with(|c| c.borrow_mut().pos = pos);
    let one = |s: Stmt| Ok(vec![s]);
    match &st.stmt {
        cf::Stmt::Display {
            items,
            upon,
            no_advancing,
            handlers,
        } => {
            no_handlers(handlers, pos, "DISPLAY")?;
            if *no_advancing {
                return err(pos, "DISPLAY ... WITH NO ADVANCING is not supported");
            }
            if let Some(u) = upon
                .as_deref()
                .filter(|u| *u != "CONSOLE" && *u != "SYSOUT")
            {
                return err(pos, format!("DISPLAY ... UPON {} is not supported", u));
            }
            // DISPLAY SPACE shows one space
            let items = items
                .iter()
                .map(|o| item_len(o, pos, 1))
                .collect::<R<Vec<_>>>()?;
            one(Stmt::Display(items))
        }
        cf::Stmt::Move {
            corresponding,
            from,
            to,
        } => {
            if *corresponding {
                return err(pos, "MOVE CORRESPONDING is not supported");
            }
            let mut out = Vec::new();
            for t in to {
                // MOVE SPACES (or ALL "x") fills the whole receiving item
                let n = alnum_len(&t.name);
                let src = match (from, n) {
                    (cf::Operand::AllLiteral { lit }, Some(n)) if !lit.value.is_empty() => {
                        all_fill(lit, n, pos)?
                    }
                    // a group ending in an OCCURS DEPENDING ON table sends
                    // only the entries it has now
                    (cf::Operand::Ident { ident }, _) if ident.subscripts.is_empty()
                        && ident.refmod.is_none() && ident.qualifiers.is_empty() =>
                    {
                        match odo_item(&ident.name) {
                            Some(it) => it,
                            None => item_len(from, pos, n.unwrap_or(10))?,
                        }
                    }
                    _ => item_len(from, pos, n.unwrap_or(10))?,
                };
                let (dst, sub) = ident_subs(t)?;
                let mut refmod = match &t.refmod {
                    Some(r) => Some(refmod_parts(r)?),
                    None => None,
                };
                // and receives only that many
                if refmod.is_none() && sub.is_none() {
                    if let Some(Item::RefMod(r)) = odo_item(&dst) {
                        refmod = Some((r.start, r.len));
                    }
                }
                out.push(Stmt::Move { src, dst, sub, refmod });
            }
            Ok(out)
        }
        cf::Stmt::Add {
            corresponding,
            operands,
            to,
            giving,
            handlers,
        } => {
            let h = size_handlers(handlers, pos, "ADD")?;
            if *corresponding {
                return err(pos, "ADD CORRESPONDING is not supported");
            }
            Ok(sized(add_sub(pos, operands, to, giving, true, "TO", h.is_some())?, h))
        }
        cf::Stmt::Subtract {
            corresponding,
            operands,
            from,
            giving,
            handlers,
        } => {
            let h = size_handlers(handlers, pos, "SUBTRACT")?;
            if *corresponding {
                return err(pos, "SUBTRACT CORRESPONDING is not supported");
            }
            Ok(sized(add_sub(pos, operands, from, giving, false, "FROM", h.is_some())?, h))
        }
        cf::Stmt::Multiply {
            operand,
            by,
            by_operand,
            giving,
            handlers,
        } => {
            let h = size_handlers(handlers, pos, "MULTIPLY")?;
            let ops: Vec<cf::Operand> = std::iter::once(operand.clone()).chain(by_operand.clone()).collect();
            if h.is_some() || needs_compute(&ops, &[by, giving]) {
                let a = operand_expr(operand)?;
                let mut out = Vec::new();
                if giving.is_empty() {
                    for t in by {
                        let (var, sub) = target_ref(t)?;
                        let expr = bin('*', a.clone(), ref_expr(&var, &sub));
                        out.push(Stmt::Compute { var, sub, expr, rounded: t.rounded.is_some() });
                    }
                } else {
                    let Some(b) = by_operand else {
                        return err(pos, "MULTIPLY ... GIVING needs a second operand");
                    };
                    let expr = bin('*', a, operand_expr(b)?);
                    for t in giving {
                        let (var, sub) = target_ref(t)?;
                        out.push(Stmt::Compute { var, sub, expr: expr.clone(), rounded: t.rounded.is_some() });
                    }
                }
                return Ok(sized(out, h));
            }
            let a = arith_operand(operand, pos)?;
            let mut out = Vec::new();
            if giving.is_empty() {
                for t in by {
                    out.push(Stmt::Multiply {
                        a: a.clone(),
                        b: Operand::Var(target_name(t)?),
                        by: true,
                        giving: None,
                        rounded: t.rounded.is_some(),
                    });
                }
            } else {
                let b = match by_operand {
                    Some(o) => arith_operand(o, pos)?,
                    None => return err(pos, "MULTIPLY ... GIVING needs a second operand"),
                };
                for t in giving {
                    out.push(Stmt::Multiply {
                        a: a.clone(),
                        b: b.clone(),
                        by: true,
                        giving: Some(target_name(t)?),
                        rounded: t.rounded.is_some(),
                    });
                }
            }
            Ok(out)
        }
        cf::Stmt::Divide {
            operand,
            into,
            targets,
            other,
            giving,
            remainder,
            handlers,
        } => {
            let h = size_handlers(handlers, pos, "DIVIDE")?;
            if let Some(rt) = remainder {
                // q = dividend / divisor, truncated to q's places; then
                // r = dividend - q * divisor; ROUNDED then rounds q
                let ([g], Some(b)) = (giving.as_slice(), other) else {
                    return err(pos, "DIVIDE ... REMAINDER needs GIVING one item");
                };
                let (a, b) = (operand_expr(operand)?, operand_expr(b)?);
                let (dividend, divisor) = if *into { (b, a) } else { (a, b) };
                let (qv, qs) = target_ref(g)?;
                let (rv, rs) = ident_ref(rt)?;
                let q = ref_expr(&qv, &qs);
                let quot = bin('/', dividend.clone(), divisor.clone());
                let mut out = vec![Stmt::Compute { var: qv.clone(), sub: qs.clone(), expr: quot.clone(), rounded: false }];
                out.push(Stmt::Compute {
                    var: rv, sub: rs,
                    expr: bin('-', dividend, bin('*', q, divisor)),
                    rounded: false,
                });
                if g.rounded.is_some() {
                    out.push(Stmt::Compute { var: qv, sub: qs, expr: quot, rounded: true });
                }
                return Ok(sized(out, h));
            }
            let ops: Vec<cf::Operand> = std::iter::once(operand.clone()).chain(other.clone()).collect();
            if h.is_some() || needs_compute(&ops, &[targets, giving]) {
                let a = operand_expr(operand)?;
                let mut out = Vec::new();
                if giving.is_empty() {
                    // DIVIDE a INTO t: t = t / a
                    for t in targets {
                        let (var, sub) = target_ref(t)?;
                        let expr = bin('/', ref_expr(&var, &sub), a.clone());
                        out.push(Stmt::Compute { var, sub, expr, rounded: t.rounded.is_some() });
                    }
                } else {
                    let Some(b) = other else {
                        return err(pos, "DIVIDE ... GIVING needs a second operand");
                    };
                    let b = operand_expr(b)?;
                    let expr = if *into { bin('/', b, a) } else { bin('/', a, b) };
                    for t in giving {
                        let (var, sub) = target_ref(t)?;
                        out.push(Stmt::Compute { var, sub, expr: expr.clone(), rounded: t.rounded.is_some() });
                    }
                }
                return Ok(sized(out, h));
            }
            let a = arith_operand(operand, pos)?;
            let mut out = Vec::new();
            if giving.is_empty() {
                for t in targets {
                    out.push(Stmt::Divide {
                        a: a.clone(),
                        b: Operand::Var(target_name(t)?),
                        by: !*into,
                        giving: None,
                        rounded: t.rounded.is_some(),
                    });
                }
            } else {
                let b = match other {
                    Some(o) => arith_operand(o, pos)?,
                    None => return err(pos, "DIVIDE ... GIVING needs a second operand"),
                };
                for t in giving {
                    out.push(Stmt::Divide {
                        a: a.clone(),
                        b: b.clone(),
                        by: !*into,
                        giving: Some(target_name(t)?),
                        rounded: t.rounded.is_some(),
                    });
                }
            }
            Ok(out)
        }
        cf::Stmt::Compute {
            targets,
            expr,
            handlers,
        } => {
            let h = size_handlers(handlers, pos, "COMPUTE")?;
            // with several targets the later ones would see the earlier results
            let [t] = targets.as_slice() else {
                return err(pos, "COMPUTE with several targets is not supported");
            };
            let (var, sub) = ident_ref(&t.ident)?;
            if let Some(mode) = t.rounded.as_ref().and_then(|r| r.mode.as_deref()) {
                let mode = round_mode(mode, pos)?;
                if mode != RoundMode::NearestAwayFromZero {
                    if sub.is_some() {
                        return err(pos, "ROUNDED MODE on a subscripted item is not supported");
                    }
                    if h.is_some() {
                        return err(pos, "ROUNDED MODE with ON SIZE ERROR is not supported");
                    }
                    return one(Stmt::RoundStore { expr: lower_expr(expr)?, dst: var, mode });
                }
            }
            Ok(sized(vec![Stmt::Compute {
                var,
                sub,
                expr: lower_expr(expr)?,
                rounded: t.rounded.is_some(),
            }], h))
        }
        cf::Stmt::If {
            cond,
            then,
            otherwise,
        } => {
            let branch = |b: &cf::Branch| -> R<Vec<Stmt>> {
                match b {
                    // NEXT SENTENCE has always been CONTINUE here
                    cf::Branch::NextSentence => Ok(vec![Stmt::Continue]),
                    cf::Branch::Statements { body } => lower_body(body),
                }
            };
            one(Stmt::If {
                cond: lower_cond(cond, pos)?,
                then_body: branch(then)?,
                else_body: match otherwise {
                    Some(b) => branch(b)?,
                    None => Vec::new(),
                },
            })
        }
        cf::Stmt::Evaluate {
            subjects,
            whens,
            other,
        } => lower_evaluate(pos, subjects, whens, other),
        cf::Stmt::Perform { target, kind, body } => lower_perform(pos, target, kind, body),
        cf::Stmt::GoTo { targets, depending } => {
            if depending.is_some() || targets.len() != 1 {
                return err(pos, "GO TO ... DEPENDING ON is not supported");
            }
            one(Stmt::GoTo(targets[0].clone()))
        }
        cf::Stmt::Call {
            program,
            using,
            returning,
            handlers,
        } => {
            no_handlers(handlers, pos, "CALL")?;
            let name = match program {
                cf::Operand::Literal { lit } if lit.kind == cf::LitKind::Alphanumeric => {
                    lit.value.clone()
                }
                cf::Operand::Ident { ident } => plain_name(ident)?.to_string(),
                _ => return err(pos, "CALL needs a program name"),
            };
            let mut args = Vec::new();
            let mut cargs = Vec::new();
            let mut unit_err = None;
            for a in using {
                let pass = match a.mode {
                    cf::PassMode::Reference => Pass::Ref,
                    cf::PassMode::Content | cf::PassMode::Value => Pass::Content,
                };
                let it = match &a.value {
                    Some(v) => Some(item(v, pos)?),
                    None => None,
                };
                cargs.push(match (a.mode, &it) {
                    (cf::PassMode::Value, Some(Item::Num(n))) => CArg::Value(Expr::Num(*n)),
                    (cf::PassMode::Value, Some(Item::Var(v))) => CArg::Value(Expr::Var(v.clone())),
                    (cf::PassMode::Value, Some(Item::Sub(n, ix))) => CArg::Value(Expr::Subscript {
                        name: n.clone(),
                        indexes: ix.clone(),
                    }),
                    (cf::PassMode::Value, _) => {
                        CArg::Bad("BY VALUE takes a number or a numeric item".into())
                    }
                    (cf::PassMode::Reference, Some(Item::Var(v))) => CArg::Ref {
                        name: v.clone(),
                        subs: None,
                        refmod: None,
                    },
                    (cf::PassMode::Reference, Some(Item::Sub(n, ix))) => CArg::Ref {
                        name: n.clone(),
                        subs: Some(ix.clone()),
                        refmod: None,
                    },
                    (cf::PassMode::Reference, Some(Item::RefMod(r))) => CArg::Ref {
                        name: r.name.clone(),
                        subs: r.subs.clone(),
                        refmod: Some((r.start.clone(), r.len.clone())),
                    },
                    (cf::PassMode::Reference, _) => CArg::Bad("BY REFERENCE takes a data item".into()),
                    (cf::PassMode::Content, _) => {
                        CArg::Bad("BY CONTENT is not supported for a C function".into())
                    }
                });
                match &a.value {
                    Some(cf::Operand::Ident { ident }) if ident.refmod.is_none() => {
                        match plain_name(ident) {
                            Ok(n) => args.push((n.to_string(), pass)),
                            Err(_) => {
                                unit_err.get_or_insert("CALL ... USING takes data names and literals only".to_string());
                            }
                        }
                    }
                    // a literal is passed to a program unit from hidden
                    // storage holding its value, always BY CONTENT: the
                    // callee can't change it
                    Some(cf::Operand::Literal { lit }) if is_unit(&name) => {
                        args.push((literal_arg(lit, pos)?, Pass::Content))
                    }
                    None => return err(pos, "CALL ... USING OMITTED is not supported"),
                    _ => {
                        unit_err.get_or_insert(
                            "CALL ... USING takes data names and literals only".to_string());
                    }
                }
            }
            let returning = match returning {
                Some(r) => Some(plain_name(r)?.to_string()),
                None => None,
            };
            one(Stmt::Call {
                name,
                args,
                returning,
                cargs,
                unit_err,
            })
        }
        cf::Stmt::Stop { kind } => match kind {
            cf::StopKind::Run { returning: None } => one(Stmt::StopRun),
            _ => err(pos, "only STOP RUN is supported"),
        },
        cf::Stmt::GoBack { returning: None } => one(Stmt::GoBack),
        cf::Stmt::GoBack { .. } => err(pos, "GOBACK RETURNING is not supported"),
        cf::Stmt::Exit { kind } => match kind {
            cf::ExitKind::Plain => one(Stmt::Exit),
            cf::ExitKind::Paragraph => one(Stmt::ExitParagraph),
            cf::ExitKind::Perform { cycle } => one(Stmt::ExitPerform { cycle: *cycle }),
            cf::ExitKind::Program { returning: None } => one(Stmt::ExitProgram),
            cf::ExitKind::Program { .. } => err(pos, "EXIT PROGRAM RETURNING is not supported"),
            cf::ExitKind::Section => err(
                pos,
                "EXIT SECTION is not supported (PROCEDURE DIVISION sections are not implemented)",
            ),
            cf::ExitKind::Function => err(pos, "EXIT FUNCTION is not supported"),
        },
        cf::Stmt::Continue | cf::Stmt::NextSentence => one(Stmt::Continue),
        cf::Stmt::String {
            sources,
            into,
            pointer,
            handlers,
        } => {
            no_handlers(handlers, pos, "STRING")?;
            if pointer.is_some() {
                return err(pos, "STRING ... WITH POINTER is not supported");
            }
            let mut parts = Vec::new();
            for g in sources {
                // a DELIMITED BY phrase applies to every item before it
                let delim = match &g.delimiter {
                    None => None,
                    Some(d) => Some(delim(d, pos)?),
                };
                for it in &g.items {
                    // a figurative constant in STRING is one character
                    parts.push(StringPart {
                        src: item_len(it, pos, 1)?,
                        delim: delim.clone(),
                    });
                }
            }
            one(Stmt::StringConcat {
                parts,
                into: plain_name(into)?.to_string(),
            })
        }
        cf::Stmt::Unstring {
            source,
            delimiters,
            into,
            pointer,
            tallying,
            counts,
            handlers,
        } => {
            no_handlers(handlers, pos, "UNSTRING")?;
            if pointer.is_some() {
                return err(pos, "UNSTRING ... WITH POINTER is not supported");
            }
            if !counts.is_empty() {
                return err(pos, "UNSTRING ... COUNTS IN is not supported");
            }
            let default_delim = match delimiters.as_slice() {
                [] => None,
                [d] => {
                    if d.all && d.value.is_none() {
                        return err(pos, "UNSTRING ... DELIMITED BY ALL needs a delimiter");
                    }
                    Some(match &d.value {
                        None => Delim::Size,
                        Some(v) => delim(v, pos)?,
                    })
                }
                _ => {
                    return err(
                        pos,
                        "UNSTRING with several delimiters (OR) is not supported",
                    );
                }
            };
            let mut dests = Vec::new();
            for t in into {
                if t.delimiter_in.is_some() || t.count_in.is_some() {
                    return err(pos, "UNSTRING ... DELIMITER IN / COUNT IN is not supported");
                }
                dests.push((plain_name(&t.target)?.to_string(), None));
            }
            let tally = match tallying {
                Some(t) => Some(plain_name(t)?.to_string()),
                None => None,
            };
            one(Stmt::Unstring {
                src: item(source, pos)?,
                default_delim,
                dests,
                tally,
                all: delimiters.first().is_some_and(|d| d.all),
            })
        }
        cf::Stmt::Inspect {
            target,
            tallying,
            replacing,
            converting,
        } => {
            let v = match target {
                cf::Operand::Ident { ident } => plain_name(ident)?.to_string(),
                _ => return err(pos, "INSPECT needs a data name"),
            };
            if let Some(c) = converting {
                if !tallying.is_empty() || !replacing.is_empty() {
                    return err(pos, "INSPECT ... CONVERTING can't be combined with TALLYING or REPLACING");
                }
                return lower_converting(pos, v, c);
            }
            let tally = match tallying.as_slice() {
                [] => None,
                [t] => {
                    let [ti] = t.items.as_slice() else {
                        return err(pos, "INSPECT TALLYING supports one FOR phrase");
                    };
                    if !ti.bounds.is_empty() {
                        return err(pos, "INSPECT ... BEFORE/AFTER is not supported");
                    }
                    let target = match &ti.value {
                        Some(cf::Operand::Literal { lit })
                            if lit.kind == cf::LitKind::Alphanumeric =>
                        {
                            InspectTarget::Lit(lit.value.clone())
                        }
                        Some(cf::Operand::Figurative {
                            fig: cf::Figurative::Space,
                        }) => InspectTarget::Spaces,
                        _ => return err(pos, "INSPECT TALLYING counts a literal or SPACES"),
                    };
                    Some(InspectFor {
                        var: plain_name(&t.counter)?.to_string(),
                        mode: inspect_mode(ti.mode, pos)?,
                        target,
                    })
                }
                _ => return err(pos, "INSPECT TALLYING supports one counter"),
            };
            let replace = match replacing.as_slice() {
                [] => None,
                [r] => {
                    if !r.bounds.is_empty() {
                        return err(pos, "INSPECT ... BEFORE/AFTER is not supported");
                    }
                    let lit = |o: Option<&cf::Operand>| -> R<String> {
                        match o {
                            Some(cf::Operand::Literal { lit })
                                if lit.kind == cf::LitKind::Alphanumeric =>
                            {
                                Ok(lit.value.clone())
                            }
                            _ => err(pos, "INSPECT REPLACING takes alphanumeric literals"),
                        }
                    };
                    Some(InspectReplace {
                        mode: inspect_mode(r.mode, pos)?,
                        from: lit(r.from.as_ref())?,
                        to: lit(Some(&r.to))?,
                    })
                }
                _ => return err(pos, "INSPECT REPLACING supports one phrase"),
            };
            if tally.is_none() && replace.is_none() {
                return err(pos, "INSPECT needs TALLYING and/or REPLACING");
            }
            one(Stmt::Inspect { v, tally, replace })
        }
        cf::Stmt::Set { targets, action } => {
            let mut out = Vec::new();
            for t in targets {
                let var = match t {
                    cf::Operand::Ident { ident } => plain_name(ident)?.to_string(),
                    _ => return err(pos, "SET needs a data name"),
                };
                out.push(lower_set(pos, var, action)?);
            }
            Ok(out)
        }
        cf::Stmt::Open { entries } => {
            let mut out = Vec::new();
            for e in entries {
                let mode = match e.mode {
                    cf::OpenMode::Input => FileMode::Input,
                    cf::OpenMode::Extend => FileMode::Extend,
                    cf::OpenMode::Output | cf::OpenMode::InputOutput => {
                        FileMode::Output
                    }
                };
                for f in &e.files {
                    out.push(Stmt::Open {
                        file: f.clone(),
                        mode,
                    });
                }
            }
            Ok(out)
        }
        cf::Stmt::Close { files } => Ok(files
            .iter()
            .map(|f| Stmt::Close { file: f.clone() })
            .collect()),
        cf::Stmt::Write {
            record,
            from,
            advancing,
            handlers,
        } => {
            no_handlers(handlers, pos, "WRITE")?;
            if advancing.is_some() {
                return err(pos, "WRITE ... ADVANCING is not supported");
            }
            let record = plain_name(record)?.to_string();
            let mut out = Vec::new();
            // WRITE rec FROM x is MOVE x TO rec, then WRITE rec
            if let Some(f) = from {
                let n = alnum_len(&record).unwrap_or(10);
                let src = match f {
                    cf::Operand::AllLiteral { lit } if !lit.value.is_empty() => {
                        all_fill(lit, n, pos)?
                    }
                    _ => item_len(f, pos, n)?,
                };
                out.push(Stmt::Move {
                    src,
                    dst: record.clone(),
                    sub: None,
                    refmod: None,
                });
            }
            out.push(Stmt::Write { record });
            Ok(out)
        }
        cf::Stmt::Read {
            file,
            next: _,
            previous,
            into,
            key,
            handlers,
        } => {
            if *previous || key.is_some() {
                return err(pos, "READ ... PREVIOUS / KEY is not supported");
            }
            let into = match into {
                Some(i) => Some(plain_name(i)?.to_string()),
                None => None,
            };
            let mut at_end = Vec::new();
            let mut not_at_end = Vec::new();
            for h in handlers {
                if h.kind != cf::HandlerKind::AtEnd {
                    let not = if h.not { "NOT " } else { "" };
                    return err(
                        pos,
                        format!("READ ... {}{:?} is not supported", not, h.kind),
                    );
                }
                if h.not {
                    not_at_end = lower_body(&h.body)?;
                } else {
                    at_end = lower_body(&h.body)?;
                }
            }
            one(Stmt::Read {
                file: file.clone(),
                into,
                at_end,
                not_at_end,
            })
        }
        cf::Stmt::Unparsed { verb, .. } => err(pos, format!("unknown statement '{}'", verb)),
        other => {
            let verb = format!("{:?}", other);
            let verb = verb
                .split([' ', '{', '('])
                .next()
                .unwrap_or("")
                .to_uppercase();
            err(pos, format!("{} statement is not supported", verb))
        }
    }
}

/// Hidden storage for a CALL literal argument: an alphanumeric item as long
/// as the literal, or a numeric one with the literal's digits.
fn literal_arg(lit: &cf::Literal, pos: Pos) -> R<String> {
    let d = match literal_item(lit, pos)? {
        Item::Num(n) => {
            let mut d = plain_item("LIT", 1, false, n.int_digits(), n.s, Some(Item::Num(n)));
            d.signed = n.m < 0;
            d
        }
        Item::Str(s) => {
            let n = s.chars().count().max(1) as i32;
            plain_item("LIT", 1, true, n, 0, Some(Item::Str(s)))
        }
        Item::Hex(b) => {
            let n = b.len().max(1) as i32;
            plain_item("LIT", 1, true, n, 0, Some(Item::Hex(b)))
        }
        _ => return err(pos, format!("literal {} cannot be a CALL argument", lit.text)),
    };
    Ok(add_hidden(d))
}

fn add_sub(
    pos: Pos,
    operands: &[cf::Operand],
    to: &[cf::Target],
    giving: &[cf::Target],
    add: bool,
    word: &str,
    force: bool,
) -> R<Vec<Stmt>> {
    if force || needs_compute(operands, &[to, giving]) {
        // a table element among them: COMPUTE does what ADD would
        let o = if add { '+' } else { '-' };
        let mut sum = None;
        for x in operands {
            let e = operand_expr(x)?;
            sum = Some(match sum { None => e, Some(s) => bin('+', s, e) });
        }
        let Some(sum) = sum else { return err(pos, format!("{} needs an operand", word)) };
        let mut out = Vec::new();
        if giving.is_empty() {
            for t in to {
                let (var, sub) = target_ref(t)?;
                let me = ref_expr(&var, &sub);
                out.push(Stmt::Compute { var, sub, expr: bin(o, me, sum.clone()), rounded: t.rounded.is_some() });
            }
        } else {
            let base = match to {
                [] => None,
                [t] => { let (v, s) = target_ref(t)?; Some(ref_expr(&v, &s)) }
                _ => return err(pos, format!("{} ... GIVING takes one {} operand", word, word)),
            };
            let expr = match base { Some(b) => bin(o, b, sum), None => sum };
            for g in giving {
                let (var, sub) = target_ref(g)?;
                out.push(Stmt::Compute { var, sub, expr: expr.clone(), rounded: g.rounded.is_some() });
            }
        }
        return Ok(out);
    }
    let ops = operands
        .iter()
        .map(|o| arith_operand(o, pos))
        .collect::<R<Vec<_>>>()?;
    let mk = |base: Option<String>, into: String, rounded: bool| {
        if add {
            Stmt::Add {
                operands: ops.clone(),
                base,
                into,
                rounded,
            }
        } else {
            Stmt::Subtract {
                operands: ops.clone(),
                base,
                into,
                rounded,
            }
        }
    };
    let mut out = Vec::new();
    if giving.is_empty() {
        for t in to {
            let n = target_name(t)?;
            out.push(mk(Some(n.clone()), n, t.rounded.is_some()));
        }
    } else {
        let base = match to {
            [] => None,
            [t] => Some(target_name(t)?),
            _ => {
                return err(
                    pos,
                    format!("{} ... GIVING takes one {} operand", word, word),
                );
            }
        };
        for g in giving {
            out.push(mk(base.clone(), target_name(g)?, g.rounded.is_some()));
        }
    }
    Ok(out)
}

fn delim(o: &cf::Operand, pos: Pos) -> R<Delim> {
    match o {
        cf::Operand::Figurative {
            fig: cf::Figurative::Space,
        } => Ok(Delim::Space),
        cf::Operand::Literal { lit } if lit.kind == cf::LitKind::Alphanumeric => {
            Ok(Delim::Lit(lit.value.clone()))
        }
        _ => err(
            pos,
            "a delimiter must be SIZE, SPACE or an alphanumeric literal",
        ),
    }
}

fn inspect_mode(m: cf::InspectMode, pos: Pos) -> R<InspectMode> {
    match m {
        cf::InspectMode::All => Ok(InspectMode::All),
        cf::InspectMode::Leading => Ok(InspectMode::Leading),
        cf::InspectMode::Trailing => Ok(InspectMode::Trailing),
        m => err(pos, format!("INSPECT ... {:?} is not supported", m)),
    }
}

/// SET desugars to MOVE / ADD / SUBTRACT on a numeric item.
/// `INSPECT v CONVERTING "from" TO "to"`, both alphanumeric literals of
/// equal length, becomes one `REPLACING ALL` per character. Replacing in
/// order k = 0, 1, ... gives the simultaneous conversion COBOL defines as
/// long as no character written at step k is a `from` character of a later
/// step; anything else is refused. A repeated `from` character keeps its
/// first `to`, as in COBOL.
fn lower_converting(pos: Pos, v: String, c: &cf::Converting) -> R<Vec<Stmt>> {
    if !c.bounds.is_empty() {
        return err(pos, "INSPECT ... CONVERTING ... BEFORE/AFTER is not supported");
    }
    let lit = |o: &cf::Operand| -> R<Vec<char>> {
        match o {
            cf::Operand::Literal { lit } if lit.kind == cf::LitKind::Alphanumeric => {
                Ok(lit.value.chars().collect())
            }
            _ => err(pos, "INSPECT CONVERTING takes alphanumeric literals"),
        }
    };
    let from = lit(&c.from)?;
    let to = lit(&c.to)?;
    if from.len() != to.len() {
        return err(pos, "INSPECT CONVERTING needs literals of the same length");
    }
    let mut pairs: Vec<(char, char)> = Vec::new();
    for (f, t) in from.iter().zip(to.iter()) {
        if *f != *t && !pairs.iter().any(|(pf, _)| pf == f) {
            pairs.push((*f, *t));
        }
    }
    for (k, (_, t)) in pairs.iter().enumerate() {
        if pairs[k + 1..].iter().any(|(f, _)| f == t) {
            return err(pos, "INSPECT CONVERTING whose TO characters are also later FROM characters is not supported");
        }
    }
    Ok(pairs
        .into_iter()
        .map(|(f, t)| Stmt::Inspect {
            v: v.clone(),
            tally: None,
            replace: Some(InspectReplace {
                mode: InspectMode::All,
                from: f.to_string(),
                to: t.to_string(),
            }),
        })
        .collect())
}

fn lower_set(pos: Pos, var: String, action: &cf::SetAction) -> R<Stmt> {
    match action {
        cf::SetAction::To { value } => match item(value, pos)? {
            src @ (Item::Num(_) | Item::Var(_)) => Ok(Stmt::Move {
                refmod: None,
                src,
                dst: var,
                sub: None,
            }),
            Item::Hex(_) => err(
                pos,
                format!(
                    "SET target '{}' is numeric; a hex literal is not valid here",
                    var
                ),
            ),
            Item::RefMod(_) => err(
                pos,
                format!("SET {} TO a reference-modified item is not supported", var),
            ),
            Item::Str(s) => err(
                pos,
                format!(
                    "SET target '{}' is numeric; string literal {:?} is not valid",
                    var, s
                ),
            ),
            Item::Sub(..) => err(
                pos,
                "SET TO requires a literal or variable, not a subscripted item",
            ),
        },
        cf::SetAction::UpBy { value } | cf::SetAction::DownBy { value } => {
            let n = match item(value, pos)? {
                Item::Num(v) => Operand::Num(v),
                Item::Var(v) => Operand::Var(v),
                other => {
                    return err(
                        pos,
                        format!(
                            "SET UP/DOWN BY requires a numeric operand, found {:?}",
                            other
                        ),
                    );
                }
            };
            let operands = vec![n];
            Ok(if matches!(action, cf::SetAction::UpBy { .. }) {
                Stmt::Add {
                    operands,
                    base: Some(var.clone()),
                    into: var,
                    rounded: false,
                }
            } else {
                Stmt::Subtract {
                    operands,
                    base: Some(var.clone()),
                    into: var,
                    rounded: false,
                }
            })
        }
        cf::SetAction::ToTrue => Ok(Stmt::SetTrue(var)),
        _ => err(pos, "only SET ... TO, TO TRUE, UP BY and DOWN BY are supported"),
    }
}

fn lower_evaluate(
    pos: Pos,
    subjects: &[cf::EvalSubject],
    whens: &[cf::WhenClause],
    other: &Option<Vec<cf::Statement>>,
) -> R<Vec<Stmt>> {
    let mut subject_len = 10;
    let subject = match subjects {
        [cf::EvalSubject::True] => None,
        [cf::EvalSubject::Expr { expr }] => {
            subject_len = expr_operand(expr).and_then(fig_len_for).unwrap_or(10);
            Some(cond_item(expr, pos)?)
        }
        [_] => {
            return err(
                pos,
                "EVALUATE supports TRUE or one data item as its subject",
            );
        }
        _ => return err(pos, "EVALUATE ... ALSO is not supported"),
    };
    let mut out_whens = Vec::new();
    for w in whens {
        let body = lower_body(&w.body)?;
        let mut objects = Vec::new();
        for alt in &w.conditions {
            match alt.as_slice() {
                [o] => objects.push(o),
                _ => return err(pos, "EVALUATE ... ALSO is not supported"),
            }
        }
        match &subject {
            Some(subj) => {
                let plain = objects.iter().all(|o| matches!(o,
                    cf::EvalObject::Value { not: false, thru: None, .. }));
                if plain {
                    let mut items = Vec::new();
                    for o in objects {
                        if let cf::EvalObject::Value { from, .. } = o {
                            items.push(cond_item_len(from, pos, subject_len)?);
                        }
                    }
                    out_whens.push((EvalWhen::Values { items }, body));
                    continue;
                }
                // NOT, THRU or ANY: the WHEN as a condition on the subject
                let cmp = |op: CmpOp, v: Item| Cond::Cmp { lhs: subj.clone(), op, rhs: v };
                let mut any: Option<Cond> = None;
                for o in objects {
                    let c = match o {
                        cf::EvalObject::Any => None,
                        cf::EvalObject::Value { not, from, thru } => {
                            let lo = cond_item_len(from, pos, subject_len)?;
                            let c = match thru {
                                None => cmp(CmpOp::Eq, lo),
                                Some(t) => {
                                    let hi = cond_item_len(t, pos, subject_len)?;
                                    Cond::And(Box::new(cmp(CmpOp::Ge, lo)), Box::new(cmp(CmpOp::Le, hi)))
                                }
                            };
                            Some(if *not { Cond::Not(Box::new(c)) } else { c })
                        }
                        _ => return err(pos, "WHEN under EVALUATE of an item needs values"),
                    };
                    // ANY always matches: a test that is always true
                    let c = c.unwrap_or_else(|| Cond::Cmp { lhs: subj.clone(), op: CmpOp::Eq, rhs: subj.clone() });
                    any = Some(match any { None => c, Some(a) => Cond::Or(Box::new(a), Box::new(c)) });
                }
                if let Some(c) = any {
                    out_whens.push((EvalWhen::Full(c), body));
                }
            }
            None => {
                // EVALUATE TRUE: each alternative (WHEN line or OR) gets the body
                for o in objects {
                    let cond = match o {
                        cf::EvalObject::Cond { cond } => cond,
                        cf::EvalObject::Value {
                            not: false,
                            from:
                                cf::Expr::Operand {
                                    operand: cf::Operand::Ident { ident },
                                },
                            thru: None,
                        } => {
                            out_whens.push((
                                EvalWhen::Test {
                                    items: vec![(ident_item(ident)?, false)],
                                },
                                body.clone(),
                            ));
                            continue;
                        }
                        _ => return err(pos, "WHEN under EVALUATE TRUE needs a condition"),
                    };
                    let mut alts = Vec::new();
                    fn ors<'a>(c: &'a cf::Cond, out: &mut Vec<&'a cf::Cond>) {
                        if let cf::Cond::Or { left, right } = c {
                            ors(left, out);
                            ors(right, out);
                        } else {
                            out.push(c);
                        }
                    }
                    ors(cond, &mut alts);
                    for a in alts {
                        // a plain condition, AND and NOT included
                        let w = match eval_when_cond(a, pos) {
                            Ok(EvalWhen::Cond { pairs }) if pairs.len() == 1 => EvalWhen::Cond { pairs },
                            Ok(EvalWhen::Test { items }) if items.len() == 1 => EvalWhen::Test { items },
                            _ => EvalWhen::Full(lower_cond(a, pos)?),
                        };
                        out_whens.push((w, body.clone()));
                    }
                }
            }
        }
    }
    let other = match other {
        Some(b) => lower_body(b)?,
        None => Vec::new(),
    };
    Ok(vec![Stmt::Evaluate {
        subject,
        whens: out_whens,
        other,
    }])
}

fn lower_perform(
    pos: Pos,
    target: &Option<cf::PerformTarget>,
    kind: &cf::PerformKind,
    body: &Option<Vec<cf::Statement>>,
) -> R<Vec<Stmt>> {
    // An out-of-line PERFORM runs the paragraph as its loop body, so
    // `PERFORM p UNTIL c` lowers like `PERFORM UNTIL c PERFORM p END-PERFORM`.
    let body = if let Some(t) = target {
        // a section runs through its last paragraph
        let last_of = |n: &str| CTX.with(|c| c.borrow().section_last.get(n).cloned());
        let call = match (&t.thru, last_of(t.thru.as_deref().unwrap_or(&t.from))) {
            (_, Some(last)) => Stmt::PerformThru(t.from.clone(), last),
            (Some(last), None) => Stmt::PerformThru(t.from.clone(), last.clone()),
            (None, None) => Stmt::PerformPara(t.from.clone()),
        };
        if matches!(kind, cf::PerformKind::Once) {
            return Ok(vec![call]);
        }
        vec![call]
    } else {
        match body {
            Some(b) => lower_body(b)?,
            None => Vec::new(),
        }
    };
    match kind {
        cf::PerformKind::Times { count } => {
            let n = match item(count, pos)? {
                Item::Num(n) if n.whole().is_some_and(|w| w >= 0) => n.whole().unwrap(),
                _ => return err(pos, "PERFORM ... TIMES needs a whole-number literal count"),
            };
            Ok(vec![Stmt::PerformTimes { count: n, body }])
        }
        cf::PerformKind::Until {
            test_after: false,
            cond,
        } => {
            let (cond, pre) = loop_cond(cond, pos)?;
            let mut out = pre.clone();
            out.push(Stmt::PerformUntil {
                cond,
                body,
                step: pre,
            });
            Ok(out)
        }
        cf::PerformKind::Until {
            test_after: true, ..
        } => err(pos, "PERFORM WITH TEST AFTER is not supported"),
        cf::PerformKind::Varying {
            test_after: false,
            clauses,
        } => varying(clauses, body, pos),
        cf::PerformKind::Varying {
            test_after: true, ..
        } => err(pos, "PERFORM WITH TEST AFTER is not supported"),
        // an inline PERFORM with no loop phrase runs its body once
        cf::PerformKind::Once => Ok(vec![Stmt::PerformTimes { count: 1, body }]),
        cf::PerformKind::Forever => err(pos, "PERFORM FOREVER is not supported"),
    }
}

/// `PERFORM VARYING v FROM a BY b UNTIL c [AFTER ...]` as nested loops:
/// set v to a, then until c run the body (the AFTER loops, innermost
/// last) and add b to v. Each AFTER variable restarts from its FROM value
/// on every pass of the loop around it.
fn varying(clauses: &[cf::VaryingClause], body: Vec<Stmt>, pos: Pos) -> R<Vec<Stmt>> {
    let Some((c, rest)) = clauses.split_first() else {
        return Ok(body);
    };
    let inner = varying(rest, body, pos)?;
    let (var, sub) = ident_ref(&c.var)?;
    let cur = match &sub {
        None => Expr::Var(var.clone()),
        Some(idx) => Expr::Subscript { name: var.clone(), indexes: idx.clone() },
    };
    let init = Stmt::Compute {
        var: var.clone(),
        sub: sub.clone(),
        expr: lower_expr(&c.from)?,
        rounded: false,
    };
    let step = Stmt::Compute {
        var,
        sub,
        expr: Expr::Bin { op: '+', lhs: Box::new(cur), rhs: Box::new(lower_expr(&c.by)?) },
        rounded: false,
    };
    let (cond, pre) = loop_cond(&c.until, pos)?;
    let mut out = vec![init];
    out.extend(pre.iter().cloned());
    let mut steps = vec![step];
    steps.extend(pre);
    out.push(Stmt::PerformUntil { cond, body: inner, step: steps });
    Ok(out)
}
