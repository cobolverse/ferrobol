//! COPY and REPLACE.
//!
//! COPY statements are expanded first (recursively, each copybook's own
//! `REPLACING` applied to its text after its nested COPYs are expanded), then
//! REPLACE statements are applied to the result. That is the standard's order
//! and GnuCOBOL's.
//!
//! Matching is by text-word, so `==A OF B==` matches `A  OF  B` across lines.
//! Partial-word replacement in the IBM/GnuCOBOL style, `REPLACING ==:PFX:== BY
//! ==CUST==` turning `:PFX:-NAME` into `CUST-NAME`, works because `:`, `(` and
//! `)` are text-words of their own: the pattern matches them, and the pieces
//! left touching (no whitespace between) are glued back into one word.
//! `LEADING ==X==` / `TRAILING ==X==` replace part of a word (COBOL 2014).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::diag::{Diagnostic, Pos};
use crate::ext::Extensions;
use crate::lexer::{lex, lex_str, LexOptions, TokKind, Token};
use crate::source::{decode, read_source, Directive, ReadOptions, SourceFormat};

/// Finds copybook text. The file system one is [`FsLoader`]; a browser or a
/// test can use [`MemLoader`].
pub trait CopyLoader {
    /// `from` is the path of the file holding the COPY statement.
    /// Ok((path to report, bytes)) or Err(where it looked).
    fn load(&mut self, name: &str, library: Option<&str>, from: &str) -> Result<(String, Vec<u8>), String>;
}

/// Searches the including file's directory, then `include_dirs`, then the
/// directories in `$COBCPY` (GnuCOBOL and Micro Focus both read it), trying
/// the name as written, uppercase and lowercase, with each extension.
#[derive(Debug, Clone)]
pub struct FsLoader {
    pub include_dirs: Vec<PathBuf>,
    pub extensions: Vec<String>,
    pub use_cobcpy: bool,
}

impl Default for FsLoader {
    fn default() -> Self {
        FsLoader {
            include_dirs: vec![],
            extensions: ["", ".cpy", ".CPY", ".cbl", ".CBL", ".cob", ".COB", ".copy", ".COPY"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            use_cobcpy: true,
        }
    }
}

impl CopyLoader for FsLoader {
    fn load(&mut self, name: &str, library: Option<&str>, from: &str) -> Result<(String, Vec<u8>), String> {
        let mut dirs: Vec<PathBuf> = vec![];
        if let Some(parent) = Path::new(from).parent() {
            dirs.push(if parent.as_os_str().is_empty() {
                PathBuf::from(".")
            } else {
                parent.to_path_buf()
            });
        }
        dirs.extend(self.include_dirs.iter().cloned());
        if self.use_cobcpy {
            if let Ok(v) = std::env::var("COBCPY") {
                let sep = if cfg!(windows) { ';' } else { ':' };
                dirs.extend(v.split(sep).filter(|s| !s.is_empty()).map(PathBuf::from));
            }
        }
        let mut names = vec![name.to_string(), name.to_uppercase(), name.to_lowercase()];
        names.dedup();
        let mut subdirs: Vec<Option<String>> = vec![];
        if let Some(lib) = library {
            subdirs.push(Some(lib.to_string()));
            subdirs.push(Some(lib.to_lowercase()));
            if let Ok(v) = std::env::var(lib) {
                // Micro Focus: the library name is an environment variable holding a directory
                dirs.insert(0, PathBuf::from(v));
            }
        }
        subdirs.push(None);
        for d in &dirs {
            for sd in &subdirs {
                let base = match sd {
                    Some(s) => d.join(s),
                    None => d.clone(),
                };
                for nm in &names {
                    for ext in &self.extensions {
                        let p = base.join(format!("{}{}", nm, ext));
                        if p.is_file() {
                            return std::fs::read(&p)
                                .map(|b| (p.display().to_string(), b))
                                .map_err(|e| format!("cannot read {}: {}", p.display(), e));
                        }
                    }
                }
            }
        }
        Err(format!(
            "searched {}",
            dirs.iter()
                .map(|d| d.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ))
    }
}

/// Copybooks by name (case-insensitive), for tests and sandboxes.
#[derive(Debug, Clone, Default)]
pub struct MemLoader {
    pub books: HashMap<String, String>,
}

impl MemLoader {
    pub fn add(&mut self, name: &str, text: &str) -> &mut Self {
        self.books.insert(name.to_uppercase(), text.to_string());
        self
    }
}

impl CopyLoader for MemLoader {
    fn load(&mut self, name: &str, library: Option<&str>, _from: &str) -> Result<(String, Vec<u8>), String> {
        let key = name.to_uppercase();
        let lib_key = library.map(|l| format!("{}/{}", l.to_uppercase(), key));
        if let Some(k) = lib_key {
            if let Some(t) = self.books.get(&k) {
                return Ok((k, t.as_bytes().to_vec()));
            }
        }
        self.books
            .get(&key)
            .map(|t| (key.clone(), t.as_bytes().to_vec()))
            .ok_or_else(|| "not in the in-memory library".into())
    }
}

#[derive(Debug, Clone)]
pub struct Options {
    pub read: ReadOptions,
    /// Syntax beyond GnuCOBOL's (off by default): see [`Extensions`].
    pub ext: Extensions,
    /// Report undeclared data, procedure and file names (see [`crate::resolve`]). On by default.
    pub resolve_names: bool,
    pub max_copy_depth: usize,
    /// `None`: look for `DECIMAL-POINT IS COMMA` in the main file.
    pub decimal_comma: Option<bool>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            read: ReadOptions::default(),
            max_copy_depth: 50,
            decimal_comma: None,
            ext: Extensions::default(),
            resolve_names: true,
        }
    }
}

/// One COPY statement, as found and as resolved.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct CopyUse {
    pub name: String,
    pub library: Option<String>,
    /// Index into `files` of the copybook, when found.
    pub file: Option<u32>,
    pub pos: Pos,
    pub replacing: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Preprocessed {
    pub tokens: Vec<Token>,
    /// File table: `Pos::file` indexes it. Entry 0 is the main file.
    pub files: Vec<String>,
    pub copies: Vec<CopyUse>,
    pub directives: Vec<Directive>,
    pub diagnostics: Vec<Diagnostic>,
    pub format: Option<SourceFormat>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    Whole,
    Leading,
    Trailing,
}

#[derive(Debug, Clone)]
struct Rule {
    mode: Mode,
    from: Vec<Token>,
    to: Vec<Token>,
}

struct Pp<'a> {
    loader: &'a mut dyn CopyLoader,
    opts: Options,
    lex_opts: LexOptions,
    out: Preprocessed,
    /// Per file: the source format from each line on.
    formats: Vec<Vec<(u32, SourceFormat)>>,
}

/// Preprocess a main file whose text is already in memory.
pub fn preprocess(text: &str, path: &str, loader: &mut dyn CopyLoader, opts: &Options) -> Preprocessed {
    let decimal_comma = opts.decimal_comma.unwrap_or_else(|| has_decimal_comma(text));
    let mut pp = Pp {
        loader,
        opts: opts.clone(),
        lex_opts: LexOptions {
            decimal_comma,
            bang_equals: opts.ext.bang_equals,
        },
        out: Preprocessed {
            files: vec![path.to_string()],
            ..Default::default()
        },
        formats: vec![],
    };
    let fmt = opts
        .read
        .format
        .unwrap_or_else(|| match crate::source::detect_format(text) {
            // read like ferrobol does: whole lines
            SourceFormat::Fixed if opts.ext.no_column_72 => SourceFormat::Variable,
            f => f,
        });
    pp.out.format = Some(fmt);
    let toks = pp.read_and_lex(text, 0, Some(fmt));
    let mut stack = vec![];
    let expanded = pp.expand(toks, 0, &mut stack);
    let replaced = pp.apply_replace_statements(expanded);
    pp.out.tokens = glue(replaced);
    pp.out
}

/// Preprocess a file on disk.
pub fn preprocess_file(path: &Path, loader: &mut dyn CopyLoader, opts: &Options) -> std::io::Result<Preprocessed> {
    let bytes = std::fs::read(path)?;
    Ok(preprocess(&decode(&bytes), &path.display().to_string(), loader, opts))
}

fn has_decimal_comma(text: &str) -> bool {
    let up = text.to_ascii_uppercase();
    let mut from = 0;
    while let Some(k) = up[from..].find("DECIMAL-POINT") {
        let rest = &up[from + k + 13..];
        let words: Vec<&str> = rest.split_whitespace().take(2).collect();
        let w: Vec<&str> = words.iter().map(|w| w.trim_end_matches('.')).collect();
        if w.first() == Some(&"COMMA") || (w.first() == Some(&"IS") && w.get(1) == Some(&"COMMA")) {
            return true;
        }
        from += k + 13;
    }
    false
}

impl<'a> Pp<'a> {
    fn err(&mut self, pos: Pos, m: impl Into<String>) {
        self.out.diagnostics.push(Diagnostic::error(pos, m));
    }

    fn read_and_lex(&mut self, text: &str, file: u32, fmt: Option<SourceFormat>) -> Vec<Token> {
        let ro = ReadOptions {
            format: fmt,
            star_comment_any_column: self.opts.read.star_comment_any_column || self.opts.ext.star_comment_any_column,
            no_column_72: self.opts.read.no_column_72 || self.opts.ext.no_column_72,
            dash_comments: self.opts.read.dash_comments || self.opts.ext.dash_comments,
            ..self.opts.read
        };
        let st = read_source(text, file, &ro, &mut self.out.diagnostics);
        self.out.directives.extend(st.directives.iter().cloned());
        while self.formats.len() <= file as usize {
            self.formats.push(vec![]);
        }
        self.formats[file as usize] = st.formats.clone();
        lex(&st, &self.lex_opts, &mut self.out.diagnostics)
    }

    /// Parse replacement operands up to the closing period. `pseudo_only`
    /// for REPLACE (which takes only pseudo-text).
    fn parse_rules(&mut self, toks: &[Token], mut i: usize, pseudo_only: bool) -> (Vec<Rule>, usize, bool) {
        let mut rules = vec![];
        loop {
            let Some(t) = toks.get(i) else {
                let p = toks.last().map(|t| t.pos).unwrap_or_default();
                self.err(
                    p,
                    "cobfront: REPLACING/REPLACE operands run to the end of the file; is the period missing?",
                );
                return (rules, i, false);
            };
            if t.kind == TokKind::Period {
                return (rules, i + 1, true);
            }
            let mut mode = Mode::Whole;
            if t.is_word("LEADING") {
                mode = Mode::Leading;
                i += 1;
            } else if t.is_word("TRAILING") {
                mode = Mode::Trailing;
                i += 1;
            }
            let (from, ni) = match self.operand(toks, i, pseudo_only) {
                Some(x) => x,
                None => return (rules, i, false),
            };
            i = ni;
            if !toks.get(i).map(|t| t.is_word("BY")).unwrap_or(false) {
                let p = toks.get(i).map(|t| t.pos).unwrap_or_default();
                self.err(p, "cobfront: expected BY in REPLACING/REPLACE");
                return (rules, i, false);
            }
            i += 1;
            let (to, ni) = match self.operand(toks, i, pseudo_only) {
                Some(x) => x,
                None => return (rules, i, false),
            };
            i = ni;
            if from.is_empty() {
                self.err(t.pos, "cobfront: empty pseudo-text cannot be replaced");
                continue;
            }
            if mode != Mode::Whole && (from.len() != 1 || to.len() > 1) {
                self.err(t.pos, "cobfront: LEADING/TRAILING take one text-word on each side");
                continue;
            }
            rules.push(Rule { mode, from, to });
        }
    }

    /// `==pseudo-text==`, or (COPY REPLACING only) a literal, word or
    /// identifier (`A OF B (1)`).
    fn operand(&mut self, toks: &[Token], i: usize, pseudo_only: bool) -> Option<(Vec<Token>, usize)> {
        let t = toks.get(i)?;
        if t.kind == TokKind::Pseudo {
            let mut j = i + 1;
            while j < toks.len() && toks[j].kind != TokKind::Pseudo {
                j += 1;
            }
            if j >= toks.len() {
                self.err(t.pos, "cobfront: pseudo-text is not closed with ==");
                return None;
            }
            return Some((toks[i + 1..j].to_vec(), j + 1));
        }
        if pseudo_only {
            self.err(t.pos, "cobfront: REPLACE operands must be pseudo-text (==...==)");
            return None;
        }
        match t.kind {
            TokKind::Literal | TokKind::Number => Some((vec![t.clone()], i + 1)),
            TokKind::Word | TokKind::Pic => {
                let mut j = i + 1;
                while j + 1 < toks.len() && (toks[j].is_word("OF") || toks[j].is_word("IN")) {
                    j += 2;
                }
                if j < toks.len() && toks[j].kind == TokKind::LParen {
                    let mut depth = 0;
                    while j < toks.len() {
                        match toks[j].kind {
                            TokKind::LParen => depth += 1,
                            TokKind::RParen => {
                                depth -= 1;
                                if depth == 0 {
                                    j += 1;
                                    break;
                                }
                            }
                            _ => {}
                        }
                        j += 1;
                    }
                }
                Some((toks[i..j].to_vec(), j))
            }
            _ => {
                self.err(t.pos, format!("cobfront: '{}' cannot be a REPLACING operand", t.text));
                None
            }
        }
    }

    fn expand(&mut self, toks: Vec<Token>, file: u32, stack: &mut Vec<String>) -> Vec<Token> {
        let mut out = Vec::with_capacity(toks.len());
        let mut i = 0;
        while i < toks.len() {
            let t = &toks[i];
            if !t.is_word("COPY") {
                out.push(t.clone());
                i += 1;
                continue;
            }
            let copy_pos = t.pos;
            // COPY name [OF|IN library] [SUPPRESS [PRINTING]] [REPLACING ...] .
            let Some(nt) = toks.get(i + 1) else {
                self.err(copy_pos, "cobfront: COPY without a copybook name");
                break;
            };
            let name = match nt.kind {
                TokKind::Literal => nt.value.clone(),
                TokKind::Word | TokKind::Number | TokKind::Pic => nt.text.clone(),
                _ => {
                    self.err(nt.pos, "cobfront: COPY needs a copybook name");
                    i += 1;
                    continue;
                }
            };
            let mut j = i + 2;
            let mut library = None;
            if toks.get(j).map(|t| t.is_word("OF") || t.is_word("IN")).unwrap_or(false) {
                if let Some(l) = toks.get(j + 1) {
                    library = Some(if l.kind == TokKind::Literal {
                        l.value.clone()
                    } else {
                        l.text.clone()
                    });
                }
                j += 2;
            }
            if toks.get(j).map(|t| t.is_word("SUPPRESS")).unwrap_or(false) {
                j += 1;
                if toks.get(j).map(|t| t.is_word("PRINTING")).unwrap_or(false) {
                    j += 1;
                }
            }
            let mut rules = vec![];
            if toks.get(j).map(|t| t.is_word("REPLACING")).unwrap_or(false) {
                let (r, nj, ok) = self.parse_rules(&toks, j + 1, false);
                rules = r;
                j = nj;
                if !ok {
                    i = j.max(i + 1);
                    continue;
                }
            } else if toks.get(j).map(|t| t.kind == TokKind::Period).unwrap_or(false) {
                j += 1;
            } else {
                let p = toks.get(j).map(|t| t.pos).unwrap_or(copy_pos);
                self.err(p, format!("cobfront: COPY {}: expected a period", name));
            }
            i = j;

            let key = format!(
                "{}/{}",
                library.clone().unwrap_or_default().to_uppercase(),
                name.to_uppercase()
            );
            let mut use_ = CopyUse {
                name: name.clone(),
                library: library.clone(),
                file: None,
                pos: copy_pos,
                replacing: !rules.is_empty(),
            };
            if stack.contains(&key) {
                self.err(
                    copy_pos,
                    format!(
                        "cobfront: COPY {} includes itself (chain: {})",
                        name,
                        stack.join(" -> ")
                    ),
                );
                self.out.copies.push(use_);
                continue;
            }
            if stack.len() >= self.opts.max_copy_depth {
                self.err(
                    copy_pos,
                    format!("cobfront: COPY nesting deeper than {}", self.opts.max_copy_depth),
                );
                self.out.copies.push(use_);
                continue;
            }
            let from = self.out.files[file as usize].clone();
            match self.loader.load(&name, library.as_deref(), &from) {
                Err(why) => {
                    self.err(
                        copy_pos,
                        format!(
                            "cobfront: copybook {} not found ({}); add its directory with -I",
                            name, why
                        ),
                    );
                    self.out.copies.push(use_);
                }
                Ok((path, bytes)) => {
                    let fid = self.out.files.len() as u32;
                    self.out.files.push(path);
                    use_.file = Some(fid);
                    self.out.copies.push(use_);
                    let text = decode(&bytes);
                    // a copybook is read in the format in effect at its COPY statement
                    let fmt = self.formats[file as usize]
                        .iter()
                        .rev()
                        .find(|(l, _)| *l <= copy_pos.line)
                        .map(|(_, f)| *f)
                        .or(self.opts.read.format);
                    let ctoks = self.read_and_lex(&text, fid, fmt);
                    stack.push(key);
                    let mut ctoks = self.expand(ctoks, fid, stack);
                    stack.pop();
                    if !rules.is_empty() {
                        ctoks = apply_rules(&ctoks, &rules);
                    }
                    if let Some(f) = ctoks.first_mut() {
                        f.ws = true;
                    }
                    out.extend(ctoks);
                }
            }
            // whatever follows the COPY statement starts a new word
            if let Some(n) = toks.get(i) {
                if !n.ws {
                    let mut n2 = n.clone();
                    n2.ws = true;
                    out.push(n2);
                    i += 1;
                }
            }
        }
        out
    }

    fn apply_replace_statements(&mut self, toks: Vec<Token>) -> Vec<Token> {
        let mut active: Vec<Vec<Rule>> = vec![];
        let mut out = Vec::with_capacity(toks.len());
        let mut i = 0;
        while i < toks.len() {
            let t = &toks[i];
            if t.is_word("REPLACE") {
                let nx = toks.get(i + 1);
                let is_stmt = nx
                    .map(|n| {
                        n.kind == TokKind::Pseudo
                            || n.is_word("ALSO")
                            || n.is_word("OFF")
                            || n.is_word("LAST")
                            || n.is_word("LEADING")
                            || n.is_word("TRAILING")
                    })
                    .unwrap_or(false);
                if is_stmt {
                    let n = nx.unwrap();
                    if n.is_word("OFF")
                        || (n.is_word("LAST") && toks.get(i + 2).map(|t| t.is_word("OFF")).unwrap_or(false))
                    {
                        if n.is_word("LAST") {
                            active.pop();
                            i += 3;
                        } else {
                            active.clear();
                            i += 2;
                        }
                        if toks.get(i).map(|t| t.kind == TokKind::Period).unwrap_or(false) {
                            i += 1;
                        } else {
                            self.err(t.pos, "cobfront: REPLACE OFF needs a period");
                        }
                        continue;
                    }
                    let also = n.is_word("ALSO");
                    let start = if also { i + 2 } else { i + 1 };
                    let (rules, ni, _ok) = self.parse_rules(&toks, start, true);
                    if also {
                        active.push(rules);
                    } else {
                        active = vec![rules];
                    }
                    i = ni.max(i + 1);
                    continue;
                }
            }
            if !active.is_empty() {
                let mut matched = false;
                'outer: for level in active.iter().rev() {
                    for r in level {
                        if let Some((repl, len)) = try_rule(&toks, i, r) {
                            out.extend(repl);
                            i += len;
                            matched = true;
                            break 'outer;
                        }
                    }
                }
                if matched {
                    continue;
                }
            }
            out.push(t.clone());
            i += 1;
        }
        out
    }
}

/// Try one rule at `toks[i]`: the replacement tokens and how many it consumed.
fn try_rule(toks: &[Token], i: usize, r: &Rule) -> Option<(Vec<Token>, usize)> {
    let at = &toks[i];
    match r.mode {
        Mode::Whole => {
            if i + r.from.len() > toks.len() {
                return None;
            }
            for (k, f) in r.from.iter().enumerate() {
                if !toks[i + k].same_text(f) {
                    return None;
                }
            }
            let mut repl: Vec<Token> =
                r.to.iter()
                    .map(|t| {
                        let mut t = t.clone();
                        t.pos = at.pos;
                        t
                    })
                    .collect();
            if let Some(f) = repl.first_mut() {
                f.ws = at.ws;
            }
            // the token after the match keeps its own `ws`; when the replacement
            // is empty the next token inherits the match's leading whitespace
            if repl.is_empty() {
                if let Some(next) = toks.get(i + r.from.len()) {
                    if at.ws && !next.ws {
                        let mut n = next.clone();
                        n.ws = true;
                        return Some((vec![n], r.from.len() + 1));
                    }
                }
            }
            Some((repl, r.from.len()))
        }
        Mode::Leading | Mode::Trailing => {
            if !matches!(at.kind, TokKind::Word | TokKind::Number | TokKind::Pic) {
                return None;
            }
            let pat = &r.from[0].up;
            let up = &at.up;
            let to = r.to.first().map(|t| t.text.clone()).unwrap_or_default();
            let new = if r.mode == Mode::Leading {
                if !up.starts_with(pat.as_str()) {
                    return None;
                }
                format!("{}{}", to, &at.text[pat.len()..])
            } else {
                if !up.ends_with(pat.as_str()) {
                    return None;
                }
                format!("{}{}", &at.text[..at.text.len() - pat.len()], to)
            };
            if new.is_empty() {
                return Some((vec![], 1));
            }
            let mut v = lex_str(&new, at.pos);
            if let Some(f) = v.first_mut() {
                f.ws = at.ws;
            }
            if at.kind == TokKind::Pic && v.len() == 1 {
                v[0].kind = TokKind::Pic;
            }
            Some((v, 1))
        }
    }
}

fn apply_rules(toks: &[Token], rules: &[Rule]) -> Vec<Token> {
    let mut out = Vec::with_capacity(toks.len());
    let mut i = 0;
    'next: while i < toks.len() {
        for r in rules {
            if let Some((repl, len)) = try_rule(toks, i, r) {
                out.extend(repl);
                i += len;
                continue 'next;
            }
        }
        out.push(toks[i].clone());
        i += 1;
    }
    out
}

/// Glue word pieces that ended up touching after a partial-word replacement
/// (`CUST` `-NAME` -> `CUST-NAME`). The lexer never produces two touching
/// words by itself, so this only changes replaced text.
fn glue(toks: Vec<Token>) -> Vec<Token> {
    let wordish = |t: &Token| matches!(t.kind, TokKind::Word | TokKind::Number);
    let mut out: Vec<Token> = Vec::with_capacity(toks.len());
    for t in toks {
        if let Some(last) = out.last_mut() {
            if !t.ws && wordish(last) && wordish(&t) {
                let merged = format!("{}{}", last.text, t.text);
                let mut v = lex_str(&merged, last.pos);
                if v.len() == 1 {
                    let mut m = v.remove(0);
                    m.ws = last.ws;
                    *last = m;
                    continue;
                }
            }
        }
        out.push(t);
    }
    out
}

/// The tokens as free-format text, one sentence per line: `cobfront -E`.
pub fn render(toks: &[Token]) -> String {
    let mut s = String::new();
    let mut col = 0;
    for t in toks {
        let piece = match t.kind {
            TokKind::Exec => format!("EXEC {} {} END-EXEC", t.up, t.value),
            _ => t.text.clone(),
        };
        if t.kind == TokKind::Period {
            s.push('.');
            s.push('\n');
            col = 0;
            continue;
        }
        if col > 0 {
            if col + piece.len() > 200 {
                s.push('\n');
                col = 0;
            } else {
                s.push(' ');
                col += 1;
            }
        }
        s.push_str(&piece);
        col += piece.len();
    }
    if col > 0 {
        s.push('\n');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pp(main: &str, books: &[(&str, &str)]) -> (Vec<String>, Vec<Diagnostic>) {
        let mut l = MemLoader::default();
        for (n, t) in books {
            l.add(n, t);
        }
        let opts = Options {
            read: ReadOptions {
                format: Some(SourceFormat::Free),
                ..Default::default()
            },
            ..Default::default()
        };
        let r = preprocess(main, "main.cbl", &mut l, &opts);
        (r.tokens.iter().map(|t| t.text.clone()).collect(), r.diagnostics)
    }

    #[test]
    fn copy_replacing_partial_and_nested() {
        let (t, d) = pp(
            "COPY BOOK REPLACING ==:PFX:== BY ==CUST== ==(PFX)== BY ==XX== LEADING ==FOO== BY ==BAZ==.",
            &[
                ("BOOK", "01 :PFX:-REC. 05 (PFX)-AMT PIC 9. COPY INNER."),
                ("INNER", "05 :PFX:-IN PIC X. 05 FOO-BAR PIC X."),
            ],
        );
        assert!(d.is_empty(), "{:?}", d);
        assert_eq!(
            t.join(" "),
            "01 CUST-REC . 05 XX-AMT PIC 9 . 05 CUST-IN PIC X . 05 BAZ-BAR PIC X ."
        );
    }

    #[test]
    fn replace_statement_and_off() {
        let (t, d) = pp(
            "REPLACE ==DISPLAY 'A'== BY ==DISPLAY 'B'==. DISPLAY 'A' REPLACE OFF. DISPLAY 'A'.",
            &[],
        );
        assert!(d.is_empty(), "{:?}", d);
        assert_eq!(t.join(" "), "DISPLAY 'B' DISPLAY 'A' .");
    }

    #[test]
    fn word_replacing_and_missing_book() {
        let (t, _) = pp("COPY B REPLACING X BY Y \"A\" BY \"Q\".", &[("B", "MOVE \"A\" TO X.")]);
        assert_eq!(t.join(" "), "MOVE \"Q\" TO Y .");
        let (_, d) = pp("COPY NOPE.", &[]);
        assert_eq!(d.len(), 1);
        assert!(d[0].message.contains("NOPE"));
    }

    #[test]
    fn recursive_copy_is_an_error() {
        let (_, d) = pp("COPY A.", &[("A", "COPY B."), ("B", "COPY A.")]);
        assert!(d.iter().any(|d| d.message.contains("includes itself")), "{:?}", d);
    }
}
