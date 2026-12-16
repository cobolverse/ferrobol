//! Name resolution: every data name, procedure name and file name a program
//! uses must be declared. cobc refuses a program that uses an undeclared name,
//! so this is part of reading COBOL the way cobc does; it runs unless
//! [`crate::Options::resolve_names`] is off.
//!
//! What counts as declared, in each program: its data items (all levels,
//! 66, 77, 78 and 88 included), FD/SD and SELECT names, INDEXED BY names,
//! SPECIAL-NAMES (mnemonics, switch conditions, classes, alphabets and symbolic
//! characters), the special registers, and everything declared in the
//! programs that contain it (GLOBAL is not checked). Procedure names are the
//! program's own paragraphs and sections.
//!
//! Resolution is about existence, not about uniqueness or the right kind of
//! name: `MOVE A TO B` where B is a paragraph name passes here.

use std::collections::HashSet;

use crate::ast::*;
use crate::diag::{Diagnostic, Pos};
use crate::visit::{self, Visitor};

/// Special registers and other names a program can use without declaring them.
const SPECIAL_REGISTERS: &[&str] = &[
    "RETURN-CODE",
    "SORT-RETURN",
    "TALLY",
    "WHEN-COMPILED",
    "NUMBER-OF-CALL-PARAMETERS",
    "LINAGE-COUNTER",
    "LINE-COUNTER",
    "PAGE-COUNTER",
    "DEBUG-ITEM",
    "DEBUG-LINE",
    "DEBUG-NAME",
    "DEBUG-CONTENTS",
    "DEBUG-SUB-1",
    "DEBUG-SUB-2",
    "DEBUG-SUB-3",
    "SORT-CORE-SIZE",
    "SORT-FILE-SIZE",
    "SORT-MESSAGE",
    "SORT-MODE-SIZE",
    "COB-CRT-STATUS",
    "XML-CODE",
    "XML-EVENT",
    "XML-TEXT",
    "XML-NTEXT",
    "JSON-CODE",
    "JSON-STATUS",
    "SHIFT-OUT",
    "SHIFT-IN",
    "COB-CALL-PARAMS",
    "EXCEPTION-OBJECT",
    "SELF",
    "SUPER",
];

/// Check every program in the unit; one error per undeclared use.
pub fn check_names(unit: &SourceUnit) -> Vec<Diagnostic> {
    check_names_with(unit, true)
}

/// `data: false` checks only procedure and file names (when a copybook is
/// missing, its data names are unknown).
pub fn check_names_with(unit: &SourceUnit, data: bool) -> Vec<Diagnostic> {
    let mut out = vec![];
    for p in &unit.programs {
        check_program(p, &HashSet::new(), &HashSet::new(), data, &mut out);
    }
    out
}

fn check_program(
    p: &Program,
    outer_data: &HashSet<String>,
    outer_files: &HashSet<String>,
    check_data: bool,
    out: &mut Vec<Diagnostic>,
) {
    let mut data = outer_data.clone();
    let mut files = outer_files.clone();
    declare_program(p, &mut data, &mut files);
    let mut procs = HashSet::new();
    let mut has_unparsed_sections = !p.data.other_sections.is_empty();
    if let Some(pd) = &p.procedure {
        for s in pd.declaratives.iter().chain(&pd.sections) {
            if !s.name.is_empty() {
                procs.insert(s.name.clone());
            }
            for para in &s.paragraphs {
                if !para.name.is_empty() {
                    procs.insert(para.name.clone());
                }
            }
        }
    }
    // a REPORT SECTION is kept as text, so its names are unknown here
    if p.data.other_sections.iter().any(|(s, _)| s == "REPORT") {
        has_unparsed_sections = true;
    }
    let mut c = Checker {
        data: &data,
        files: &files,
        procs: &procs,
        check_data: check_data && !has_unparsed_sections,
        seen: HashSet::new(),
        out,
    };
    visit::walk_program(p, &mut c);
    for n in &p.nested {
        check_program(n, &data, &files, check_data, out);
    }
}

fn declare_item(it: &DataItem, data: &mut HashSet<String>) {
    it.walk(&mut |d: &DataItem| {
        if let Some(n) = &d.name {
            data.insert(n.clone());
        }
        for o in d.occurs.iter().chain(&d.inner_occurs) {
            for i in &o.indexed_by {
                data.insert(i.clone());
            }
        }
    });
}

fn declare_program(p: &Program, data: &mut HashSet<String>, files: &mut HashSet<String>) {
    for s in SPECIAL_REGISTERS {
        data.insert(s.to_string());
    }
    let sn = &p.environment.special_names;
    for (a, b) in &sn.mnemonics {
        data.insert(a.clone());
        data.insert(b.clone());
    }
    for (_, n, _) in &sn.switch_conditions {
        data.insert(n.clone());
    }
    for c in &sn.classes {
        data.insert(c.name.clone());
    }
    // ALPHABET, SYMBOLIC CHARACTERS... are kept as text: every word they hold counts
    for o in &sn.other {
        for w in o.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
            if !w.is_empty() {
                data.insert(w.to_ascii_uppercase());
            }
        }
    }
    for x in sn.crt_status.iter().chain(sn.cursor.iter()) {
        data.insert(x.to_ascii_uppercase());
    }
    for f in &p.environment.files {
        files.insert(f.name.clone());
        data.insert(f.name.clone());
    }
    let dd = &p.data;
    for fd in &dd.files {
        files.insert(fd.name.clone());
        data.insert(fd.name.clone());
        for r in &fd.records {
            declare_item(r, data);
        }
    }
    for it in dd
        .working_storage
        .iter()
        .chain(&dd.local_storage)
        .chain(&dd.linkage)
        .chain(&dd.screen)
    {
        declare_item(it, data);
    }
}

struct Checker<'a> {
    data: &'a HashSet<String>,
    files: &'a HashSet<String>,
    procs: &'a HashSet<String>,
    check_data: bool,
    /// Report each undeclared name once per program.
    seen: HashSet<String>,
    out: &'a mut Vec<Diagnostic>,
}

impl Checker<'_> {
    fn report(&mut self, key: String, pos: Pos, msg: String) {
        if self.seen.insert(key) {
            self.out.push(Diagnostic::error(pos, msg));
        }
    }
}

impl Visitor for Checker<'_> {
    fn ident(&mut self, id: &Ident) {
        if !self.check_data {
            return;
        }
        for n in std::iter::once(&id.name).chain(id.qualifiers.iter()) {
            if !self.data.contains(n) {
                self.report(
                    format!("d:{}", n),
                    id.pos,
                    format!("cobfront: {} is not declared; add it to the DATA DIVISION", n),
                );
            }
        }
    }
    fn procedure(&mut self, name: &str, pos: Pos) {
        for part in name.split(" OF ") {
            if !self.procs.contains(part) {
                self.report(
                    format!("p:{}", part),
                    pos,
                    format!("cobfront: there is no paragraph or section named {}", part),
                );
            }
        }
    }
    fn file(&mut self, name: &str, pos: Pos) {
        if !self.files.contains(name) {
            self.report(
                format!("f:{}", name),
                pos,
                format!("cobfront: {} is not a file; declare it with SELECT and FD", name),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    fn errors(src: &str) -> Vec<String> {
        let mut l = crate::MemLoader::default();
        let p = crate::parse_source(src, "t.cbl", &mut l, &Default::default());
        p.diagnostics.iter().map(|d| d.message.clone()).collect()
    }

    const HEAD: &str = "IDENTIFICATION DIVISION.\nPROGRAM-ID. T.\nDATA DIVISION.\nWORKING-STORAGE SECTION.\n01 A PIC 99.\n01 T PIC 9 OCCURS 3 INDEXED BY IX.\n";

    #[test]
    fn undeclared_names_are_errors() {
        let e = errors(&format!(
            "{HEAD}PROCEDURE DIVISION.\nP1.\n MOVE ZZ TO A\n PERFORM NOPARA\n OPEN INPUT NOFILE\n MOVE ZZ TO A.\n"
        ));
        assert_eq!(e.len(), 3, "{:?}", e);
        assert!(e[0].contains("ZZ is not declared"));
        assert!(e[1].contains("NOPARA"));
        assert!(e[2].contains("NOFILE"));
    }

    #[test]
    fn declared_names_pass() {
        let e = errors(&format!(
            "{HEAD}PROCEDURE DIVISION.\nP1.\n SET IX TO 1\n MOVE T(IX) TO A\n PERFORM P2 THRU P2\n MOVE RETURN-CODE TO A.\nP2.\n DISPLAY A.\n"
        ));
        assert!(e.is_empty(), "{:?}", e);
    }
}
