//! The AST back to COBOL (free format). Expressions and conditions are fully
//! parenthesised and every statement with a body or a handler gets its scope
//! terminator, so the output says exactly what the tree says. Round-trip
//! tests compile both and compare what they print.

use crate::ast::*;

const WIDTH: usize = 200;

struct Out {
    lines: Vec<String>,
}

impl Out {
    fn line(&mut self, indent: usize, text: &str) {
        // wrap long lines at spaces outside literals
        let pad = " ".repeat(indent);
        let mut cur = pad.clone();
        let words = split_outside_literals(text);
        for w in words {
            if cur.trim().is_empty() {
                cur.push_str(&w);
            } else if cur.len() + 1 + w.len() > WIDTH {
                self.lines.push(cur);
                cur = format!("{}    {}", pad, w);
            } else {
                cur.push(' ');
                cur.push_str(&w);
            }
        }
        if !cur.trim().is_empty() {
            self.lines.push(cur);
        }
    }
}

fn split_outside_literals(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut q: Option<char> = None;
    for c in s.chars() {
        match q {
            Some(qc) => {
                cur.push(c);
                if c == qc {
                    q = None;
                }
            }
            None => {
                if c == '"' || c == '\'' {
                    q = Some(c);
                    cur.push(c);
                } else if c == ' ' {
                    if !cur.is_empty() {
                        out.push(std::mem::take(&mut cur));
                    }
                } else {
                    cur.push(c);
                }
            }
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn print_unit(u: &SourceUnit) -> String {
    let mut o = Out {
        lines: vec!["       >>SOURCE FORMAT FREE".to_string()],
    };
    for p in &u.programs {
        program(&mut o, p);
    }
    let mut s = o.lines.join("\n");
    s.push('\n');
    s
}

fn program(o: &mut Out, p: &Program) {
    o.line(0, "IDENTIFICATION DIVISION.");
    let mut id = format!(
        "{} {}",
        if p.is_function { "FUNCTION-ID." } else { "PROGRAM-ID." },
        p.name
    );
    if let Some(e) = &p.external_name {
        id.push_str(&format!(" AS \"{}\"", e.replace('"', "\"\"")));
    }
    if !p.attributes.is_empty() {
        id.push_str(&format!(" IS {}", p.attributes.join(" ")));
    }
    id.push('.');
    o.line(0, &id);
    environment(o, &p.environment);
    data(o, &p.data);
    if let Some(pd) = &p.procedure {
        procedure(o, pd);
    }
    for n in &p.nested {
        program(o, n);
    }
    o.line(
        0,
        &format!("END {} {}.", if p.is_function { "FUNCTION" } else { "PROGRAM" }, p.name),
    );
}

fn environment(o: &mut Out, e: &Environment) {
    let sn = &e.special_names;
    let has_sn = sn.decimal_point_comma
        || sn.currency_sign.is_some()
        || !sn.mnemonics.is_empty()
        || !sn.switch_conditions.is_empty()
        || !sn.classes.is_empty()
        || sn.crt_status.is_some()
        || sn.cursor.is_some()
        || !sn.other.is_empty();
    let config = e.source_computer.is_some() || e.object_computer.is_some() || has_sn || e.repository.is_some();
    if !config && e.files.is_empty() && e.io_control.is_none() {
        return;
    }
    o.line(0, "ENVIRONMENT DIVISION.");
    if config {
        o.line(0, "CONFIGURATION SECTION.");
        if let Some(s) = &e.source_computer {
            o.line(0, &format!("SOURCE-COMPUTER. {}.", s));
        }
        if let Some(s) = &e.object_computer {
            o.line(0, &format!("OBJECT-COMPUTER. {}.", s));
        }
        if has_sn {
            o.line(0, "SPECIAL-NAMES.");
            // switch condition names hang off their device entry; print them in order
            let mut devs: Vec<&String> = vec![];
            for (d, _) in &sn.mnemonics {
                if !devs.contains(&d) {
                    devs.push(d);
                }
            }
            for (d, _, _) in &sn.switch_conditions {
                if !devs.contains(&d) {
                    devs.push(d);
                }
            }
            for dev in devs {
                let mut s = dev.clone();
                for (d, m) in &sn.mnemonics {
                    if d == dev {
                        s.push_str(&format!(" IS {}", m));
                    }
                }
                for (d, c, on) in &sn.switch_conditions {
                    if d == dev {
                        s.push_str(&format!(" {} STATUS IS {}", if *on { "ON" } else { "OFF" }, c));
                    }
                }
                o.line(4, &s);
            }
            for c in &sn.classes {
                let mut s = format!("CLASS {} IS", c.name);
                for (a, b) in &c.ranges {
                    s.push(' ');
                    s.push_str(&a.text);
                    if let Some(b) = b {
                        s.push_str(&format!(" THRU {}", b.text));
                    }
                }
                o.line(4, &s);
            }
            for x in &sn.other {
                o.line(4, x);
            }
            if let Some(c) = &sn.currency_sign {
                let mut s = format!("CURRENCY SIGN IS \"{}\"", c);
                if let Some(p) = &sn.currency_picture_symbol {
                    s.push_str(&format!(" WITH PICTURE SYMBOL \"{}\"", p));
                }
                o.line(4, &s);
            }
            if let Some(c) = &sn.crt_status {
                o.line(4, &format!("CRT STATUS IS {}", c));
            }
            if let Some(c) = &sn.cursor {
                o.line(4, &format!("CURSOR IS {}", c));
            }
            if sn.decimal_point_comma {
                o.line(4, "DECIMAL-POINT IS COMMA");
            }
            o.line(4, ".");
        }
        if let Some(r) = &e.repository {
            o.line(0, &format!("REPOSITORY. {}.", r));
        }
    }
    if !e.files.is_empty() || e.io_control.is_some() {
        o.line(0, "INPUT-OUTPUT SECTION.");
        if !e.files.is_empty() {
            o.line(0, "FILE-CONTROL.");
            for f in &e.files {
                let mut s = format!(
                    "SELECT {}{} ASSIGN TO {}",
                    if f.optional { "OPTIONAL " } else { "" },
                    f.name,
                    f.assign.join(" ")
                );
                match f.organization {
                    Organization::Sequential => s.push_str(" ORGANIZATION IS SEQUENTIAL"),
                    Organization::LineSequential => s.push_str(" ORGANIZATION IS LINE SEQUENTIAL"),
                    Organization::Relative => s.push_str(" ORGANIZATION IS RELATIVE"),
                    Organization::Indexed => s.push_str(" ORGANIZATION IS INDEXED"),
                    Organization::Unspecified => {}
                }
                match f.access {
                    Access::Sequential => s.push_str(" ACCESS MODE IS SEQUENTIAL"),
                    Access::Random => s.push_str(" ACCESS MODE IS RANDOM"),
                    Access::Dynamic => s.push_str(" ACCESS MODE IS DYNAMIC"),
                    Access::Unspecified => {}
                }
                if let Some(k) = &f.record_key {
                    s.push_str(&format!(" RECORD KEY IS {}", ident(k)));
                }
                for (k, d) in &f.alternate_keys {
                    s.push_str(&format!(
                        " ALTERNATE RECORD KEY IS {}{}",
                        ident(k),
                        if *d { " WITH DUPLICATES" } else { "" }
                    ));
                }
                if let Some(k) = &f.relative_key {
                    s.push_str(&format!(" RELATIVE KEY IS {}", ident(k)));
                }
                if let Some(k) = &f.file_status {
                    s.push_str(&format!(" FILE STATUS IS {}", ident(k)));
                }
                for x in &f.other {
                    if !x.starts_with("FILE STATUS second") && !x.starts_with("RECORD KEY") {
                        s.push(' ');
                        s.push_str(x);
                    }
                }
                s.push('.');
                o.line(4, &s);
            }
        }
        if let Some(io) = &e.io_control {
            o.line(0, &format!("I-O-CONTROL. {}.", io));
        }
    }
}

fn data(o: &mut Out, d: &DataDivision) {
    if d.files.is_empty()
        && d.working_storage.is_empty()
        && d.local_storage.is_empty()
        && d.linkage.is_empty()
        && d.screen.is_empty()
        && d.other_sections.is_empty()
    {
        return;
    }
    o.line(0, "DATA DIVISION.");
    if !d.files.is_empty() {
        o.line(0, "FILE SECTION.");
        for f in &d.files {
            let mut s = format!("{} {}", if f.sort { "SD" } else { "FD" }, f.name);
            if let Some(b) = &f.block_contains {
                s.push_str(&format!(" BLOCK {}", b));
            }
            match (f.record_min, f.record_max, &f.record_depending) {
                (_, _, Some(dep)) => {
                    s.push_str(" RECORD IS VARYING IN SIZE");
                    if let Some(a) = f.record_min {
                        s.push_str(&format!(" FROM {}", a));
                    }
                    if let Some(b) = f.record_max {
                        s.push_str(&format!(" TO {}", b));
                    }
                    s.push_str(&format!(" CHARACTERS DEPENDING ON {}", ident(dep)));
                }
                (Some(a), Some(b), None) => s.push_str(&format!(" RECORD CONTAINS {} TO {} CHARACTERS", a, b)),
                (None, Some(b), None) => s.push_str(&format!(" RECORD CONTAINS {} CHARACTERS", b)),
                _ => {}
            }
            if let Some(l) = &f.label_records {
                s.push_str(&format!(" LABEL RECORDS ARE {}", l));
            }
            if let Some(r) = &f.recording_mode {
                s.push_str(&format!(" RECORDING MODE IS {}", r));
            }
            if let Some(l) = &f.linage {
                s.push_str(&format!(" LINAGE {}", l));
            }
            for x in &f.other {
                s.push(' ');
                s.push_str(x);
            }
            if let Some(st) = &f.file_status {
                s.push_str(&format!(" STATUS IS {}", ident(st)));
            }
            s.push('.');
            o.line(0, &s);
            for it in &f.records {
                item(o, it, 0);
            }
        }
    }
    for (name, items) in [
        ("WORKING-STORAGE", &d.working_storage),
        ("LOCAL-STORAGE", &d.local_storage),
        ("LINKAGE", &d.linkage),
        ("SCREEN", &d.screen),
    ] {
        if !items.is_empty() {
            o.line(0, &format!("{} SECTION.", name));
            for it in items {
                item(o, it, 0);
            }
        }
    }
    for (name, raw) in &d.other_sections {
        o.line(0, &format!("{} SECTION.", name));
        o.line(0, raw);
    }
}

fn usage_word(u: &Usage) -> String {
    match u {
        Usage::Display => "DISPLAY".into(),
        Usage::Binary => "BINARY".into(),
        Usage::NativeBinary { word } => word.clone(),
        Usage::Packed => "PACKED-DECIMAL".into(),
        Usage::PackedUnsigned => "COMP-6".into(),
        Usage::Float { word } => word.clone(),
        Usage::FixedBinary { word, signed } => {
            if word.starts_with("BINARY-") {
                format!("{} {}", word, if *signed { "SIGNED" } else { "UNSIGNED" })
            } else {
                word.clone()
            }
        }
        Usage::Index => "INDEX".into(),
        Usage::Pointer { word } => word.clone(),
        Usage::National => "NATIONAL".into(),
        Usage::Other { word } => word.clone(),
    }
}

fn value(v: &Value) -> String {
    match v {
        Value::Literal { lit } => lit.text.clone(),
        Value::Figurative { fig, all } => format!("{}{}", if *all { "ALL " } else { "" }, figurative(*fig)),
        Value::AllLiteral { lit } => format!("ALL {}", lit.text),
    }
}

fn figurative(f: Figurative) -> &'static str {
    match f {
        Figurative::Zero => "ZERO",
        Figurative::Space => "SPACE",
        Figurative::HighValue => "HIGH-VALUE",
        Figurative::LowValue => "LOW-VALUE",
        Figurative::Quote => "QUOTE",
        Figurative::Null => "NULL",
    }
}

fn item(o: &mut Out, it: &DataItem, depth: usize) {
    let mut s = format!("{:02} {}", it.level, it.name.clone().unwrap_or_else(|| "FILLER".into()));
    if let Some(c) = &it.constant {
        if it.level == 78 {
            s.push_str(&format!(" VALUE {}", expr(c)));
        } else {
            s.push_str(&format!(" CONSTANT AS {}", expr(c)));
        }
    }
    if let Some(r) = &it.redefines {
        s.push_str(&format!(" REDEFINES {}", r));
    }
    if it.external {
        s.push_str(" EXTERNAL");
        if let Some(n) = &it.external_name {
            s.push_str(&format!(" AS \"{}\"", n));
        }
    }
    if it.global {
        s.push_str(" GLOBAL");
    }
    if it.based {
        s.push_str(" BASED");
    }
    if let Some(p) = &it.picture {
        s.push_str(&format!(" PIC {}", p.text));
    }
    if let Some(u) = &it.usage {
        s.push_str(&format!(" USAGE {}", usage_word(u)));
    }
    if let Some(sg) = &it.sign {
        s.push_str(&format!(
            " SIGN IS {}{}",
            if sg.leading { "LEADING" } else { "TRAILING" },
            if sg.separate { " SEPARATE" } else { "" }
        ));
    }
    for oc in it.occurs.iter().chain(it.inner_occurs.iter()) {
        if oc.min != oc.max || oc.depending_on.is_some() {
            s.push_str(&format!(" OCCURS {} TO {} TIMES", oc.min, oc.max));
        } else {
            s.push_str(&format!(" OCCURS {} TIMES", oc.max));
        }
        if let Some(d) = &oc.depending_on {
            s.push_str(&format!(" DEPENDING ON {}", ident(d)));
        }
        for (asc, keys) in &oc.keys {
            s.push_str(&format!(
                " {} KEY IS {}",
                if *asc { "ASCENDING" } else { "DESCENDING" },
                keys.iter().map(ident).collect::<Vec<_>>().join(" ")
            ));
        }
        if !oc.indexed_by.is_empty() {
            s.push_str(&format!(" INDEXED BY {}", oc.indexed_by.join(" ")));
        }
    }
    if it.synchronized {
        s.push_str(" SYNCHRONIZED");
    }
    if it.justified {
        s.push_str(" JUSTIFIED RIGHT");
    }
    if it.blank_when_zero {
        s.push_str(" BLANK WHEN ZERO");
    }
    if let Some(v) = &it.value {
        s.push_str(&format!(" VALUE {}", value(v)));
    }
    if it.condition_any {
        s.push_str(" VALUE ANY");
    }
    if !it.condition_values.is_empty() {
        s.push_str(" VALUES");
        for cv in &it.condition_values {
            s.push_str(&format!(" {}", value(&cv.from)));
            if let Some(t) = &cv.thru {
                s.push_str(&format!(" THRU {}", value(t)));
            }
        }
    }
    if let Some(f) = &it.false_value {
        s.push_str(&format!(" FALSE IS {}", value(f)));
    }
    if let Some((a, b)) = &it.renames {
        s.push_str(&format!(" RENAMES {}", ident(a)));
        if let Some(b) = b {
            s.push_str(&format!(" THRU {}", ident(b)));
        }
    }
    for x in &it.other {
        s.push(' ');
        s.push_str(x);
    }
    s.push('.');
    o.line(depth * 2, &s);
    for c in &it.children {
        item(o, c, depth + 1);
    }
}

fn procedure(o: &mut Out, pd: &ProcedureDivision) {
    let mut s = "PROCEDURE DIVISION".to_string();
    if !pd.using.is_empty() {
        s.push_str(" USING");
        for u in &pd.using {
            s.push_str(&format!(
                " BY {} {}{}",
                pass(u.mode),
                if u.optional { "OPTIONAL " } else { "" },
                ident(&u.name)
            ));
        }
    }
    if let Some(r) = &pd.returning {
        s.push_str(&format!(" RETURNING {}", ident(r)));
    }
    s.push('.');
    o.line(0, &s);
    if !pd.declaratives.is_empty() {
        o.line(0, "DECLARATIVES.");
        for sec in &pd.declaratives {
            section(o, sec);
        }
        o.line(0, "END DECLARATIVES.");
    }
    for sec in &pd.sections {
        section(o, sec);
    }
}

fn pass(m: PassMode) -> &'static str {
    match m {
        PassMode::Reference => "REFERENCE",
        PassMode::Content => "CONTENT",
        PassMode::Value => "VALUE",
    }
}

fn section(o: &mut Out, s: &Section) {
    if !s.name.is_empty() {
        match s.segment {
            Some(n) => o.line(0, &format!("{} SECTION {}.", s.name, n)),
            None => o.line(0, &format!("{} SECTION.", s.name)),
        }
        if let Some(u) = &s.use_statement {
            o.line(4, &format!("{}.", u));
        }
    }
    for p in &s.paragraphs {
        if !p.name.is_empty() {
            o.line(0, &format!("{}.", p.name));
        }
        for se in &p.sentences {
            for st in &se.statements {
                stmt(o, st, 4);
            }
            o.line(4, ".");
        }
    }
}

// ---------------------------------------------------------------- expressions

pub fn ident(i: &Ident) -> String {
    let mut s = i.name.clone();
    for q in &i.qualifiers {
        s.push_str(&format!(" OF {}", q));
    }
    if !i.subscripts.is_empty() {
        let subs: Vec<String> = i
            .subscripts
            .iter()
            .map(|x| match x {
                Subscript::All => "ALL".into(),
                Subscript::Expr { expr: e } => list_item(e),
            })
            .collect();
        s.push_str(&format!(" ({})", subs.join(", ")));
    }
    if let Some(r) = &i.refmod {
        s.push_str(&refmod(r));
    }
    s
}

fn refmod(r: &RefMod) -> String {
    match &r.length {
        Some(l) => format!(" ({}:{})", expr(&r.start), expr(l)),
        None => format!(" ({}:)", expr(&r.start)),
    }
}

pub fn operand(op: &Operand) -> String {
    match op {
        Operand::Ident { ident: i } => ident(i),
        Operand::Literal { lit } => lit.text.clone(),
        Operand::Figurative { fig } => figurative(*fig).into(),
        Operand::AllLiteral { lit } => format!("ALL {}", lit.text),
        Operand::Function { call } => {
            let mut s = format!("FUNCTION {}", call.name);
            if !call.args.is_empty() {
                let mut a = call.args.iter().map(list_item).collect::<Vec<_>>().join(", ");
                if let Some(m) = &call.modifier {
                    a.push(' ');
                    a.push_str(m);
                }
                s.push_str(&format!(" ({})", a));
            }
            if let Some(r) = &call.refmod {
                s.push_str(&refmod(r));
            }
            s
        }
        Operand::LengthOf { ident: i } => format!("LENGTH OF {}", ident(i)),
        Operand::AddressOf { ident: i } => format!("ADDRESS OF {}", ident(i)),
    }
}

/// An expression in a subscript or argument list: no outer parentheses, which
/// after a data name would read as its subscript (`MIN (A, (B - C))` is
/// `MIN (A (B - C))` to a COBOL parser).
fn list_item(e: &Expr) -> String {
    match e {
        Expr::Binary { op, left, right } => format!("{} {} {}", expr(left), op.symbol(), expr(right)),
        _ => expr(e),
    }
}

pub fn expr(e: &Expr) -> String {
    match e {
        Expr::Operand { operand: o } => operand(o),
        Expr::Neg { expr: x } => format!("(- {})", expr(x)),
        Expr::Plus { expr: x } => format!("(+ {})", expr(x)),
        Expr::Binary { op, left, right } => format!("({} {} {})", expr(left), op.symbol(), expr(right)),
    }
}

pub fn cond(c: &Cond) -> String {
    match c {
        Cond::Relation { left, op, right } => format!("({} {} {})", expr(left), op.symbol(), expr(right)),
        Cond::Class { operand: x, class, not } => {
            let cl = match class {
                ClassTest::Numeric => "NUMERIC".to_string(),
                ClassTest::Alphabetic => "ALPHABETIC".into(),
                ClassTest::AlphabeticLower => "ALPHABETIC-LOWER".into(),
                ClassTest::AlphabeticUpper => "ALPHABETIC-UPPER".into(),
                ClassTest::Named { name } => name.clone(),
            };
            format!("({} IS {}{})", expr(x), if *not { "NOT " } else { "" }, cl)
        }
        Cond::Sign { operand: x, sign, not } => {
            let sg = match sign {
                SignTest::Positive => "POSITIVE",
                SignTest::Negative => "NEGATIVE",
                SignTest::Zero => "ZERO",
            };
            format!("({} IS {}{})", expr(x), if *not { "NOT " } else { "" }, sg)
        }
        Cond::Name { ident: i } => ident(i),
        Cond::Omitted { ident: i, not } => format!("({} IS {}OMITTED)", ident(i), if *not { "NOT " } else { "" }),
        Cond::Not { cond: x } => format!("(NOT {})", cond(x)),
        Cond::And { left, right } => format!("({} AND {})", cond(left), cond(right)),
        Cond::Or { left, right } => format!("({} OR {})", cond(left), cond(right)),
    }
}

// ---------------------------------------------------------------- statements

fn targets(t: &[Target]) -> String {
    t.iter()
        .map(|t| {
            let mut s = ident(&t.ident);
            if let Some(r) = &t.rounded {
                s.push_str(" ROUNDED");
                if let Some(m) = &r.mode {
                    s.push_str(&format!(" MODE IS {}", m));
                }
            }
            s
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn ops(v: &[Operand]) -> String {
    v.iter().map(operand).collect::<Vec<_>>().join(" ")
}

fn body(o: &mut Out, v: &[Statement], ind: usize) {
    for s in v {
        stmt(o, s, ind);
    }
}

fn handlers(o: &mut Out, hs: &[Handler], ind: usize) {
    for h in hs {
        let k = match h.kind {
            HandlerKind::SizeError => "ON SIZE ERROR",
            HandlerKind::AtEnd => "AT END",
            HandlerKind::InvalidKey => "INVALID KEY",
            HandlerKind::Overflow => "ON OVERFLOW",
            HandlerKind::Exception => "ON EXCEPTION",
            HandlerKind::EndOfPage => "AT END-OF-PAGE",
        };
        o.line(ind, &format!("{}{}", if h.not { "NOT " } else { "" }, k));
        if h.body.is_empty() {
            o.line(ind + 4, "CONTINUE");
        }
        body(o, &h.body, ind + 4);
    }
}

fn with_handlers(o: &mut Out, ind: usize, head: String, hs: &[Handler], end: &str) {
    o.line(ind, &head);
    if !hs.is_empty() {
        handlers(o, hs, ind + 2);
        o.line(ind, end);
    }
}

fn bounds(b: &[BeforeAfter]) -> String {
    b.iter()
        .map(|x| {
            format!(
                " {} INITIAL {}",
                if x.after { "AFTER" } else { "BEFORE" },
                operand(&x.value)
            )
        })
        .collect::<String>()
}

fn inspect_mode(m: InspectMode) -> &'static str {
    match m {
        InspectMode::Characters => "CHARACTERS",
        InspectMode::All => "ALL",
        InspectMode::Leading => "LEADING",
        InspectMode::First => "FIRST",
        InspectMode::Trailing => "TRAILING",
    }
}

fn branch(o: &mut Out, b: &Branch, ind: usize) {
    match b {
        Branch::NextSentence => o.line(ind, "NEXT SENTENCE"),
        Branch::Statements { body: v } => {
            if v.is_empty() {
                o.line(ind, "CONTINUE");
            }
            body(o, v, ind);
        }
    }
}

fn perform_target(t: &PerformTarget) -> String {
    match &t.thru {
        Some(th) => format!("{} THRU {}", t.from, th),
        None => t.from.clone(),
    }
}

fn stmt(o: &mut Out, st: &Statement, ind: usize) {
    match &st.stmt {
        Stmt::Accept {
            target,
            from,
            handlers: hs,
        } => {
            let mut s = format!("ACCEPT {}", ident(target));
            if let Some(f) = from {
                s.push_str(&format!(" FROM {}", f.join(" ")));
            }
            with_handlers(o, ind, s, hs, "END-ACCEPT");
        }
        Stmt::Display {
            items,
            upon,
            no_advancing,
            handlers: hs,
        } => {
            let mut s = format!("DISPLAY {}", ops(items));
            if let Some(u) = upon {
                s.push_str(&format!(" UPON {}", u));
            }
            if *no_advancing {
                s.push_str(" WITH NO ADVANCING");
            }
            with_handlers(o, ind, s, hs, "END-DISPLAY");
        }
        Stmt::Move {
            corresponding,
            from,
            to,
        } => {
            o.line(
                ind,
                &format!(
                    "MOVE {}{} TO {}",
                    if *corresponding { "CORRESPONDING " } else { "" },
                    operand(from),
                    to.iter().map(ident).collect::<Vec<_>>().join(" ")
                ),
            );
        }
        Stmt::Add {
            corresponding,
            operands,
            to,
            giving,
            handlers: hs,
        } => {
            let mut s = format!(
                "ADD {}{}",
                if *corresponding { "CORRESPONDING " } else { "" },
                ops(operands)
            );
            if !to.is_empty() {
                s.push_str(&format!(" TO {}", targets(to)));
            }
            if !giving.is_empty() {
                s.push_str(&format!(" GIVING {}", targets(giving)));
            }
            with_handlers(o, ind, s, hs, "END-ADD");
        }
        Stmt::Subtract {
            corresponding,
            operands,
            from,
            giving,
            handlers: hs,
        } => {
            // no FROM (extension subtract_without_from): 0 - operands
            let mut s = format!(
                "SUBTRACT {}{} FROM {}",
                if *corresponding { "CORRESPONDING " } else { "" },
                ops(operands),
                if from.is_empty() {
                    "0".to_string()
                } else {
                    targets(from)
                }
            );
            if !giving.is_empty() {
                s.push_str(&format!(" GIVING {}", targets(giving)));
            }
            with_handlers(o, ind, s, hs, "END-SUBTRACT");
        }
        Stmt::Multiply {
            operand: a,
            by,
            by_operand,
            giving,
            handlers: hs,
        } => {
            let s = match by_operand {
                Some(b) => format!("MULTIPLY {} BY {} GIVING {}", operand(a), operand(b), targets(giving)),
                None => format!("MULTIPLY {} BY {}", operand(a), targets(by)),
            };
            with_handlers(o, ind, s, hs, "END-MULTIPLY");
        }
        Stmt::Divide {
            operand: a,
            into,
            targets: t,
            other,
            giving,
            remainder,
            handlers: hs,
        } => {
            let kw = if *into { "INTO" } else { "BY" };
            let mut s = match other {
                Some(b) => format!("DIVIDE {} {} {} GIVING {}", operand(a), kw, operand(b), targets(giving)),
                None => format!("DIVIDE {} {} {}", operand(a), kw, targets(t)),
            };
            if let Some(r) = remainder {
                s.push_str(&format!(" REMAINDER {}", ident(r)));
            }
            with_handlers(o, ind, s, hs, "END-DIVIDE");
        }
        Stmt::Compute {
            targets: t,
            expr: e,
            handlers: hs,
        } => {
            with_handlers(
                o,
                ind,
                format!("COMPUTE {} = {}", targets(t), expr(e)),
                hs,
                "END-COMPUTE",
            );
        }
        Stmt::Initialize {
            targets: t,
            with_filler,
            to_value,
            replacing,
            to_default,
        } => {
            let mut s = format!("INITIALIZE {}", t.iter().map(ident).collect::<Vec<_>>().join(" "));
            if *with_filler {
                s.push_str(" WITH FILLER");
            }
            if let Some(v) = to_value {
                s.push_str(&format!(" {} TO VALUE", v));
            }
            if !replacing.is_empty() {
                s.push_str(" REPLACING");
                for r in replacing {
                    s.push_str(&format!(" {} DATA BY {}", r.category, operand(&r.value)));
                }
            }
            if *to_default {
                s.push_str(" TO DEFAULT");
            }
            o.line(ind, &s);
        }
        Stmt::If {
            cond: c,
            then,
            otherwise,
        } => {
            o.line(ind, &format!("IF {}", cond(c)));
            branch(o, then, ind + 4);
            if let Some(e) = otherwise {
                o.line(ind, "ELSE");
                branch(o, e, ind + 4);
            }
            o.line(ind, "END-IF");
        }
        Stmt::Evaluate { subjects, whens, other } => {
            let subj: Vec<String> = subjects
                .iter()
                .map(|s| match s {
                    EvalSubject::True => "TRUE".into(),
                    EvalSubject::False => "FALSE".into(),
                    EvalSubject::Expr { expr: e } => expr(e),
                    EvalSubject::Cond { cond: c } => cond(c),
                })
                .collect();
            o.line(ind, &format!("EVALUATE {}", subj.join(" ALSO ")));
            for w in whens {
                for objs in &w.conditions {
                    let os: Vec<String> = objs
                        .iter()
                        .map(|x| match x {
                            EvalObject::Any => "ANY".into(),
                            EvalObject::True => "TRUE".into(),
                            EvalObject::False => "FALSE".into(),
                            EvalObject::Cond { cond: c } => cond(c),
                            EvalObject::Value { not, from, thru } => {
                                let mut s = format!("{}{}", if *not { "NOT " } else { "" }, expr(from));
                                if let Some(t) = thru {
                                    s.push_str(&format!(" THRU {}", expr(t)));
                                }
                                s
                            }
                        })
                        .collect();
                    o.line(ind + 2, &format!("WHEN {}", os.join(" ALSO ")));
                }
                if w.body.is_empty() {
                    o.line(ind + 4, "CONTINUE");
                }
                body(o, &w.body, ind + 4);
            }
            if let Some(ot) = other {
                o.line(ind + 2, "WHEN OTHER");
                if ot.is_empty() {
                    o.line(ind + 4, "CONTINUE");
                }
                body(o, ot, ind + 4);
            }
            o.line(ind, "END-EVALUATE");
        }
        Stmt::Perform { target, kind, body: b } => {
            let mut s = "PERFORM".to_string();
            if let Some(t) = target {
                s.push_str(&format!(" {}", perform_target(t)));
            }
            match kind {
                PerformKind::Once => {}
                PerformKind::Forever => s.push_str(" FOREVER"),
                PerformKind::Times { count } => s.push_str(&format!(" {} TIMES", operand(count))),
                PerformKind::Until { test_after, cond: c } => s.push_str(&format!(
                    " WITH TEST {} UNTIL {}",
                    if *test_after { "AFTER" } else { "BEFORE" },
                    cond(c)
                )),
                PerformKind::Varying { test_after, clauses } => {
                    s.push_str(&format!(" WITH TEST {}", if *test_after { "AFTER" } else { "BEFORE" }));
                    for (k, c) in clauses.iter().enumerate() {
                        s.push_str(&format!(
                            " {} {} FROM {} BY {} UNTIL {}",
                            if k == 0 { "VARYING" } else { "AFTER" },
                            ident(&c.var),
                            expr(&c.from),
                            expr(&c.by),
                            cond(&c.until)
                        ));
                    }
                }
            }
            o.line(ind, &s);
            if let Some(b) = b {
                if b.is_empty() {
                    o.line(ind + 4, "CONTINUE");
                }
                body(o, b, ind + 4);
                o.line(ind, "END-PERFORM");
            }
        }
        Stmt::GoTo { targets: t, depending } => {
            let mut s = format!("GO TO {}", t.join(" "));
            if let Some(d) = depending {
                s.push_str(&format!(" DEPENDING ON {}", ident(d)));
            }
            o.line(ind, s.trim_end());
        }
        Stmt::Alter { pairs } => {
            let s = pairs
                .iter()
                .map(|(a, b)| format!("{} TO PROCEED TO {}", a, b))
                .collect::<Vec<_>>()
                .join(" ");
            o.line(ind, &format!("ALTER {}", s));
        }
        Stmt::Call {
            program: p,
            using,
            returning,
            handlers: hs,
        } => {
            let mut s = format!("CALL {}", operand(p));
            if !using.is_empty() {
                s.push_str(" USING");
                for a in using {
                    match &a.value {
                        Some(v) => s.push_str(&format!(" BY {} {}", pass(a.mode), operand(v))),
                        None => s.push_str(" OMITTED"),
                    }
                }
            }
            if let Some(r) = returning {
                s.push_str(&format!(" RETURNING {}", ident(r)));
            }
            with_handlers(o, ind, s, hs, "END-CALL");
        }
        Stmt::Cancel { programs } => o.line(ind, &format!("CANCEL {}", ops(programs))),
        Stmt::Stop { kind } => match kind {
            StopKind::Run { returning: Some(r) } => o.line(ind, &format!("STOP RUN RETURNING {}", operand(r))),
            StopKind::Run { returning: None } => o.line(ind, "STOP RUN"),
            StopKind::Literal { value: v } => o.line(ind, &format!("STOP {}", operand(v))),
        },
        Stmt::GoBack { returning } => match returning {
            Some(r) => o.line(ind, &format!("GOBACK RETURNING {}", operand(r))),
            None => o.line(ind, "GOBACK"),
        },
        Stmt::Exit { kind } => {
            let s = match kind {
                ExitKind::Plain => "EXIT".to_string(),
                ExitKind::Program { returning: Some(r) } => format!("EXIT PROGRAM RETURNING {}", operand(r)),
                ExitKind::Program { returning: None } => "EXIT PROGRAM".into(),
                ExitKind::Perform { cycle } => format!("EXIT PERFORM{}", if *cycle { " CYCLE" } else { "" }),
                ExitKind::Paragraph => "EXIT PARAGRAPH".into(),
                ExitKind::Section => "EXIT SECTION".into(),
                ExitKind::Function => "EXIT FUNCTION".into(),
            };
            o.line(ind, &s);
        }
        Stmt::Continue => o.line(ind, "CONTINUE"),
        Stmt::NextSentence => o.line(ind, "NEXT SENTENCE"),
        Stmt::String {
            sources,
            into,
            pointer,
            handlers: hs,
        } => {
            let mut s = "STRING".to_string();
            for src in sources {
                s.push_str(&format!(
                    " {} DELIMITED BY {}",
                    ops(&src.items),
                    src.delimiter.as_ref().map(operand).unwrap_or_else(|| "SIZE".into())
                ));
            }
            s.push_str(&format!(" INTO {}", ident(into)));
            if let Some(p) = pointer {
                s.push_str(&format!(" WITH POINTER {}", ident(p)));
            }
            with_handlers(o, ind, s, hs, "END-STRING");
        }
        Stmt::Unstring {
            source,
            delimiters,
            into,
            pointer,
            tallying,
            counts,
            handlers: hs,
        } => {
            let mut s = format!("UNSTRING {}", operand(source));
            if !delimiters.is_empty() {
                let d: Vec<String> = delimiters
                    .iter()
                    .map(|d| match &d.value {
                        Some(v) => format!("{}{}", if d.all { "ALL " } else { "" }, operand(v)),
                        None => "SIZE".to_string(),
                    })
                    .collect();
                s.push_str(&format!(" DELIMITED BY {}", d.join(" OR ")));
            }
            s.push_str(" INTO");
            for t in into {
                s.push_str(&format!(" {}", ident(&t.target)));
                if let Some(d) = &t.delimiter_in {
                    s.push_str(&format!(" DELIMITER IN {}", ident(d)));
                }
                if let Some(c) = &t.count_in {
                    s.push_str(&format!(" COUNT IN {}", ident(c)));
                }
            }
            if !counts.is_empty() {
                s.push_str(&format!(
                    " COUNTS IN {}",
                    counts.iter().map(ident).collect::<Vec<_>>().join(" ")
                ));
            }
            if let Some(p) = pointer {
                s.push_str(&format!(" WITH POINTER {}", ident(p)));
            }
            if let Some(t) = tallying {
                s.push_str(&format!(" TALLYING IN {}", ident(t)));
            }
            with_handlers(o, ind, s, hs, "END-UNSTRING");
        }
        Stmt::Inspect {
            target,
            tallying,
            replacing,
            converting,
        } => {
            let mut s = format!("INSPECT {}", operand(target));
            if !tallying.is_empty() {
                s.push_str(" TALLYING");
                for t in tallying {
                    s.push_str(&format!(" {} FOR", ident(&t.counter)));
                    for it in &t.items {
                        s.push_str(&format!(" {}", inspect_mode(it.mode)));
                        if let Some(v) = &it.value {
                            s.push_str(&format!(" {}", operand(v)));
                        }
                        s.push_str(&bounds(&it.bounds));
                    }
                }
            }
            if !replacing.is_empty() {
                s.push_str(" REPLACING");
                for r in replacing {
                    s.push_str(&format!(" {}", inspect_mode(r.mode)));
                    if let Some(f) = &r.from {
                        s.push_str(&format!(" {}", operand(f)));
                    }
                    s.push_str(&format!(" BY {}{}", operand(&r.to), bounds(&r.bounds)));
                }
            }
            if let Some(c) = converting {
                s.push_str(&format!(
                    " CONVERTING {} TO {}{}",
                    operand(&c.from),
                    operand(&c.to),
                    bounds(&c.bounds)
                ));
            }
            o.line(ind, &s);
        }
        Stmt::Set { targets: t, action } => {
            let a = match action {
                SetAction::To { value: v } => format!("TO {}", operand(v)),
                SetAction::ToTrue => "TO TRUE".into(),
                SetAction::ToFalse => "TO FALSE".into(),
                SetAction::ToOn => "TO ON".into(),
                SetAction::ToOff => "TO OFF".into(),
                SetAction::ToNull => "TO NULL".into(),
                SetAction::UpBy { value: v } => format!("UP BY {}", operand(v)),
                SetAction::DownBy { value: v } => format!("DOWN BY {}", operand(v)),
                SetAction::ToEntry { value: v } => format!("TO ENTRY {}", operand(v)),
                SetAction::ToAddressOf { ident: i } => format!("TO ADDRESS OF {}", ident(i)),
            };
            o.line(ind, &format!("SET {} {}", ops(t), a));
        }
        Stmt::Search {
            all,
            table,
            varying,
            at_end,
            whens,
        } => {
            let mut s = format!("SEARCH {}{}", if *all { "ALL " } else { "" }, ident(table));
            if let Some(v) = varying {
                s.push_str(&format!(" VARYING {}", ident(v)));
            }
            o.line(ind, &s);
            if let Some(a) = at_end {
                o.line(ind + 2, "AT END");
                if a.is_empty() {
                    o.line(ind + 4, "CONTINUE");
                }
                body(o, a, ind + 4);
            }
            for w in whens {
                o.line(ind + 2, &format!("WHEN {}", cond(&w.cond)));
                match &w.body {
                    None => o.line(ind + 4, "NEXT SENTENCE"),
                    Some(b) => {
                        if b.is_empty() {
                            o.line(ind + 4, "CONTINUE");
                        }
                        body(o, b, ind + 4);
                    }
                }
            }
            o.line(ind, "END-SEARCH");
        }
        Stmt::Open { entries } => {
            let s: Vec<String> = entries
                .iter()
                .map(|e| {
                    let m = match e.mode {
                        OpenMode::Input => "INPUT",
                        OpenMode::Output => "OUTPUT",
                        OpenMode::InputOutput => "I-O",
                        OpenMode::Extend => "EXTEND",
                    };
                    format!("{} {}", m, e.files.join(" "))
                })
                .collect();
            o.line(ind, &format!("OPEN {}", s.join(" ")));
        }
        Stmt::Close { files } => o.line(ind, &format!("CLOSE {}", files.join(" "))),
        Stmt::Read {
            file,
            next,
            previous,
            into,
            key,
            handlers: hs,
        } => {
            let mut s = format!("READ {}", file);
            if *next {
                s.push_str(" NEXT");
            }
            if *previous {
                s.push_str(" PREVIOUS");
            }
            if let Some(i) = into {
                s.push_str(&format!(" INTO {}", ident(i)));
            }
            if let Some(k) = key {
                s.push_str(&format!(" KEY IS {}", ident(k)));
            }
            with_handlers(o, ind, s, hs, "END-READ");
        }
        Stmt::Write {
            record,
            from,
            advancing,
            handlers: hs,
        } => {
            let mut s = format!("WRITE {}", ident(record));
            if let Some(f) = from {
                s.push_str(&format!(" FROM {}", operand(f)));
            }
            if let Some(a) = advancing {
                s.push_str(if a.before {
                    " BEFORE ADVANCING "
                } else {
                    " AFTER ADVANCING "
                });
                match &a.how {
                    AdvanceHow::Page => s.push_str("PAGE"),
                    AdvanceHow::Lines { count } => s.push_str(&format!("{} LINES", operand(count))),
                    AdvanceHow::Mnemonic { name } => s.push_str(name),
                }
            }
            with_handlers(o, ind, s, hs, "END-WRITE");
        }
        Stmt::Rewrite {
            record,
            from,
            handlers: hs,
        } => {
            let mut s = format!("REWRITE {}", ident(record));
            if let Some(f) = from {
                s.push_str(&format!(" FROM {}", operand(f)));
            }
            with_handlers(o, ind, s, hs, "END-REWRITE");
        }
        Stmt::Delete { file, handlers: hs } => {
            with_handlers(o, ind, format!("DELETE {} RECORD", file), hs, "END-DELETE")
        }
        Stmt::Start {
            file,
            key,
            handlers: hs,
        } => {
            let mut s = format!("START {}", file);
            if let Some((op, k)) = key {
                s.push_str(&format!(" KEY IS {} {}", op.symbol(), ident(k)));
            }
            with_handlers(o, ind, s, hs, "END-START");
        }
        Stmt::Sort {
            file,
            keys,
            duplicates,
            collating,
            input,
            output,
        } => {
            let mut s = format!("SORT {}", ident(file));
            sort_keys(&mut s, keys);
            if *duplicates {
                s.push_str(" WITH DUPLICATES IN ORDER");
            }
            if let Some(c) = collating {
                s.push_str(&format!(" COLLATING SEQUENCE IS {}", c));
            }
            match input {
                SortInput::Using { files } => s.push_str(&format!(" USING {}", files.join(" "))),
                SortInput::Procedure { target } => {
                    s.push_str(&format!(" INPUT PROCEDURE IS {}", perform_target(target)))
                }
                SortInput::None => {}
            }
            sort_output(&mut s, output);
            o.line(ind, &s);
        }
        Stmt::Merge {
            file,
            keys,
            collating,
            using,
            output,
        } => {
            let mut s = format!("MERGE {}", file);
            sort_keys(&mut s, keys);
            if let Some(c) = collating {
                s.push_str(&format!(" COLLATING SEQUENCE IS {}", c));
            }
            s.push_str(&format!(" USING {}", using.join(" ")));
            sort_output(&mut s, output);
            o.line(ind, &s);
        }
        Stmt::Release { record, from } => {
            let mut s = format!("RELEASE {}", ident(record));
            if let Some(f) = from {
                s.push_str(&format!(" FROM {}", operand(f)));
            }
            o.line(ind, &s);
        }
        Stmt::Return {
            file,
            into,
            handlers: hs,
        } => {
            let mut s = format!("RETURN {}", file);
            if let Some(i) = into {
                s.push_str(&format!(" INTO {}", ident(i)));
            }
            with_handlers(o, ind, s, hs, "END-RETURN");
        }
        Stmt::Allocate {
            target,
            initialized,
            returning,
        } => {
            let mut s = format!("ALLOCATE {}", ident(target));
            if *initialized {
                s.push_str(" INITIALIZED");
            }
            if let Some(r) = returning {
                s.push_str(&format!(" RETURNING {}", ident(r)));
            }
            o.line(ind, &s);
        }
        Stmt::Free { targets: t } => o.line(
            ind,
            &format!("FREE {}", t.iter().map(ident).collect::<Vec<_>>().join(" ")),
        ),
        Stmt::Entry { name, using } => {
            let mut s = format!("ENTRY {}", name.text);
            if !using.is_empty() {
                s.push_str(" USING");
                for u in using {
                    s.push_str(&format!(" BY {} {}", pass(u.mode), ident(&u.name)));
                }
            }
            o.line(ind, &s);
        }
        Stmt::Unlock { file } => o.line(ind, &format!("UNLOCK {}", file)),
        Stmt::Commit => o.line(ind, "COMMIT"),
        Stmt::Rollback => o.line(ind, "ROLLBACK"),
        Stmt::Exec { language, body: b } => o.line(ind, &format!("EXEC {} {} END-EXEC", language, b)),
        Stmt::Unparsed { text, .. } => o.line(
            ind,
            &format!("*> cobfront could not parse: {}", text.replace('\n', " ")),
        ),
    }
}

fn sort_keys(s: &mut String, keys: &[SortKey]) {
    for k in keys {
        s.push_str(&format!(
            " ON {} KEY {}",
            if k.ascending { "ASCENDING" } else { "DESCENDING" },
            k.keys.iter().map(ident).collect::<Vec<_>>().join(" ")
        ));
    }
}

fn sort_output(s: &mut String, out: &SortOutput) {
    match out {
        SortOutput::Giving { files } => s.push_str(&format!(" GIVING {}", files.join(" "))),
        SortOutput::Procedure { target } => s.push_str(&format!(" OUTPUT PROCEDURE IS {}", perform_target(target))),
        SortOutput::None => {}
    }
}
