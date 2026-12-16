//! Recursive descent over preprocessed tokens.
//!
//! Errors don't stop the parse: a statement that can't be read becomes
//! [`Stmt::Unparsed`] with an error diagnostic, and the parser resumes at the
//! next verb or period. A compiler should refuse to go on when
//! [`crate::diag::has_errors`] says so; a linter or language server can use
//! the rest of the tree.

use std::collections::HashSet;

use crate::ast::*;
use crate::diag::{Diagnostic, Pos};
use crate::ext::Extensions;
use crate::lexer::{TokKind, Token};
use crate::picture;

type PResult<T> = Result<T, Diagnostic>;

/// Words that end an operand list. A data name can't be one of these.
const RESERVED: &[&str] = &[
    "ACCEPT",
    "ACCESS",
    "ADD",
    "ADDRESS",
    "ADVANCING",
    "AFTER",
    "ALL",
    "ALLOCATE",
    "ALPHABET",
    "ALPHABETIC",
    "ALPHABETIC-LOWER",
    "ALPHABETIC-UPPER",
    "ALPHANUMERIC",
    "ALPHANUMERIC-EDITED",
    "ALSO",
    "ALTER",
    "ALTERNATE",
    "AND",
    "ANY",
    "ARE",
    "AREA",
    "AREAS",
    "AS",
    "ASCENDING",
    "ASSIGN",
    "AT",
    "BASED",
    "BEFORE",
    "BINARY",
    "BLANK",
    "BLOCK",
    "BY",
    "CALL",
    "CANCEL",
    "CHARACTER",
    "CHARACTERS",
    "CLASS",
    "CLOSE",
    "CODE-SET",
    "COLLATING",
    "COMMIT",
    "COMMON",
    "COMP",
    "COMP-1",
    "COMP-2",
    "COMP-3",
    "COMP-4",
    "COMP-5",
    "COMP-6",
    "COMP-X",
    "COMP-N",
    "COMPUTATIONAL",
    "COMPUTATIONAL-1",
    "COMPUTATIONAL-2",
    "COMPUTATIONAL-3",
    "COMPUTATIONAL-4",
    "COMPUTATIONAL-5",
    "COMPUTATIONAL-X",
    "COMPUTE",
    "CONFIGURATION",
    "CONSTANT",
    "CONTAINS",
    "CONTENT",
    "CONTINUE",
    "CONVERTING",
    "COPY",
    "CORR",
    "CORRESPONDING",
    "COUNT",
    "CURRENCY",
    "DATA",
    "DECIMAL-POINT",
    "DECLARATIVES",
    "DEFAULT",
    "DELETE",
    "DELIMITED",
    "DELIMITER",
    "DEPENDING",
    "DESCENDING",
    "DISPLAY",
    "DIVIDE",
    "DIVISION",
    "DOWN",
    "DUPLICATES",
    "DYNAMIC",
    "ELSE",
    "END",
    "END-ACCEPT",
    "END-ADD",
    "END-CALL",
    "END-COMPUTE",
    "END-DELETE",
    "END-DISPLAY",
    "END-DIVIDE",
    "END-EVALUATE",
    "END-IF",
    "END-MULTIPLY",
    "END-OF-PAGE",
    "END-PERFORM",
    "END-READ",
    "END-RETURN",
    "END-REWRITE",
    "END-SEARCH",
    "END-START",
    "END-STRING",
    "END-SUBTRACT",
    "END-UNSTRING",
    "END-WRITE",
    "ENTRY",
    "ENVIRONMENT",
    "EOP",
    "EQUAL",
    "EQUALS",
    "ERROR",
    "EVALUATE",
    "EXCEPTION",
    "EXIT",
    "EXTEND",
    "EXTERNAL",
    "FALSE",
    "FD",
    "FILE",
    "FILE-CONTROL",
    "FILLER",
    "FIRST",
    "FOR",
    "FREE",
    "FROM",
    "FUNCTION",
    "GIVING",
    "GLOBAL",
    "GO",
    "GOBACK",
    "GREATER",
    "HIGH-VALUE",
    "HIGH-VALUES",
    "I-O",
    "I-O-CONTROL",
    "IF",
    "IN",
    "INDEX",
    "INDEXED",
    "INITIAL",
    "INITIALIZE",
    "INITIALIZED",
    "INPUT",
    "INPUT-OUTPUT",
    "INSPECT",
    "INTO",
    "INVALID",
    "IS",
    "JUST",
    "JUSTIFIED",
    "KEY",
    "LABEL",
    "LEADING",
    "LENGTH",
    "LESS",
    "LINKAGE",
    "LOCAL-STORAGE",
    "LOW-VALUE",
    "LOW-VALUES",
    "MERGE",
    "MODE",
    "MOVE",
    "MULTIPLY",
    "NATIONAL",
    "NEGATIVE",
    "NEXT",
    "NO",
    "NOT",
    "NULL",
    "NULLS",
    "NUMERIC",
    "NUMERIC-EDITED",
    "OCCURS",
    "OF",
    "OFF",
    "OMITTED",
    "ON",
    "OPEN",
    "OPTIONAL",
    "OR",
    "ORGANIZATION",
    "OTHER",
    "OUTPUT",
    "OVERFLOW",
    "PACKED-DECIMAL",
    "PERFORM",
    "PIC",
    "PICTURE",
    "POINTER",
    "POSITIVE",
    "PROCEDURE",
    "PROCEED",
    "PROGRAM",
    "PROGRAM-ID",
    "QUOTE",
    "QUOTES",
    "RANDOM",
    "READ",
    "RECORD",
    "RECORDS",
    "REDEFINES",
    "REEL",
    "REFERENCE",
    "RELATIVE",
    "RELEASE",
    "REMAINDER",
    "RENAMES",
    "REPLACING",
    "RETURN",
    "RETURNING",
    "REWIND",
    "REWRITE",
    "ROLLBACK",
    "ROUNDED",
    "RUN",
    "SD",
    "SEARCH",
    "SECTION",
    "SELECT",
    "SENTENCE",
    "SEPARATE",
    "SEQUENCE",
    "SEQUENTIAL",
    "SET",
    "SIGN",
    "SIZE",
    "SORT",
    "SPACE",
    "SPACES",
    "SPECIAL-NAMES",
    "STANDARD",
    "START",
    "STATUS",
    "STOP",
    "STRING",
    "SUBTRACT",
    "SYNC",
    "SYNCHRONIZED",
    "TALLYING",
    "TEST",
    "THAN",
    "THEN",
    "THROUGH",
    "THRU",
    "TIMES",
    "TO",
    "TRAILING",
    "TRUE",
    "UNIT",
    "UNLOCK",
    "UNSTRING",
    "UNTIL",
    "UP",
    "UPON",
    "USAGE",
    "USE",
    "USING",
    "VALUE",
    "VALUES",
    "VARYING",
    "WHEN",
    "WITH",
    "WORKING-STORAGE",
    "WRITE",
    "ZERO",
    "ZEROES",
    "ZEROS",
];

const VERBS: &[&str] = &[
    "ACCEPT",
    "ADD",
    "ALLOCATE",
    "ALTER",
    "CALL",
    "CANCEL",
    "CLOSE",
    "COMMIT",
    "COMPUTE",
    "CONTINUE",
    "DELETE",
    "DISPLAY",
    "DIVIDE",
    "ENTRY",
    "EVALUATE",
    "EXIT",
    "FREE",
    "GO",
    "GOBACK",
    "IF",
    "INITIALIZE",
    "INSPECT",
    "MERGE",
    "MOVE",
    "MULTIPLY",
    "OPEN",
    "PERFORM",
    "READ",
    "RELEASE",
    "RETURN",
    "REWRITE",
    "ROLLBACK",
    "SEARCH",
    "SET",
    "SORT",
    "START",
    "STOP",
    "STRING",
    "SUBTRACT",
    "UNLOCK",
    "UNSTRING",
    "WRITE",
    // recognised so they fail loudly instead of being read as operands
    "GENERATE",
    "INITIATE",
    "TERMINATE",
    "SUPPRESS",
    "INVOKE",
    "RAISE",
    "RESUME",
    "JSON",
    "XML",
    "VALIDATE",
    "TRANSFORM",
    "SEND",
    "RECEIVE",
    "ENABLE",
    "DISABLE",
    "PURGE",
    "EXAMINE",
    "USE",
    "READY",
    "RESET",
];

const FIGURATIVES: &[&str] = &[
    "ZERO",
    "ZEROS",
    "ZEROES",
    "SPACE",
    "SPACES",
    "HIGH-VALUE",
    "HIGH-VALUES",
    "LOW-VALUE",
    "LOW-VALUES",
    "QUOTE",
    "QUOTES",
    "NULL",
    "NULLS",
];

const USAGE_WORDS: &[&str] = &[
    "DISPLAY",
    "BINARY",
    "COMP",
    "COMPUTATIONAL",
    "COMP-1",
    "COMP-2",
    "COMP-3",
    "COMP-4",
    "COMP-5",
    "COMP-6",
    "COMP-X",
    "COMP-N",
    "COMPUTATIONAL-1",
    "COMPUTATIONAL-2",
    "COMPUTATIONAL-3",
    "COMPUTATIONAL-4",
    "COMPUTATIONAL-5",
    "COMPUTATIONAL-6",
    "COMPUTATIONAL-X",
    "COMPUTATIONAL-N",
    "PACKED-DECIMAL",
    "INDEX",
    "POINTER",
    "PROGRAM-POINTER",
    "PROCEDURE-POINTER",
    "FUNCTION-POINTER",
    "NATIONAL",
    "BINARY-CHAR",
    "BINARY-SHORT",
    "BINARY-LONG",
    "BINARY-DOUBLE",
    "BINARY-C-LONG",
    "FLOAT-SHORT",
    "FLOAT-LONG",
    "FLOAT-EXTENDED",
    "FLOAT-DECIMAL-16",
    "FLOAT-DECIMAL-34",
    "FLOAT-BINARY-32",
    "FLOAT-BINARY-64",
    "FLOAT-BINARY-128",
    "SIGNED-SHORT",
    "SIGNED-INT",
    "SIGNED-LONG",
    "UNSIGNED-SHORT",
    "UNSIGNED-INT",
    "UNSIGNED-LONG",
    "COMP-0",
    "COMPUTATIONAL-0",
    "BIT",
];

const ID_PARAS: &[&str] = &[
    "AUTHOR",
    "INSTALLATION",
    "DATE-WRITTEN",
    "DATE-COMPILED",
    "SECURITY",
    "REMARKS",
];

pub struct Parser<'a> {
    t: &'a [Token],
    i: usize,
    pub diags: Vec<Diagnostic>,
    eof: Token,
    cond_names: HashSet<String>,
    class_names: HashSet<String>,
    mnemonics: HashSet<String>,
    currency: char,
    ext: Extensions,
    /// Every data name declared so far (for `implicit_functions` and `at_end_paragraph`).
    data_names: HashSet<String>,
    /// SELECT and FD/SD names seen so far.
    file_names_declared: HashSet<String>,
    in_procedure: bool,
}

/// Parse preprocessed tokens into a [`SourceUnit`].
pub fn parse(tokens: &[Token]) -> (SourceUnit, Vec<Diagnostic>) {
    parse_with(tokens, &Extensions::default())
}

/// Parse with extensions (see [`Extensions`]).
pub fn parse_with(tokens: &[Token], ext: &Extensions) -> (SourceUnit, Vec<Diagnostic>) {
    let mut p = Parser::new(tokens);
    p.ext = ext.clone();
    let u = p.source_unit();
    (u, p.diags)
}

fn rel_from_op(s: &str) -> Option<RelOp> {
    Some(match s {
        "=" => RelOp::Eq,
        "<>" | "!=" => RelOp::Ne,
        "<" => RelOp::Lt,
        "<=" => RelOp::Le,
        ">" => RelOp::Gt,
        ">=" => RelOp::Ge,
        _ => return None,
    })
}

impl<'a> Parser<'a> {
    pub fn new(t: &'a [Token]) -> Self {
        let last = t.last().map(|t| t.pos).unwrap_or_default();
        Parser {
            t,
            i: 0,
            diags: vec![],
            eof: Token {
                kind: TokKind::CommentEntry,
                text: "end of file".into(),
                up: "\u{0}EOF".into(),
                value: String::new(),
                pos: last,
                ws: true,
            },
            cond_names: HashSet::new(),
            class_names: HashSet::new(),
            mnemonics: HashSet::new(),
            currency: '$',
            ext: Extensions::default(),
            data_names: HashSet::new(),
            file_names_declared: HashSet::new(),
            in_procedure: false,
        }
    }

    // ------------------------------------------------------------ cursor

    fn peek(&self) -> &Token {
        self.t.get(self.i).unwrap_or(&self.eof)
    }
    fn peek_at(&self, k: usize) -> &Token {
        self.t.get(self.i + k).unwrap_or(&self.eof)
    }
    fn eof(&self) -> bool {
        self.i >= self.t.len()
    }
    fn pos(&self) -> Pos {
        self.peek().pos
    }
    fn at(&self, w: &str) -> bool {
        self.peek().is_word(w)
    }
    fn at_k(&self, k: usize, w: &str) -> bool {
        self.peek_at(k).is_word(w)
    }
    fn at_any(&self, ws: &[&str]) -> bool {
        let t = self.peek();
        t.kind == TokKind::Word && ws.contains(&t.up.as_str())
    }
    fn eat(&mut self, w: &str) -> bool {
        if self.at(w) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn eat_any(&mut self, ws: &[&str]) -> Option<String> {
        if self.at_any(ws) {
            let u = self.peek().up.clone();
            self.i += 1;
            Some(u)
        } else {
            None
        }
    }
    fn at_period(&self) -> bool {
        self.peek().kind == TokKind::Period
    }
    fn at_kind(&self, k: TokKind) -> bool {
        self.peek().kind == k
    }
    fn err<T>(&self, msg: impl Into<String>) -> PResult<T> {
        Err(Diagnostic::error(self.pos(), msg))
    }
    fn found(&self) -> String {
        let t = self.peek();
        if self.eof() {
            "the end of the file".into()
        } else {
            format!("'{}'", t.text)
        }
    }
    fn expect(&mut self, w: &str) -> PResult<()> {
        if self.eat(w) {
            Ok(())
        } else {
            self.err(format!("cobfront: expected {}, found {}", w, self.found()))
        }
    }
    fn expect_period(&mut self) -> PResult<()> {
        if self.at_period() {
            self.i += 1;
            Ok(())
        } else {
            self.err(format!("cobfront: expected a period, found {}", self.found()))
        }
    }
    /// Report and skip to just past the next period.
    fn recover_to_period(&mut self, d: Diagnostic) {
        self.diags.push(d);
        while !self.eof() && !self.at_period() {
            self.i += 1;
        }
        if self.at_period() {
            self.i += 1;
        }
    }
    fn raw_until(&mut self, stop: &dyn Fn(&Parser) -> bool) -> String {
        let mut parts = vec![];
        while !self.eof() && !stop(self) {
            parts.push(self.peek().text.clone());
            self.i += 1;
        }
        parts.join(" ")
    }
    fn raw_until_period(&mut self) -> String {
        let s = self.raw_until(&|p: &Parser| p.at_period());
        if self.at_period() {
            self.i += 1;
        }
        s
    }

    fn is_reserved(&self, w: &str) -> bool {
        RESERVED.contains(&w) && !self.ext.nonreserved.iter().any(|n| n == w)
    }
    fn at_verb(&self) -> bool {
        let t = self.peek();
        if t.kind == TokKind::Exec {
            return true;
        }
        t.kind == TokKind::Word
            && (VERBS.contains(&t.up.as_str()) && !(t.up == "NEXT" && !self.at_k(1, "SENTENCE"))
                || (t.up == "NEXT" && self.at_k(1, "SENTENCE")))
    }
    /// A place where a statement may end.
    fn at_boundary(&self) -> bool {
        if self.eof() || self.at_period() || self.at_verb() {
            return true;
        }
        let t = self.peek();
        t.kind == TokKind::Word
            && (t.up.starts_with("END-")
                || matches!(
                    t.up.as_str(),
                    "ELSE"
                        | "WHEN"
                        | "AT"
                        | "NOT"
                        | "ON"
                        | "INVALID"
                        | "EOP"
                        | "OVERFLOW"
                        | "EXCEPTION"
                        | "SIZE"
                        | "END"
                ))
    }

    // ------------------------------------------------------------ program structure

    fn at_program_start(&self) -> bool {
        (self.at("IDENTIFICATION") || self.at("ID")) && self.at_k(1, "DIVISION")
            || self.at("PROGRAM-ID")
            || self.at("FUNCTION-ID")
    }

    pub fn source_unit(&mut self) -> SourceUnit {
        let mut u = SourceUnit::default();
        while !self.eof() {
            if self.at_program_start() {
                let p = self.program();
                u.programs.push(p);
            } else {
                let d = Diagnostic::error(
                    self.pos(),
                    format!("cobfront: expected IDENTIFICATION DIVISION, found {}", self.found()),
                );
                self.recover_to_period(d);
            }
        }
        u
    }

    fn program(&mut self) -> Program {
        let pos = self.pos();
        let saved = (
            self.cond_names.clone(),
            self.class_names.clone(),
            self.mnemonics.clone(),
        );
        if self.eat("IDENTIFICATION") || self.eat("ID") {
            let _ = self.expect("DIVISION");
            if let Err(d) = self.expect_period() {
                self.diags.push(d);
            }
        }
        let mut prog = Program {
            name: String::new(),
            external_name: None,
            is_function: false,
            attributes: vec![],
            pos,
            id_paragraphs: vec![],
            environment: Environment::default(),
            data: DataDivision::default(),
            procedure: None,
            nested: vec![],
        };
        if let Some(w) = self.eat_any(&["PROGRAM-ID", "FUNCTION-ID"]) {
            prog.is_function = w == "FUNCTION-ID";
            if self.at_period() {
                self.i += 1;
            }
            let t = self.peek().clone();
            match t.kind {
                TokKind::Word | TokKind::Number => prog.name = t.up.clone(),
                TokKind::Literal => prog.name = t.value.clone(),
                _ => self
                    .diags
                    .push(Diagnostic::error(t.pos, "cobfront: PROGRAM-ID needs a name")),
            }
            self.i += 1;
            if self.eat("AS") && self.at_kind(TokKind::Literal) {
                prog.external_name = Some(self.peek().value.clone());
                self.i += 1;
            }
            self.eat("IS");
            while let Some(a) = self.eat_any(&["COMMON", "INITIAL", "RECURSIVE"]) {
                prog.attributes.push(a);
            }
            self.eat("PROGRAM");
            if let Err(d) = self.expect_period() {
                self.recover_to_period(d);
            }
        } else {
            self.diags
                .push(Diagnostic::error(self.pos(), "cobfront: expected PROGRAM-ID"));
        }
        while let Some(w) = self.eat_any(ID_PARAS) {
            if self.at_period() {
                self.i += 1;
            }
            let text = if self.at_kind(TokKind::CommentEntry) {
                let v = self.peek().value.clone();
                self.i += 1;
                v
            } else {
                String::new()
            };
            prog.id_paragraphs.push((w, text));
        }
        if self.at("ENVIRONMENT") && self.at_k(1, "DIVISION") {
            self.i += 2;
            if let Err(d) = self.expect_period() {
                self.diags.push(d);
            }
            self.environment(&mut prog.environment);
        }
        if self.at("DATA") && self.at_k(1, "DIVISION") {
            self.i += 2;
            if let Err(d) = self.expect_period() {
                self.diags.push(d);
            }
            self.data_division(&mut prog.data);
        }
        // names the procedure division needs to tell conditions from values
        {
            let mut names = vec![];
            let dd = &prog.data;
            for it in dd
                .working_storage
                .iter()
                .chain(dd.local_storage.iter())
                .chain(dd.linkage.iter())
                .chain(dd.files.iter().flat_map(|f| f.records.iter()))
            {
                it.walk(&mut |d| {
                    if d.level == 88 {
                        if let Some(n) = &d.name {
                            names.push(n.clone());
                        }
                    }
                });
            }
            self.cond_names.extend(names);
            for (_, n, _) in &prog.environment.special_names.switch_conditions {
                self.cond_names.insert(n.clone());
            }
            for c in &prog.environment.special_names.classes {
                self.class_names.insert(c.name.clone());
            }
            for (_, m) in &prog.environment.special_names.mnemonics {
                self.mnemonics.insert(m.clone());
            }
            if let Some(c) = &prog.environment.special_names.currency_sign {
                if let Some(ch) = c.chars().next() {
                    self.currency = ch;
                }
            }
        }
        if self.at("PROCEDURE") && self.at_k(1, "DIVISION") {
            prog.procedure = Some(self.procedure_division());
            self.in_procedure = false;
        }
        while self.at_program_start() {
            let n = self.program();
            prog.nested.push(n);
        }
        if self.at("END") && (self.at_k(1, "PROGRAM") || self.at_k(1, "FUNCTION")) {
            self.i += 2;
            let t = self.peek().clone();
            let nm = if t.kind == TokKind::Literal {
                t.value.clone()
            } else {
                t.up.clone()
            };
            if nm != prog.name && !prog.name.is_empty() {
                self.diags.push(Diagnostic::error(
                    t.pos,
                    format!("cobfront: END PROGRAM {} closes program {}", nm, prog.name),
                ));
            }
            self.i += 1;
            if self.at_period() {
                self.i += 1;
            }
        } else if !self.eof() && !self.at_program_start() {
            let d = Diagnostic::error(
                self.pos(),
                format!("cobfront: unexpected {} after the program", self.found()),
            );
            self.recover_to_period(d);
        }
        self.cond_names = saved.0;
        self.class_names = saved.1;
        self.mnemonics = saved.2;
        prog
    }

    // ------------------------------------------------------------ environment division

    fn at_env_para(&self) -> bool {
        self.at_any(&[
            "CONFIGURATION",
            "INPUT-OUTPUT",
            "SOURCE-COMPUTER",
            "OBJECT-COMPUTER",
            "SPECIAL-NAMES",
            "REPOSITORY",
            "FILE-CONTROL",
            "I-O-CONTROL",
        ]) || (self.at_any(&["DATA", "PROCEDURE"]) && self.at_k(1, "DIVISION"))
            || self.at_program_start()
            || (self.at("END") && self.at_k(1, "PROGRAM"))
    }

    fn environment(&mut self, env: &mut Environment) {
        loop {
            if self.eof() {
                return;
            }
            if (self.at("CONFIGURATION") || self.at("INPUT-OUTPUT")) && self.at_k(1, "SECTION") {
                self.i += 2;
                if let Err(d) = self.expect_period() {
                    self.diags.push(d);
                }
                continue;
            }
            let Some(para) = self.eat_any(&[
                "SOURCE-COMPUTER",
                "OBJECT-COMPUTER",
                "SPECIAL-NAMES",
                "REPOSITORY",
                "FILE-CONTROL",
                "I-O-CONTROL",
            ]) else {
                if self.at_env_para() {
                    return;
                }
                let d = Diagnostic::error(
                    self.pos(),
                    format!("cobfront: unexpected {} in the ENVIRONMENT DIVISION", self.found()),
                );
                self.recover_to_period(d);
                continue;
            };
            if self.at_period() {
                self.i += 1;
            }
            if self.at_env_para() {
                continue; // empty paragraph
            }
            match para.as_str() {
                "SOURCE-COMPUTER" => {
                    let s = self.raw_until_period();
                    env.debugging_mode = s.to_uppercase().contains("DEBUGGING");
                    env.source_computer = Some(s);
                }
                "OBJECT-COMPUTER" => env.object_computer = Some(self.raw_until_period()),
                "REPOSITORY" => {
                    let s = self.raw_until_period();
                    let up = s.to_uppercase();
                    if up.contains("ALL") && up.contains("INTRINSIC") {
                        env.intrinsic_all = true;
                    }
                    env.repository = Some(s);
                }
                "I-O-CONTROL" => env.io_control = Some(self.raw_until_period()),
                "SPECIAL-NAMES" => self.special_names(&mut env.special_names),
                "FILE-CONTROL" => {
                    while self.at("SELECT") {
                        match self.select_entry() {
                            Ok(s) => env.files.push(s),
                            Err(d) => self.recover_to_period(d),
                        }
                    }
                }
                _ => unreachable!(),
            }
        }
    }

    fn special_names(&mut self, sn: &mut SpecialNames) {
        const STARTS: &[&str] = &[
            "DECIMAL-POINT",
            "CURRENCY",
            "CLASS",
            "CRT",
            "CURSOR",
            "ALPHABET",
            "SYMBOLIC",
            "LOCALE",
            "CALL-CONVENTION",
            "CONSOLE",
            "NUMERIC",
        ];
        while !self.eof() && !self.at_period() {
            let pos = self.pos();
            if self.eat("DECIMAL-POINT") {
                self.eat("IS");
                if !self.eat("COMMA") {
                    self.diags
                        .push(Diagnostic::error(pos, "cobfront: DECIMAL-POINT IS COMMA expected"));
                }
                sn.decimal_point_comma = true;
            } else if self.eat("CURRENCY") {
                self.eat("SIGN");
                self.eat("IS");
                if self.at_kind(TokKind::Literal) {
                    sn.currency_sign = Some(self.peek().value.clone());
                    self.i += 1;
                }
                if self.eat("WITH") || self.at("PICTURE") {
                    self.eat("PICTURE");
                    self.eat("SYMBOL");
                    if self.at_kind(TokKind::Literal) {
                        sn.currency_picture_symbol = Some(self.peek().value.clone());
                        self.i += 1;
                    }
                }
            } else if self.eat("CLASS") {
                let name = self.peek().up.clone();
                self.i += 1;
                self.eat("FOR");
                self.eat("ALPHANUMERIC");
                self.eat("NATIONAL");
                self.eat("IS");
                let mut ranges = vec![];
                while self.at_kind(TokKind::Literal) || self.at_kind(TokKind::Number) {
                    let a = self.literal_tok();
                    let b = if self.eat("THRU") || self.eat("THROUGH") {
                        Some(self.literal_tok())
                    } else {
                        None
                    };
                    ranges.push((a, b));
                }
                sn.classes.push(ClassDef { name, ranges });
            } else if self.at("CRT") && self.at_k(1, "STATUS") {
                self.i += 2;
                self.eat("IS");
                sn.crt_status = Some(self.peek().up.clone());
                self.i += 1;
            } else if self.eat("CURSOR") {
                self.eat("IS");
                sn.cursor = Some(self.peek().up.clone());
                self.i += 1;
            } else if self.at("ALPHABET") || self.at("SYMBOLIC") || self.at("LOCALE") || self.at("CALL-CONVENTION") {
                let mut parts = vec![self.peek().text.clone()];
                self.i += 1;
                while !self.eof() && !self.at_period() {
                    let t = self.peek();
                    if t.kind == TokKind::Word && STARTS.contains(&t.up.as_str()) {
                        break;
                    }
                    // a mnemonic entry starts with `word IS word`
                    if t.kind == TokKind::Word
                        && !self.is_reserved(&t.up)
                        && self.at_k(1, "IS")
                        && self.peek_at(2).kind == TokKind::Word
                        && parts.len() > 3
                    {
                        break;
                    }
                    parts.push(t.text.clone());
                    self.i += 1;
                }
                sn.other.push(parts.join(" "));
            } else if self.at_kind(TokKind::Word) {
                // device/switch IS mnemonic [ON STATUS IS c] [OFF STATUS IS c]
                let dev = self.peek().up.clone();
                self.i += 1;
                if self.eat("IS") {
                    let m = self.peek().up.clone();
                    self.i += 1;
                    sn.mnemonics.push((dev.clone(), m));
                }
                let mut any = false;
                loop {
                    if self.at("ON") || self.at("OFF") {
                        let on = self.at("ON");
                        self.i += 1;
                        self.eat("STATUS");
                        self.eat("IS");
                        let c = self.peek().up.clone();
                        self.i += 1;
                        sn.switch_conditions.push((dev.clone(), c, on));
                        any = true;
                    } else {
                        break;
                    }
                }
                if !any && sn.mnemonics.last().map(|(d, _)| d != &dev).unwrap_or(true) {
                    let d = Diagnostic::error(
                        pos,
                        format!("cobfront: unrecognised SPECIAL-NAMES entry starting at '{}'", dev),
                    );
                    self.recover_to_period(d);
                    return;
                }
            } else {
                let d = Diagnostic::error(pos, format!("cobfront: unexpected {} in SPECIAL-NAMES", self.found()));
                self.recover_to_period(d);
                return;
            }
        }
        if self.at_period() {
            self.i += 1;
        }
    }

    fn select_entry(&mut self) -> PResult<SelectEntry> {
        let pos = self.pos();
        self.expect("SELECT")?;
        let optional = self.eat("OPTIONAL");
        let name = self.peek().up.clone();
        self.file_names_declared.insert(name.clone());
        self.i += 1;
        let mut s = SelectEntry {
            name,
            optional,
            assign: vec![],
            organization: Organization::Unspecified,
            access: Access::Unspecified,
            record_key: None,
            alternate_keys: vec![],
            relative_key: None,
            file_status: None,
            other: vec![],
            pos,
        };
        const CLAUSES: &[&str] = &[
            "ORGANIZATION",
            "ACCESS",
            "RECORD",
            "RELATIVE",
            "FILE",
            "STATUS",
            "ALTERNATE",
            "LOCK",
            "RESERVE",
            "PADDING",
            "SHARING",
            "COLLATING",
            "LINE",
            "SEQUENTIAL",
            "INDEXED",
            "BINARY",
            "ASSIGN",
        ];
        while !self.eof() && !self.at_period() {
            if self.eat("ASSIGN") {
                self.eat("TO");
                self.eat("USING");
                while !self.eof() && !self.at_period() && !self.at_any(CLAUSES) {
                    let t = self.peek();
                    s.assign.push(t.text.clone());
                    self.i += 1;
                }
            } else if self.eat("ORGANIZATION")
                || self.at_any(&["LINE", "SEQUENTIAL", "INDEXED"])
                || (self.at("RELATIVE") && !self.at_k(1, "KEY"))
                || (self.at("RECORD") && self.at_k(1, "BINARY"))
            {
                self.eat("IS");
                if self.eat("LINE") {
                    self.expect("SEQUENTIAL")?;
                    s.organization = Organization::LineSequential;
                } else if self.eat("RECORD") {
                    self.expect("BINARY")?;
                    self.expect("SEQUENTIAL")?;
                    s.organization = Organization::Sequential;
                } else if self.eat("SEQUENTIAL") {
                    s.organization = Organization::Sequential;
                } else if self.eat("RELATIVE") {
                    s.organization = Organization::Relative;
                } else if self.eat("INDEXED") {
                    s.organization = Organization::Indexed;
                } else {
                    return self.err(format!("cobfront: unknown ORGANIZATION {}", self.found()));
                }
            } else if self.eat("ACCESS") {
                self.eat("MODE");
                self.eat("IS");
                s.access = match self.eat_any(&["SEQUENTIAL", "RANDOM", "DYNAMIC"]).as_deref() {
                    Some("SEQUENTIAL") => Access::Sequential,
                    Some("RANDOM") => Access::Random,
                    Some("DYNAMIC") => Access::Dynamic,
                    _ => return self.err(format!("cobfront: unknown ACCESS MODE {}", self.found())),
                };
            } else if self.at("RECORD") && !self.at_k(1, "DELIMITER") {
                self.i += 1;
                self.eat("KEY");
                self.eat("IS");
                s.record_key = Some(self.ident()?);
                if self.at("SOURCE") || self.at("=") {
                    // split keys: keep as written
                    let r = self.raw_until(&|p: &Parser| p.at_period() || p.at_any(CLAUSES));
                    s.other.push(format!("RECORD KEY {}", r));
                }
            } else if self.eat("ALTERNATE") {
                self.eat("RECORD");
                self.eat("KEY");
                self.eat("IS");
                let k = self.ident()?;
                let dup = if self.at("WITH") || self.at("DUPLICATES") {
                    self.eat("WITH");
                    self.expect("DUPLICATES")?;
                    true
                } else {
                    false
                };
                s.alternate_keys.push((k, dup));
            } else if self.at("RELATIVE") {
                self.i += 1;
                self.eat("KEY");
                self.eat("IS");
                s.relative_key = Some(self.ident()?);
            } else if self.at("FILE") || self.at("STATUS") {
                self.eat("FILE");
                self.expect("STATUS")?;
                self.eat("IS");
                s.file_status = Some(self.ident()?);
                if self.is_ident_start() {
                    // vendor extended status
                    let extra = self.ident()?;
                    s.other.push(format!("FILE STATUS second item {}", extra.name));
                }
            } else {
                // LOCK MODE, RESERVE, PADDING, SHARING, RECORD DELIMITER, COLLATING...
                let first = self.peek().text.clone();
                self.i += 1;
                let rest = self.raw_until(&|p: &Parser| p.at_period() || p.at_any(CLAUSES));
                s.other.push(if rest.is_empty() {
                    first
                } else {
                    format!("{} {}", first, rest)
                });
            }
        }
        self.expect_period()?;
        Ok(s)
    }

    // ------------------------------------------------------------ data division

    fn at_data_section(&self) -> bool {
        self.at_any(&[
            "FILE",
            "WORKING-STORAGE",
            "LOCAL-STORAGE",
            "LINKAGE",
            "SCREEN",
            "REPORT",
            "COMMUNICATION",
        ]) && self.at_k(1, "SECTION")
    }
    fn at_data_end(&self) -> bool {
        self.eof()
            || self.at_data_section()
            || (self.at("PROCEDURE") && self.at_k(1, "DIVISION"))
            || self.at_program_start()
            || (self.at("END") && self.at_k(1, "PROGRAM"))
    }
    fn at_level(&self) -> bool {
        let t = self.peek();
        t.kind == TokKind::Number && t.text.chars().all(|c| c.is_ascii_digit()) && {
            let n: u32 = t.text.parse().unwrap_or(0);
            (1..=49).contains(&n) || n == 66 || n == 77 || n == 78 || n == 88
        }
    }

    fn data_division(&mut self, dd: &mut DataDivision) {
        while !self.eof() {
            if !self.at_data_section() {
                if self.at_data_end() {
                    return;
                }
                if self.ext.fd_anywhere && (self.at("FD") || self.at("SD")) {
                    let f = self.file_description();
                    dd.files.push(f);
                    continue;
                }
                let d = Diagnostic::error(
                    self.pos(),
                    format!("cobfront: expected a DATA DIVISION section, found {}", self.found()),
                );
                self.recover_to_period(d);
                continue;
            }
            let sec = self.peek().up.clone();
            self.i += 2;
            if let Err(d) = self.expect_period() {
                self.diags.push(d);
            }
            match sec.as_str() {
                "FILE" => {
                    while self.at("FD") || self.at("SD") {
                        let f = self.file_description();
                        dd.files.push(f);
                    }
                    if !self.at_data_end() {
                        let d = Diagnostic::error(
                            self.pos(),
                            format!("cobfront: expected FD or SD, found {}", self.found()),
                        );
                        self.recover_to_period(d);
                    }
                }
                "WORKING-STORAGE" => dd.working_storage = self.data_items(false),
                "LOCAL-STORAGE" => dd.local_storage = self.data_items(false),
                "LINKAGE" => dd.linkage = self.data_items(false),
                "SCREEN" => dd.screen = self.data_items(true),
                _ => {
                    let raw = self.raw_until(&|p: &Parser| p.at_data_end());
                    self.diags.push(Diagnostic::warning(
                        self.pos(),
                        format!("cobfront: {} SECTION is kept as text, not parsed", sec),
                    ));
                    dd.other_sections.push((sec, raw));
                }
            }
        }
    }

    fn file_description(&mut self) -> FileDescription {
        let pos = self.pos();
        let sort = self.at("SD");
        self.i += 1;
        let name = self.peek().up.clone();
        self.file_names_declared.insert(name.clone());
        self.i += 1;
        let mut f = FileDescription {
            name,
            sort,
            record_min: None,
            record_max: None,
            record_depending: None,
            block_contains: None,
            recording_mode: None,
            label_records: None,
            linage: None,
            other: vec![],
            file_status: None,
            records: vec![],
            pos,
        };
        let num = |p: &mut Parser| -> Option<u32> {
            if p.at_kind(TokKind::Number) {
                let v = p.peek().text.parse().ok();
                p.i += 1;
                v
            } else {
                None
            }
        };
        while !self.eof() && !self.at_period() && !self.at_level() {
            if self.eat("BLOCK") {
                let r = self.raw_until(&|p: &Parser| {
                    p.at_period() || p.at_any(&["RECORD", "LABEL", "VALUE", "DATA", "RECORDING", "CODE-SET", "LINAGE"])
                });
                f.block_contains = Some(r);
            } else if self.eat("RECORD") {
                self.eat("CONTAINS");
                self.eat("IS");
                if self.eat("VARYING") {
                    self.eat("IN");
                    self.eat("SIZE");
                    if self.eat("FROM") {
                        f.record_min = num(self);
                    }
                    if self.eat("TO") {
                        f.record_max = num(self);
                    }
                    self.eat("CHARACTERS");
                    if self.eat("DEPENDING") {
                        self.eat("ON");
                        match self.ident() {
                            Ok(id) => f.record_depending = Some(id),
                            Err(d) => self.diags.push(d),
                        }
                    }
                } else {
                    let a = num(self);
                    if self.eat("TO") {
                        f.record_min = a;
                        f.record_max = num(self);
                    } else {
                        f.record_max = a;
                    }
                    self.eat("CHARACTERS");
                }
            } else if self.eat("LABEL") {
                self.eat_any(&["RECORD", "RECORDS"]);
                self.eat_any(&["IS", "ARE"]);
                f.label_records = self.eat_any(&["STANDARD", "OMITTED"]);
            } else if self.eat("RECORDING") {
                self.eat("MODE");
                self.eat("IS");
                f.recording_mode = Some(self.peek().up.clone());
                self.i += 1;
            } else if self.eat("LINAGE") {
                f.linage = Some(self.raw_until(&|p: &Parser| p.at_period()));
            } else if self.ext.fd_status && (self.at("STATUS") || self.at("FILE") && self.at_k(1, "STATUS")) {
                self.eat("FILE");
                self.i += 1;
                self.eat("IS");
                match self.ident() {
                    Ok(id) => f.file_status = Some(id),
                    Err(d) => self.diags.push(d),
                }
            } else if self.at("IS") || self.at("EXTERNAL") || self.at("GLOBAL") {
                self.eat("IS");
                let w = self.peek().up.clone();
                self.i += 1;
                f.other.push(w);
            } else {
                let first = self.peek().text.clone();
                self.i += 1;
                let rest = self.raw_until(&|p: &Parser| {
                    p.at_period()
                        || p.at_any(&[
                            "BLOCK",
                            "RECORD",
                            "LABEL",
                            "VALUE",
                            "DATA",
                            "RECORDING",
                            "CODE-SET",
                            "LINAGE",
                        ])
                });
                f.other.push(if rest.is_empty() {
                    first
                } else {
                    format!("{} {}", first, rest)
                });
            }
        }
        if let Err(d) = self.expect_period() {
            self.diags.push(d);
        }
        f.records = self.data_items(false);
        f
    }

    /// Data description entries up to the next section, FD, or division,
    /// assembled into a tree by level number.
    fn data_items(&mut self, screen: bool) -> Vec<DataItem> {
        let mut flat = vec![];
        while !self.at_data_end() && !self.at("FD") && !self.at("SD") {
            if !self.at_level() {
                let d = Diagnostic::error(
                    self.pos(),
                    format!("cobfront: expected a level number, found {}", self.found()),
                );
                self.recover_to_period(d);
                continue;
            }
            match self.data_entry(screen) {
                Ok(it) => flat.push(it),
                Err(d) => self.recover_to_period(d),
            }
        }
        self.build_tree(flat)
    }

    fn build_tree(&mut self, flat: Vec<DataItem>) -> Vec<DataItem> {
        let mut roots: Vec<DataItem> = vec![];
        let mut stack: Vec<DataItem> = vec![];
        fn fold(stack: &mut Vec<DataItem>, roots: &mut Vec<DataItem>) {
            let top = stack.pop().unwrap();
            match stack.last_mut() {
                Some(parent) => parent.children.push(top),
                None => roots.push(top),
            }
        }
        for it in flat {
            match it.level {
                88 => match stack.last_mut() {
                    Some(p) => p.children.push(it),
                    None => self.diags.push(Diagnostic::error(
                        it.pos,
                        "cobfront: level 88 with no item to belong to",
                    )),
                },
                66 => {
                    while stack.len() > 1 {
                        fold(&mut stack, &mut roots);
                    }
                    match stack.last_mut() {
                        Some(p) => p.children.push(it),
                        None => self.diags.push(Diagnostic::error(
                            it.pos,
                            "cobfront: level 66 with no record to rename in",
                        )),
                    }
                }
                lvl => {
                    let lv = if lvl == 77 || lvl == 78 { 1 } else { lvl };
                    while let Some(top) = stack.last() {
                        let tl = if top.level == 77 || top.level == 78 {
                            1
                        } else {
                            top.level
                        };
                        if tl >= lv {
                            fold(&mut stack, &mut roots);
                        } else {
                            break;
                        }
                    }
                    if lv != 1 && stack.is_empty() && !self.ext.top_level_any_level {
                        self.diags.push(Diagnostic::error(
                            it.pos,
                            format!("cobfront: level {:02} item is not under an 01 or 77", lvl),
                        ));
                    }
                    stack.push(it);
                }
            }
        }
        while !stack.is_empty() {
            fold(&mut stack, &mut roots);
        }
        roots
    }

    fn value(&mut self) -> PResult<Value> {
        let t = self.peek().clone();
        match t.kind {
            TokKind::Literal | TokKind::Number => Ok(Value::Literal {
                lit: self.literal_tok(),
            }),
            TokKind::Word => {
                if self.eat("ALL") {
                    if self.at_kind(TokKind::Literal) {
                        return Ok(Value::AllLiteral {
                            lit: self.literal_tok(),
                        });
                    }
                    if let Some(f) = self.figurative() {
                        return Ok(Value::Figurative { fig: f, all: true });
                    }
                    return self.err("cobfront: ALL needs a literal or figurative constant");
                }
                if let Some(f) = self.figurative() {
                    return Ok(Value::Figurative { fig: f, all: false });
                }
                self.err(format!("cobfront: expected a literal in VALUE, found {}", self.found()))
            }
            _ => self.err(format!("cobfront: expected a literal in VALUE, found {}", self.found())),
        }
    }

    fn figurative(&mut self) -> Option<Figurative> {
        let f = match self.peek().up.as_str() {
            "ZERO" | "ZEROS" | "ZEROES" => Figurative::Zero,
            "SPACE" | "SPACES" => Figurative::Space,
            "HIGH-VALUE" | "HIGH-VALUES" => Figurative::HighValue,
            "LOW-VALUE" | "LOW-VALUES" => Figurative::LowValue,
            "QUOTE" | "QUOTES" => Figurative::Quote,
            "NULL" | "NULLS" => Figurative::Null,
            _ => return None,
        };
        if self.peek().kind != TokKind::Word {
            return None;
        }
        self.i += 1;
        Some(f)
    }

    fn usage_from(&mut self, w: &str) -> Usage {
        match w {
            "DISPLAY" => Usage::Display,
            "BINARY" | "COMP" | "COMPUTATIONAL" | "COMP-4" | "COMPUTATIONAL-4" => Usage::Binary,
            "COMP-5" | "COMPUTATIONAL-5" | "COMP-X" | "COMPUTATIONAL-X" | "COMP-N" | "COMPUTATIONAL-N" => {
                Usage::NativeBinary { word: w.to_string() }
            }
            "COMP-3" | "COMPUTATIONAL-3" | "PACKED-DECIMAL" => Usage::Packed,
            "COMP-6" | "COMPUTATIONAL-6" => Usage::PackedUnsigned,
            "COMP-1" | "COMPUTATIONAL-1" | "COMP-2" | "COMPUTATIONAL-2" | "FLOAT-SHORT" | "FLOAT-LONG"
            | "FLOAT-EXTENDED" | "FLOAT-DECIMAL-16" | "FLOAT-DECIMAL-34" | "FLOAT-BINARY-32" | "FLOAT-BINARY-64"
            | "FLOAT-BINARY-128" => Usage::Float { word: w.to_string() },
            "BINARY-CHAR" | "BINARY-SHORT" | "BINARY-LONG" | "BINARY-DOUBLE" | "BINARY-C-LONG" => {
                let signed = if self.eat("UNSIGNED") {
                    false
                } else {
                    self.eat("SIGNED");
                    true
                };
                Usage::FixedBinary {
                    word: w.to_string(),
                    signed,
                }
            }
            "SIGNED-SHORT" | "SIGNED-INT" | "SIGNED-LONG" => Usage::FixedBinary {
                word: w.to_string(),
                signed: true,
            },
            "UNSIGNED-SHORT" | "UNSIGNED-INT" | "UNSIGNED-LONG" => Usage::FixedBinary {
                word: w.to_string(),
                signed: false,
            },
            "INDEX" => Usage::Index,
            "POINTER" | "PROGRAM-POINTER" | "PROCEDURE-POINTER" | "FUNCTION-POINTER" => {
                Usage::Pointer { word: w.to_string() }
            }
            "NATIONAL" => Usage::National,
            other => Usage::Other {
                word: other.to_string(),
            },
        }
    }

    fn data_entry(&mut self, screen: bool) -> PResult<DataItem> {
        let pos = self.pos();
        let level: u8 = self.peek().text.parse().unwrap_or(0);
        self.i += 1;
        let mut it = DataItem::new(level, pos);
        // name
        if self.at_kind(TokKind::Word) {
            let w = self.peek().up.clone();
            if w == "FILLER" {
                self.i += 1;
            } else if !self.is_reserved(&w) && !USAGE_WORDS.contains(&w.as_str()) {
                self.data_names.insert(w.clone());
                it.name = Some(w);
                self.i += 1;
            }
        }
        if level == 78 {
            self.eat("VALUE");
            self.eat("IS");
            it.constant = Some(self.expr()?);
            self.expect_period()?;
            return Ok(it);
        }
        while !self.eof() && !self.at_period() {
            let p = self.pos();
            if screen {
                // screen entries: keep PIC, VALUE, and everything else as written
                if self.at("PIC") || self.at("PICTURE") {
                    self.picture_clause(&mut it)?;
                } else {
                    let t = self.peek().text.clone();
                    self.i += 1;
                    it.other.push(t);
                }
                continue;
            }
            if self.eat("REDEFINES") {
                it.redefines = Some(self.peek().up.clone());
                self.i += 1;
            } else if self.at("PIC") || self.at("PICTURE") {
                self.picture_clause(&mut it)?;
            } else if self.eat("USAGE") {
                self.eat("IS");
                let w = self.peek().up.clone();
                if w == "OBJECT" {
                    let r = self.raw_until(&|p: &Parser| p.at_period());
                    it.usage = Some(Usage::Other { word: r });
                    continue;
                }
                self.i += 1;
                it.usage = Some(self.usage_from(&w));
            } else if self.at_any(USAGE_WORDS) {
                let w = self.peek().up.clone();
                self.i += 1;
                it.usage = Some(self.usage_from(&w));
            } else if self.at("VALUE") || self.at("VALUES") {
                self.i += 1;
                self.eat_any(&["IS", "ARE"]);
                if level == 88 && self.ext.value_any && self.at("ANY") {
                    self.i += 1;
                    it.condition_any = true;
                } else if level == 88 {
                    loop {
                        let from = self.value()?;
                        let thru = if self.eat("THRU") || self.eat("THROUGH") {
                            Some(self.value()?)
                        } else {
                            None
                        };
                        it.condition_values.push(CondValue { from, thru });
                        if !(self.at_kind(TokKind::Literal)
                            || self.at_kind(TokKind::Number)
                            || self.at("ALL")
                            || self.figurative_ahead())
                        {
                            break;
                        }
                    }
                } else {
                    it.value = Some(self.value()?);
                }
            } else if level == 88 && (self.at("WHEN") || self.at("FALSE")) {
                self.eat("WHEN");
                self.eat("SET");
                self.eat("TO");
                self.expect("FALSE")?;
                self.eat("IS");
                it.false_value = Some(self.value()?);
            } else if self.at("OCCURS") {
                let p = self.pos();
                self.i += 1;
                let o = self.occurs()?;
                if it.occurs.is_none() {
                    it.occurs = Some(o);
                } else if self.ext.repeated_occurs {
                    it.inner_occurs.push(o);
                } else {
                    return Err(Diagnostic::error(p, "cobfront: OCCURS given twice for one item"));
                }
            } else if self.at("SIGN") || self.at("LEADING") || self.at("TRAILING") {
                self.eat("SIGN");
                self.eat("IS");
                let leading = match self.eat_any(&["LEADING", "TRAILING"]).as_deref() {
                    Some("LEADING") => true,
                    Some(_) => false,
                    None => return self.err("cobfront: SIGN needs LEADING or TRAILING"),
                };
                let separate = self.eat("SEPARATE");
                if separate {
                    self.eat("CHARACTER");
                }
                it.sign = Some(SignClause { leading, separate });
            } else if self.eat("SYNC") || self.eat("SYNCHRONIZED") {
                it.synchronized = true;
                self.eat_any(&["LEFT", "RIGHT"]);
            } else if self.eat("JUST") || self.eat("JUSTIFIED") {
                it.justified = true;
                self.eat("RIGHT");
            } else if self.eat("BLANK") {
                self.eat("WHEN");
                self.eat_any(&["ZERO", "ZEROS", "ZEROES"])
                    .ok_or_else(|| Diagnostic::error(p, "cobfront: BLANK WHEN ZERO expected"))?;
                it.blank_when_zero = true;
            } else if self.eat("IS") {
                continue; // IS EXTERNAL / IS GLOBAL
            } else if self.eat("EXTERNAL") {
                it.external = true;
                if self.eat("AS") && self.at_kind(TokKind::Literal) {
                    it.external_name = Some(self.peek().value.clone());
                    self.i += 1;
                }
            } else if self.eat("GLOBAL") {
                it.global = true;
            } else if self.eat("BASED") {
                it.based = true;
            } else if self.eat("RENAMES") {
                let a = self.ident()?;
                let b = if self.eat("THRU") || self.eat("THROUGH") {
                    Some(self.ident()?)
                } else {
                    None
                };
                it.renames = Some((a, b));
            } else if self.eat("CONSTANT") {
                self.eat("IS");
                self.eat("GLOBAL");
                self.eat("AS");
                it.constant = Some(self.expr()?);
            } else if self.at("ANY") && self.at_k(1, "LENGTH") {
                self.i += 2;
                it.other.push("ANY LENGTH".into());
            } else {
                return self.err(format!(
                    "cobfront: unexpected {} in a data description entry",
                    self.found()
                ));
            }
        }
        self.expect_period()?;
        if level == 88 && it.condition_values.is_empty() && !it.condition_any {
            self.diags
                .push(Diagnostic::error(pos, "cobfront: level 88 without VALUE"));
        }
        Ok(it)
    }

    fn figurative_ahead(&self) -> bool {
        self.peek().kind == TokKind::Word && FIGURATIVES.contains(&self.peek().up.as_str())
    }

    fn picture_clause(&mut self, it: &mut DataItem) -> PResult<()> {
        self.i += 1;
        self.eat("IS");
        let t = self.peek().clone();
        if !matches!(t.kind, TokKind::Pic | TokKind::Word | TokKind::Number) {
            return self.err("cobfront: PICTURE needs a character-string");
        }
        self.i += 1;
        match picture::analyse(&t.text, self.currency) {
            Ok(p) => it.picture = Some(p),
            Err(m) => return Err(Diagnostic::error(t.pos, format!("cobfront: PICTURE {}: {}", t.text, m))),
        }
        Ok(())
    }

    fn occurs(&mut self) -> PResult<Occurs> {
        let n = |p: &mut Parser| -> PResult<u32> {
            if p.at_kind(TokKind::Number) {
                let v = p
                    .peek()
                    .text
                    .parse()
                    .map_err(|_| Diagnostic::error(p.pos(), "cobfront: bad OCCURS count"))?;
                p.i += 1;
                Ok(v)
            } else {
                p.err(format!("cobfront: expected an OCCURS count, found {}", p.found()))
            }
        };
        let a = n(self)?;
        let (min, max) = if self.eat("TO") { (a, n(self)?) } else { (a, a) };
        self.eat("TIMES");
        let mut o = Occurs {
            min,
            max,
            depending_on: None,
            keys: vec![],
            indexed_by: vec![],
        };
        loop {
            if self.eat("DEPENDING") {
                self.eat("ON");
                o.depending_on = Some(self.ident()?);
            } else if self.at("ASCENDING") || self.at("DESCENDING") {
                let asc = self.at("ASCENDING");
                self.i += 1;
                self.eat("KEY");
                self.eat("IS");
                let mut keys = vec![];
                while self.is_ident_start() {
                    keys.push(self.ident()?);
                }
                o.keys.push((asc, keys));
            } else if self.eat("INDEXED") {
                self.eat("BY");
                while self.at_kind(TokKind::Word) && !self.is_reserved(&self.peek().up) {
                    let name = self.peek().up.clone();
                    // an index name is a data name (`DISPLAY IX.` is not a paragraph IX)
                    self.data_names.insert(name.clone());
                    o.indexed_by.push(name);
                    self.i += 1;
                }
            } else {
                break;
            }
        }
        Ok(o)
    }

    // ------------------------------------------------------------ procedure division

    fn at_procedure_end(&self) -> bool {
        self.eof()
            || (self.at("END") && (self.at_k(1, "PROGRAM") || self.at_k(1, "FUNCTION") || self.at_k(1, "DECLARATIVES")))
            || self.at_program_start()
    }

    fn procedure_division(&mut self) -> ProcedureDivision {
        let pos = self.pos();
        self.i += 2;
        self.in_procedure = true;
        let mut pd = ProcedureDivision {
            using: vec![],
            returning: None,
            declaratives: vec![],
            sections: vec![],
            pos,
        };
        if self.eat("USING") || self.eat("CHAINING") {
            match self.using_params() {
                Ok(u) => pd.using = u,
                Err(d) => self.diags.push(d),
            }
        }
        if self.eat("RETURNING") || self.eat("GIVING") {
            match self.ident() {
                Ok(id) => pd.returning = Some(id),
                Err(d) => self.diags.push(d),
            }
        }
        if let Err(d) = self.expect_period() {
            self.recover_to_period(d);
        }
        if self.at("DECLARATIVES") {
            self.i += 1;
            let _ = self.expect_period();
            pd.declaratives = self.sections(true);
            if self.at("END") && self.at_k(1, "DECLARATIVES") {
                self.i += 2;
                let _ = self.expect_period();
            } else {
                self.diags.push(Diagnostic::error(
                    self.pos(),
                    "cobfront: DECLARATIVES without END DECLARATIVES",
                ));
            }
        }
        pd.sections = self.sections(false);
        pd
    }

    fn using_params(&mut self) -> PResult<Vec<UsingParam>> {
        let mut v = vec![];
        let mut mode = PassMode::Reference;
        loop {
            if self.eat("BY") {
                continue;
            }
            if self.eat("REFERENCE") {
                mode = PassMode::Reference;
                continue;
            }
            if self.eat("VALUE") {
                mode = PassMode::Value;
                continue;
            }
            if self.eat("CONTENT") {
                mode = PassMode::Content;
                continue;
            }
            let optional = self.eat("OPTIONAL");
            if self.is_ident_start() {
                v.push(UsingParam {
                    mode,
                    name: self.ident()?,
                    optional,
                });
                continue;
            }
            break;
        }
        Ok(v)
    }

    fn at_section_header(&self) -> bool {
        let t = self.peek();
        // `EXIT SECTION.` is a statement, not a section named EXIT
        matches!(t.kind, TokKind::Word | TokKind::Number)
            && !(t.kind == TokKind::Word && (VERBS.contains(&t.up.as_str()) || self.is_reserved(&t.up)))
            && self.at_k(1, "SECTION")
            && (self.peek_at(2).kind == TokKind::Period
                || (self.peek_at(2).kind == TokKind::Number && self.peek_at(3).kind == TokKind::Period))
    }
    fn at_paragraph_header(&self) -> bool {
        let t = self.peek();
        matches!(t.kind, TokKind::Word | TokKind::Number)
            && self.peek_at(1).kind == TokKind::Period
            && !(t.kind == TokKind::Word && (VERBS.contains(&t.up.as_str()) || self.is_reserved(&t.up)))
    }

    fn sections(&mut self, declaratives: bool) -> Vec<Section> {
        let mut secs: Vec<Section> = vec![];
        let start = self.pos();
        let mut sec = Section {
            name: String::new(),
            segment: None,
            use_statement: None,
            paragraphs: vec![],
            pos: start,
        };
        let mut para = Paragraph {
            name: String::new(),
            sentences: vec![],
            pos: start,
        };
        loop {
            if self.at_procedure_end() {
                break;
            }
            if self.at_section_header() {
                let pos = self.pos();
                let name = self.peek().up.clone();
                self.i += 2;
                let segment = if self.at_kind(TokKind::Number) {
                    let s = self.peek().text.parse().ok();
                    self.i += 1;
                    s
                } else {
                    None
                };
                self.i += 1; // period
                flush_para(
                    &mut sec,
                    std::mem::replace(
                        &mut para,
                        Paragraph {
                            name: String::new(),
                            sentences: vec![],
                            pos,
                        },
                    ),
                );
                let old = std::mem::replace(
                    &mut sec,
                    Section {
                        name,
                        segment,
                        use_statement: None,
                        paragraphs: vec![],
                        pos,
                    },
                );
                if !old.name.is_empty() || !old.paragraphs.is_empty() {
                    secs.push(old);
                }
                if declaratives && self.at("USE") {
                    let s = self.raw_until_period();
                    sec.use_statement = Some(s);
                }
                continue;
            }
            if self.at_paragraph_header() {
                let pos = self.pos();
                let name = self.peek().up.clone();
                self.i += 2;
                let old = std::mem::replace(
                    &mut para,
                    Paragraph {
                        name,
                        sentences: vec![],
                        pos,
                    },
                );
                flush_para(&mut sec, old);
                continue;
            }
            let s = self.sentence();
            para.sentences.push(s);
        }
        flush_para(&mut sec, para);
        if !sec.name.is_empty() || !sec.paragraphs.is_empty() {
            secs.push(sec);
        }
        secs
    }

    fn sentence(&mut self) -> Sentence {
        let pos = self.pos();
        let mut stmts = vec![];
        loop {
            stmts.extend(self.stmt_list());
            if self.at_period() {
                self.i += 1;
                break;
            }
            if self.at_procedure_end() || self.at_section_header() {
                break;
            }
            if self.at_unterminated_paragraph() && self.at_paragraph_header() {
                break;
            }
            // something that is not a statement: report it and skip it
            let d = Diagnostic::error(
                self.pos(),
                format!("cobfront: expected a statement, found {}", self.found()),
            );
            self.diags.push(d);
            let start = self.i;
            self.i += 1;
            while !self.eof() && !self.at_period() && !self.at_verb() {
                self.i += 1;
            }
            let text = self.t[start..self.i]
                .iter()
                .map(|t| t.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            stmts.push(Statement {
                pos: self.t[start].pos,
                end: self.last_pos(start),
                stmt: Stmt::Unparsed {
                    verb: String::new(),
                    text,
                },
            });
        }
        Sentence { statements: stmts, pos }
    }

    /// Statements until something that is not a verb.
    fn stmt_list(&mut self) -> Vec<Statement> {
        let mut v = vec![];
        while self.at_verb() {
            v.push(self.statement());
        }
        v
    }

    /// Where the last token consumed since `start` begins.
    fn last_pos(&self, start: usize) -> Pos {
        if self.i > start {
            self.t[(self.i - 1).min(self.t.len() - 1)].pos
        } else {
            self.t.get(start).map(|t| t.pos).unwrap_or_default()
        }
    }

    fn statement(&mut self) -> Statement {
        let pos = self.pos();
        let start = self.i;
        let verb = self.peek().up.clone();
        let r = self.statement_inner();
        match r {
            Ok(stmt) => Statement {
                pos,
                end: self.last_pos(start),
                stmt,
            },
            Err(d) => {
                self.diags.push(d);
                if self.i <= start {
                    self.i = start + 1;
                }
                // skip to the next verb, period or scope terminator
                while !self.eof() && !self.at_period() && !self.at_verb() && !self.peek().up.starts_with("END-") {
                    self.i += 1;
                }
                if self.peek().up.starts_with("END-") && !self.peek().up.starts_with("END-OF") {
                    self.i += 1;
                }
                let text = self.t[start..self.i.min(self.t.len())]
                    .iter()
                    .map(|t| t.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                Statement {
                    pos,
                    end: self.last_pos(start),
                    stmt: Stmt::Unparsed { verb, text },
                }
            }
        }
    }

    fn statement_inner(&mut self) -> PResult<Stmt> {
        if self.at_kind(TokKind::Exec) {
            let t = self.peek().clone();
            self.i += 1;
            return Ok(Stmt::Exec {
                language: t.up,
                body: t.value,
            });
        }
        let verb = self.peek().up.clone();
        self.i += 1;
        match verb.as_str() {
            "ACCEPT" => self.s_accept(),
            "DISPLAY" => self.s_display(),
            "MOVE" => self.s_move(),
            "ADD" => self.s_add_sub(true),
            "SUBTRACT" => self.s_add_sub(false),
            "MULTIPLY" => self.s_multiply(),
            "DIVIDE" => self.s_divide(),
            "COMPUTE" => self.s_compute(),
            "INITIALIZE" => self.s_initialize(),
            "IF" => self.s_if(),
            "EVALUATE" => self.s_evaluate(),
            "PERFORM" => self.s_perform(),
            "GO" => self.s_goto(),
            "ALTER" => self.s_alter(),
            "CALL" => self.s_call(),
            "CANCEL" => {
                let mut v = vec![];
                while self.is_operand_start() {
                    v.push(self.operand()?);
                }
                Ok(Stmt::Cancel { programs: v })
            }
            "STOP" => self.s_stop(),
            "GOBACK" => {
                let returning = if self.eat("RETURNING") || self.eat("GIVING") {
                    Some(self.operand()?)
                } else {
                    None
                };
                Ok(Stmt::GoBack { returning })
            }
            "EXIT" => self.s_exit(),
            "CONTINUE" => Ok(Stmt::Continue),
            "NEXT" => {
                self.expect("SENTENCE")?;
                Ok(Stmt::NextSentence)
            }
            "STRING" => self.s_string(),
            "UNSTRING" => self.s_unstring(),
            "INSPECT" => self.s_inspect(),
            "SET" => self.s_set(),
            "SEARCH" => self.s_search(),
            "OPEN" => self.s_open(),
            "CLOSE" => self.s_close(),
            "READ" => self.s_read(),
            "WRITE" => self.s_write(),
            "REWRITE" => {
                let record = self.ident()?;
                let from = if self.eat("FROM") { Some(self.operand()?) } else { None };
                let handlers = self.handlers(&[HandlerKind::InvalidKey], "END-REWRITE")?;
                Ok(Stmt::Rewrite { record, from, handlers })
            }
            "DELETE" => {
                let file = self.name_word()?;
                self.eat("RECORD");
                let handlers = self.handlers(&[HandlerKind::InvalidKey], "END-DELETE")?;
                Ok(Stmt::Delete { file, handlers })
            }
            "START" => self.s_start(),
            "SORT" => self.s_sort(),
            "MERGE" => self.s_merge(),
            "RELEASE" => {
                let record = self.ident()?;
                let from = if self.eat("FROM") { Some(self.operand()?) } else { None };
                Ok(Stmt::Release { record, from })
            }
            "RETURN" => {
                let file = self.name_word()?;
                self.eat("RECORD");
                let into = if self.eat("INTO") { Some(self.ident()?) } else { None };
                let handlers = self.handlers(&[HandlerKind::AtEnd], "END-RETURN")?;
                Ok(Stmt::Return { file, into, handlers })
            }
            "ALLOCATE" => {
                let target = self.ident()?;
                let initialized = self.eat("INITIALIZED");
                let returning = if self.eat("RETURNING") {
                    Some(self.ident()?)
                } else {
                    None
                };
                Ok(Stmt::Allocate {
                    target,
                    initialized,
                    returning,
                })
            }
            "FREE" => {
                let mut v = vec![];
                while self.is_ident_start() {
                    v.push(self.ident()?);
                }
                Ok(Stmt::Free { targets: v })
            }
            "ENTRY" => {
                if !self.at_kind(TokKind::Literal) {
                    return self.err("cobfront: ENTRY needs a literal name");
                }
                let name = self.literal_tok();
                let using = if self.eat("USING") {
                    self.using_params()?
                } else {
                    vec![]
                };
                Ok(Stmt::Entry { name, using })
            }
            "UNLOCK" => {
                let file = self.name_word()?;
                self.eat_any(&["RECORD", "RECORDS"]);
                Ok(Stmt::Unlock { file })
            }
            "COMMIT" => Ok(Stmt::Commit),
            "ROLLBACK" => Ok(Stmt::Rollback),
            other => {
                self.i -= 1;
                self.err(format!(
                    "cobfront: the {} statement is not supported yet (ROADMAP: statements)",
                    other
                ))
            }
        }
    }

    // ------------------------------------------------------------ handlers

    /// Conditional phrases (`ON SIZE ERROR`, `AT END`, `INVALID KEY`, ...) and
    /// the optional scope terminator.
    fn handlers(&mut self, kinds: &[HandlerKind], end: &str) -> PResult<Vec<Handler>> {
        let mut v = vec![];
        loop {
            let save = self.i;
            let not = self.eat("NOT");
            let mut kind = None;
            for &k in kinds {
                let ok = match k {
                    HandlerKind::SizeError => {
                        if self.at("ON") && self.at_k(1, "SIZE") {
                            self.i += 1;
                        }
                        if self.at("SIZE") && self.at_k(1, "ERROR") {
                            self.i += 2;
                            true
                        } else {
                            false
                        }
                    }
                    HandlerKind::AtEnd => {
                        if self.at("AT") && self.at_k(1, "END") {
                            self.i += 1;
                        }
                        if self.at("END")
                            && !self.at_k(1, "PROGRAM")
                            && !self.at_k(1, "FUNCTION")
                            && !self.at_k(1, "DECLARATIVES")
                        {
                            self.i += 1;
                            true
                        } else {
                            false
                        }
                    }
                    HandlerKind::InvalidKey => {
                        if self.eat("INVALID") {
                            self.eat("KEY");
                            true
                        } else {
                            false
                        }
                    }
                    HandlerKind::Overflow => {
                        if self.at("ON") && self.at_k(1, "OVERFLOW") {
                            self.i += 1;
                        }
                        self.eat("OVERFLOW")
                    }
                    HandlerKind::Exception => {
                        if self.at("ON") && self.at_k(1, "EXCEPTION") {
                            self.i += 1;
                        }
                        self.eat("EXCEPTION")
                    }
                    HandlerKind::EndOfPage => {
                        if self.at("AT") && (self.at_k(1, "END-OF-PAGE") || self.at_k(1, "EOP")) {
                            self.i += 1;
                        }
                        self.eat("END-OF-PAGE") || self.eat("EOP")
                    }
                };
                if ok {
                    kind = Some(k);
                    break;
                }
            }
            // extension: ON SIZE ERROR on STRING/UNSTRING is ON OVERFLOW
            if kind.is_none()
                && self.ext.size_error_on_string
                && kinds == [HandlerKind::Overflow]
                && (self.at("SIZE") || self.at("ON") && self.at_k(1, "SIZE"))
            {
                self.eat("ON");
                if self.at("SIZE") && self.at_k(1, "ERROR") {
                    self.i += 2;
                    kind = Some(HandlerKind::Overflow);
                }
            }
            let Some(kind) = kind else {
                self.i = save;
                break;
            };
            let body = if kind == HandlerKind::AtEnd {
                self.at_end_body()
            } else {
                self.stmt_list()
            };
            v.push(Handler { kind, not, body });
        }
        self.eat(end);
        Ok(v)
    }

    // ------------------------------------------------------------ operands

    fn is_ident_start(&self) -> bool {
        let t = self.peek();
        t.kind == TokKind::Word
            && !self.is_reserved(&t.up)
            && !VERBS.contains(&t.up.as_str())
            && !self.at_unterminated_paragraph()
            && !(self.ext.unstring_counts && t.up == "COUNTS" && !self.data_names.contains("COUNTS"))
    }

    /// Extension `paragraph_ends_sentence`: `P.` where P is not a data or file name.
    fn at_unterminated_paragraph(&self) -> bool {
        let t = self.peek();
        self.ext.paragraph_ends_sentence
            && self.in_procedure
            && matches!(t.kind, TokKind::Word | TokKind::Number)
            && self.peek_at(1).kind == TokKind::Period
            && !self.data_names.contains(&t.up)
            && !self.file_names_declared.contains(&t.up)
    }

    fn is_operand_start(&self) -> bool {
        let t = self.peek();
        match t.kind {
            TokKind::Literal | TokKind::Number => true,
            TokKind::Word => {
                self.is_ident_start()
                    || FIGURATIVES.contains(&t.up.as_str())
                    || t.up == "ALL"
                    || t.up == "FUNCTION"
                    || ((t.up == "LENGTH" || t.up == "ADDRESS") && self.at_k(1, "OF"))
                    || self.at_implicit_function()
            }
            _ => false,
        }
    }

    /// Extension: `LENGTH(X)`, an intrinsic function without `FUNCTION`.
    fn at_implicit_function(&self) -> bool {
        let t = self.peek();
        t.kind == TokKind::Word
            && self.peek_at(1).kind == TokKind::LParen
            && self.ext.implicit_functions.contains(&t.up)
            && !self.data_names.contains(&t.up)
    }

    /// Extension: a bare paragraph name as the whole of an AT END phrase.
    fn at_bare_paragraph(&self) -> bool {
        if !self.ext.at_end_paragraph {
            return false;
        }
        let t = self.peek();
        if !matches!(t.kind, TokKind::Word | TokKind::Number)
            || (t.kind == TokKind::Word && (self.is_reserved(&t.up) || VERBS.contains(&t.up.as_str())))
            || self.data_names.contains(&t.up)
        {
            return false;
        }
        let n = self.peek_at(1);
        self.i + 1 >= self.t.len()
            || n.kind == TokKind::Period
            || (n.kind == TokKind::Word
                && (n.up.starts_with("END-") || n.up == "NOT" || n.up == "WHEN" || VERBS.contains(&n.up.as_str())))
    }

    /// The body of an AT END phrase: statements, or (extension) a paragraph to go to.
    fn at_end_body(&mut self) -> Vec<Statement> {
        if self.at_bare_paragraph() {
            let t = self.peek().clone();
            self.i += 1;
            return vec![Statement {
                pos: t.pos,
                end: t.pos,
                stmt: Stmt::GoTo {
                    targets: vec![t.up],
                    depending: None,
                },
            }];
        }
        if self.ext.at_end_one_statement {
            return if self.at_verb() { vec![self.statement()] } else { vec![] };
        }
        self.stmt_list()
    }

    /// A procedure name: a word or a number (`100-START`, `0100`), with `OF section`.
    fn name_word(&mut self) -> PResult<String> {
        let t = self.peek().clone();
        if !matches!(t.kind, TokKind::Word | TokKind::Number) || (t.kind == TokKind::Word && self.is_reserved(&t.up)) {
            return self.err(format!("cobfront: expected a name, found {}", self.found()));
        }
        self.i += 1;
        Ok(t.up)
    }
    fn proc_name(&mut self) -> PResult<String> {
        let mut n = self.name_word()?;
        if (self.at("OF") || self.at("IN")) && matches!(self.peek_at(1).kind, TokKind::Word | TokKind::Number) {
            self.i += 1;
            let s = self.name_word()?;
            n = format!("{} OF {}", n, s);
        }
        Ok(n)
    }

    pub fn ident(&mut self) -> PResult<Ident> {
        let t = self.peek().clone();
        if !self.is_ident_start() {
            return self.err(format!("cobfront: expected a data name, found {}", self.found()));
        }
        self.i += 1;
        let mut id = Ident::simple(&t.up, t.pos);
        while (self.at("OF") || self.at("IN")) && self.peek_at(1).kind == TokKind::Word {
            self.i += 1;
            id.qualifiers.push(self.peek().up.clone());
            self.i += 1;
        }
        if self.at_kind(TokKind::LParen) {
            if self.paren_has_colon() {
                id.refmod = Some(self.refmod()?);
                return Ok(id);
            }
            self.i += 1;
            while !self.at_kind(TokKind::RParen) {
                if self.eof() {
                    return self.err("cobfront: subscript list is not closed");
                }
                if self.eat("ALL") {
                    id.subscripts.push(Subscript::All);
                } else {
                    let e = self.expr()?;
                    id.subscripts.push(Subscript::Expr { expr: e });
                }
            }
            self.i += 1;
            // extension: T(I)(J) is T(I, J)
            while self.ext.chained_subscripts && self.at_kind(TokKind::LParen) && !self.paren_has_colon() {
                self.i += 1;
                while !self.at_kind(TokKind::RParen) {
                    if self.eof() {
                        return self.err("cobfront: subscript list is not closed");
                    }
                    let e = self.expr()?;
                    id.subscripts.push(Subscript::Expr { expr: e });
                }
                self.i += 1;
            }
            if self.at_kind(TokKind::LParen) && self.paren_has_colon() {
                id.refmod = Some(self.refmod()?);
            }
        }
        Ok(id)
    }

    /// Does the parenthesised group starting here have a `:` at its own depth?
    fn paren_has_colon(&self) -> bool {
        let mut depth = 0;
        let mut k = self.i;
        while k < self.t.len() {
            match self.t[k].kind {
                TokKind::LParen => depth += 1,
                TokKind::RParen => {
                    depth -= 1;
                    if depth == 0 {
                        return false;
                    }
                }
                TokKind::Colon if depth == 1 => return true,
                TokKind::Period => return false,
                _ => {}
            }
            k += 1;
        }
        false
    }

    fn refmod(&mut self) -> PResult<RefMod> {
        self.i += 1; // (
        let start = self.expr()?;
        if !self.at_kind(TokKind::Colon) {
            return self.err("cobfront: expected ':' in reference modification");
        }
        self.i += 1;
        let length = if self.at_kind(TokKind::RParen) {
            None
        } else {
            Some(Box::new(self.expr()?))
        };
        if !self.at_kind(TokKind::RParen) {
            return self.err("cobfront: expected ')' after reference modification");
        }
        self.i += 1;
        Ok(RefMod {
            start: Box::new(start),
            length,
        })
    }

    fn literal_tok(&mut self) -> Literal {
        let t = self.peek().clone();
        self.i += 1;
        if t.kind == TokKind::Number {
            let kind = if t.up.contains('E') {
                LitKind::Float
            } else {
                LitKind::Numeric
            };
            return Literal {
                text: t.text.clone(),
                kind,
                value: t.text.replace(',', "."),
            };
        }
        let kind = match t.up.as_str() {
            "X" | "H" => LitKind::Hex,
            "N" | "U" | "G" => LitKind::National,
            "NX" | "UX" => LitKind::NationalHex,
            "Z" | "L" => LitKind::NullTerminated,
            "B" => LitKind::Boolean,
            "BX" => LitKind::BooleanHex,
            _ => LitKind::Alphanumeric,
        };
        let mut lit = Literal {
            text: t.text.clone(),
            kind,
            value: t.value.clone(),
        };
        // `"AB" & "CD"`
        while self.peek().is_op("&") && self.peek_at(1).kind == TokKind::Literal {
            self.i += 1;
            let n = self.peek().clone();
            self.i += 1;
            lit.text = format!("{} & {}", lit.text, n.text);
            lit.value.push_str(&n.value);
        }
        lit
    }

    pub fn operand(&mut self) -> PResult<Operand> {
        let t = self.peek().clone();
        match t.kind {
            TokKind::Literal | TokKind::Number => Ok(Operand::Literal {
                lit: self.literal_tok(),
            }),
            TokKind::Word => {
                if self.eat("ALL") {
                    if self.at_kind(TokKind::Literal) {
                        return Ok(Operand::AllLiteral {
                            lit: self.literal_tok(),
                        });
                    }
                    if let Some(f) = self.figurative() {
                        return Ok(Operand::Figurative { fig: f });
                    }
                    return self.err("cobfront: ALL needs a literal or figurative constant");
                }
                if let Some(f) = self.figurative() {
                    return Ok(Operand::Figurative { fig: f });
                }
                if self.at("FUNCTION") || self.at_implicit_function() {
                    if self.at("FUNCTION") {
                        self.i += 1;
                    }
                    let name = self.peek().up.clone();
                    if self.peek().kind != TokKind::Word {
                        return self.err("cobfront: FUNCTION needs a function name");
                    }
                    self.i += 1;
                    let mut call = FunctionCall {
                        name,
                        args: vec![],
                        modifier: None,
                        refmod: None,
                    };
                    if self.at_kind(TokKind::LParen) && !self.paren_has_colon() {
                        self.i += 1;
                        while !self.at_kind(TokKind::RParen) {
                            if self.eof() {
                                return self.err("cobfront: function arguments are not closed");
                            }
                            if self.at("ALL") && self.peek_at(1).kind == TokKind::RParen {
                                // FUNCTION SUM(TBL(ALL)) is inside an ident; bare ALL is odd
                                return self.err("cobfront: unexpected ALL in function arguments");
                            }
                            if !call.args.is_empty() && self.at_any(&["LEADING", "TRAILING", "ANYCASE"]) {
                                // FUNCTION TRIM(X TRAILING), NUMVAL-C(X ANYCASE)
                                call.modifier = Some(self.peek().up.clone());
                                self.i += 1;
                                continue;
                            }
                            call.args.push(self.expr()?);
                        }
                        self.i += 1;
                    }
                    if self.at_kind(TokKind::LParen) && self.paren_has_colon() {
                        call.refmod = Some(self.refmod()?);
                    }
                    return Ok(Operand::Function { call });
                }
                if (self.at("LENGTH") || self.at("ADDRESS")) && self.at_k(1, "OF") {
                    let len = self.at("LENGTH");
                    self.i += 2;
                    let ident = self.ident()?;
                    return Ok(if len {
                        Operand::LengthOf { ident }
                    } else {
                        Operand::AddressOf { ident }
                    });
                }
                Ok(Operand::Ident { ident: self.ident()? })
            }
            _ => self.err(format!("cobfront: expected an operand, found {}", self.found())),
        }
    }

    // ------------------------------------------------------------ expressions

    pub fn expr(&mut self) -> PResult<Expr> {
        let mut left = self.term()?;
        loop {
            let t = self.peek().clone();
            let op = if t.is_op("+") {
                BinOp::Add
            } else if t.is_op("-") {
                BinOp::Sub
            } else if t.kind == TokKind::Number && (t.text.starts_with('+') || t.text.starts_with('-')) {
                // `A -1`: a signed literal right after an operand is a subtraction
                self.i += 1;
                let op = if t.text.starts_with('-') {
                    BinOp::Sub
                } else {
                    BinOp::Add
                };
                let mag = &t.text[1..];
                let lit = Literal {
                    text: mag.to_string(),
                    kind: LitKind::Numeric,
                    value: mag.to_string(),
                };
                let mut right = Expr::Operand {
                    operand: Operand::Literal { lit },
                };
                // the literal binds as a term: `A -1 * B` is A - (1 * B)
                right = self.term_rest(right)?;
                left = Expr::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                };
                continue;
            } else {
                break;
            };
            self.i += 1;
            let right = self.term()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn term(&mut self) -> PResult<Expr> {
        let f = self.power()?;
        self.term_rest(f)
    }

    fn term_rest(&mut self, mut left: Expr) -> PResult<Expr> {
        loop {
            let op = if self.peek().is_op("*") {
                BinOp::Mul
            } else if self.peek().is_op("/") {
                BinOp::Div
            } else {
                break;
            };
            self.i += 1;
            let right = self.power()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn power(&mut self) -> PResult<Expr> {
        let mut left = self.unary()?;
        while self.peek().is_op("**") {
            self.i += 1;
            let right = self.unary()?;
            left = Expr::Binary {
                op: BinOp::Pow,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn unary(&mut self) -> PResult<Expr> {
        if self.peek().is_op("-") {
            self.i += 1;
            return Ok(Expr::Neg {
                expr: Box::new(self.unary()?),
            });
        }
        if self.peek().is_op("+") {
            self.i += 1;
            return Ok(Expr::Plus {
                expr: Box::new(self.unary()?),
            });
        }
        if self.at_kind(TokKind::LParen) {
            self.i += 1;
            let e = self.expr()?;
            if !self.at_kind(TokKind::RParen) {
                return self.err(format!("cobfront: expected ')', found {}", self.found()));
            }
            self.i += 1;
            return Ok(e);
        }
        Ok(Expr::Operand {
            operand: self.operand()?,
        })
    }

    // ------------------------------------------------------------ conditions

    fn at_relop(&self) -> bool {
        let t = self.peek();
        (t.kind == TokKind::Op && rel_from_op(&t.text).is_some())
            || t.is_word("EQUAL")
            || t.is_word("EQUALS")
            || t.is_word("GREATER")
            || t.is_word("LESS")
    }

    fn relop(&mut self) -> PResult<RelOp> {
        let t = self.peek().clone();
        self.i += 1;
        if t.kind == TokKind::Op {
            if let Some(r) = rel_from_op(&t.text) {
                return Ok(r);
            }
        }
        match t.up.as_str() {
            "EQUAL" | "EQUALS" => {
                self.eat("TO");
                Ok(RelOp::Eq)
            }
            "GREATER" | "LESS" => {
                self.eat("THAN");
                let or_equal = if self.at("OR") && self.at_k(1, "EQUAL") {
                    self.i += 2;
                    self.eat("TO");
                    true
                } else {
                    false
                };
                Ok(match (t.up.as_str(), or_equal) {
                    ("GREATER", false) => RelOp::Gt,
                    ("GREATER", true) => RelOp::Ge,
                    ("LESS", false) => RelOp::Lt,
                    _ => RelOp::Le,
                })
            }
            _ => Err(Diagnostic::error(
                t.pos,
                format!("cobfront: expected a relational operator, found '{}'", t.text),
            )),
        }
    }

    pub fn cond(&mut self) -> PResult<Cond> {
        let mut last = None;
        self.cond_or(&mut last)
    }

    fn cond_or(&mut self, last: &mut Option<(Expr, RelOp)>) -> PResult<Cond> {
        let mut left = self.cond_and(last)?;
        while self.at("OR") {
            self.i += 1;
            let right = self.cond_and(last)?;
            left = Cond::Or {
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn cond_and(&mut self, last: &mut Option<(Expr, RelOp)>) -> PResult<Cond> {
        let mut left = self.cond_not(last)?;
        while self.at("AND") {
            self.i += 1;
            let right = self.cond_not(last)?;
            left = Cond::And {
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn cond_not(&mut self, last: &mut Option<(Expr, RelOp)>) -> PResult<Cond> {
        if self.at("NOT") {
            // NOT before a relational operator belongs to the abbreviated relation
            let save = self.i;
            self.i += 1;
            if self.at_relop() {
                self.i = save;
                return self.cond_primary(last);
            }
            let c = self.cond_not(last)?;
            return Ok(Cond::Not { cond: Box::new(c) });
        }
        self.cond_primary(last)
    }

    fn cond_primary(&mut self, last: &mut Option<(Expr, RelOp)>) -> PResult<Cond> {
        let pos = self.pos();
        // abbreviated: `... OR > 5`, `... AND NOT = 3`
        if self.at_relop()
            || (self.at("NOT") && {
                self.peek_at(1).kind == TokKind::Op
                    || self.at_k(1, "EQUAL")
                    || self.at_k(1, "GREATER")
                    || self.at_k(1, "LESS")
            })
        {
            let Some((subj, _)) = last.clone() else {
                return self.err("cobfront: relational operator with no subject");
            };
            let not = self.eat("NOT");
            let mut op = self.relop()?;
            if not {
                op = op.negate();
            }
            let right = self.expr()?;
            *last = Some((subj.clone(), op));
            return Ok(Cond::Relation { left: subj, op, right });
        }
        // a parenthesised condition, unless it's an arithmetic expression
        if self.at_kind(TokKind::LParen) {
            let save = self.i;
            let saved_diags = self.diags.len();
            self.i += 1;
            let mut inner_last = last.clone();
            if let Ok(c) = self.cond_or(&mut inner_last) {
                if self.at_kind(TokKind::RParen) {
                    self.i += 1;
                    let t = self.peek();
                    let arith = t.kind == TokKind::Op && !t.is_op("&");
                    let rel = self.at_relop()
                        || self.at("IS")
                        || self.at_any(&["NUMERIC", "ALPHABETIC", "POSITIVE", "NEGATIVE"]);
                    if !arith && !rel {
                        *last = inner_last;
                        return Ok(c);
                    }
                }
            }
            self.i = save;
            self.diags.truncate(saved_diags);
        }
        let e = self.expr()?;
        let save_after_expr = self.i;
        self.eat("IS");
        let not = self.eat("NOT");
        if self.at_relop() {
            let mut op = self.relop()?;
            if not {
                op = op.negate();
            }
            let right = self.expr()?;
            *last = Some((e.clone(), op));
            return Ok(Cond::Relation { left: e, op, right });
        }
        let class = match self.peek().up.as_str() {
            "NUMERIC" => Some(ClassTest::Numeric),
            "ALPHABETIC" => Some(ClassTest::Alphabetic),
            "ALPHABETIC-LOWER" => Some(ClassTest::AlphabeticLower),
            "ALPHABETIC-UPPER" => Some(ClassTest::AlphabeticUpper),
            w if self.peek().kind == TokKind::Word && self.class_names.contains(w) => {
                Some(ClassTest::Named { name: w.to_string() })
            }
            _ => None,
        };
        if let Some(class) = class {
            self.i += 1;
            return Ok(Cond::Class { operand: e, class, not });
        }
        let sign = match self.peek().up.as_str() {
            "POSITIVE" => Some(SignTest::Positive),
            "NEGATIVE" => Some(SignTest::Negative),
            "ZERO" | "ZEROS" | "ZEROES" => Some(SignTest::Zero),
            _ => None,
        };
        if let Some(sign) = sign {
            self.i += 1;
            return Ok(Cond::Sign { operand: e, sign, not });
        }
        if self.eat("OMITTED") {
            if let Expr::Operand {
                operand: Operand::Ident { ident },
            } = e
            {
                return Ok(Cond::Omitted { ident, not });
            }
            return Err(Diagnostic::error(pos, "cobfront: OMITTED test needs a data name"));
        }
        if not {
            return self.err(format!(
                "cobfront: expected a relation or class after NOT, found {}",
                self.found()
            ));
        }
        self.i = save_after_expr;
        // a lone operand: a condition name, or the object of an abbreviated relation
        if let Expr::Operand {
            operand: Operand::Ident { ident },
        } = &e
        {
            if ident.refmod.is_none() && self.cond_names.contains(&ident.name) {
                return Ok(Cond::Name { ident: ident.clone() });
            }
        }
        if let Some((subj, op)) = last.clone() {
            return Ok(Cond::Relation {
                left: subj,
                op,
                right: e,
            });
        }
        if let Expr::Operand {
            operand: Operand::Ident { ident },
        } = e
        {
            // a condition name we can't see the definition of (an unresolved copybook?)
            return Ok(Cond::Name { ident });
        }
        Err(Diagnostic::error(pos, "cobfront: expected a condition"))
    }

    /// EVALUATE subject: a condition if it is one, else an expression.
    fn cond_or_expr(&mut self) -> PResult<EvalSubject> {
        let save = self.i;
        let saved = self.diags.len();
        if let Ok(e) = self.expr() {
            let continues = self.at_relop()
                || self.at_any(&[
                    "IS",
                    "NOT",
                    "AND",
                    "OR",
                    "NUMERIC",
                    "ALPHABETIC",
                    "ALPHABETIC-LOWER",
                    "ALPHABETIC-UPPER",
                    "POSITIVE",
                    "NEGATIVE",
                    "OMITTED",
                ])
                || (self.peek().kind == TokKind::Word && self.class_names.contains(&self.peek().up));
            if !continues {
                if let Expr::Operand {
                    operand: Operand::Ident { ident },
                } = &e
                {
                    if ident.refmod.is_none() && self.cond_names.contains(&ident.name) {
                        return Ok(EvalSubject::Cond {
                            cond: Cond::Name { ident: ident.clone() },
                        });
                    }
                }
                return Ok(EvalSubject::Expr { expr: e });
            }
        }
        self.i = save;
        self.diags.truncate(saved);
        Ok(EvalSubject::Cond { cond: self.cond()? })
    }

    // ------------------------------------------------------------ statements

    fn targets(&mut self) -> PResult<Vec<Target>> {
        let mut v = vec![];
        while self.is_ident_start() {
            let ident = self.ident()?;
            let rounded = self.rounded();
            v.push(Target { ident, rounded });
        }
        Ok(v)
    }

    fn rounded(&mut self) -> Option<Rounded> {
        if !self.eat("ROUNDED") {
            return None;
        }
        let mut mode = None;
        if self.at("MODE") {
            self.i += 1;
            self.eat("IS");
            mode = Some(self.peek().up.clone());
            self.i += 1;
        }
        Some(Rounded { mode })
    }

    fn s_accept(&mut self) -> PResult<Stmt> {
        let target = self.ident()?;
        let mut from = None;
        if self.eat("FROM") {
            let mut words = vec![self.peek().up.clone()];
            let first = words[0].clone();
            self.i += 1;
            match first.as_str() {
                "DATE" => {
                    if self.eat("YYYYMMDD") {
                        words.push("YYYYMMDD".into());
                    }
                }
                "DAY" => {
                    if self.eat("YYYYDDD") {
                        words.push("YYYYDDD".into());
                    }
                }
                "ENVIRONMENT" | "ENVIRONMENT-VALUE" | "ARGUMENT-VALUE" | "ARGUMENT-NUMBER" | "COMMAND-LINE" => {
                    if self.at_kind(TokKind::Literal) || self.is_ident_start() {
                        words.push(self.peek().text.clone());
                        self.i += 1;
                    }
                }
                "EXCEPTION" => {
                    self.expect("STATUS")?;
                    words.push("STATUS".into());
                }
                _ => {}
            }
            from = Some(words);
        }
        if self.at("AT") && !self.at_k(1, "END")
            || self.at("LINE")
            || self.at("COL")
            || self.at("COLUMN")
            || self.at("WITH")
        {
            return self.err("cobfront: screen ACCEPT (AT/LINE/COL/WITH) is not supported yet (ROADMAP: screen I/O)");
        }
        let handlers = self.handlers(&[HandlerKind::Exception], "END-ACCEPT")?;
        Ok(Stmt::Accept { target, from, handlers })
    }

    fn s_display(&mut self) -> PResult<Stmt> {
        let mut items = vec![];
        while self.is_operand_start() {
            items.push(self.operand()?);
        }
        let mut upon = None;
        let mut no_advancing = false;
        loop {
            if self.eat("UPON") {
                upon = Some(self.peek().up.clone());
                self.i += 1;
            } else if self.at("WITH") && self.at_k(1, "NO") || self.at("NO") {
                self.eat("WITH");
                self.expect("NO")?;
                self.expect("ADVANCING")?;
                no_advancing = true;
            } else {
                break;
            }
        }
        if self.at("AT") && !self.at_k(1, "END")
            || self.at("LINE")
            || self.at("COL")
            || self.at("COLUMN")
            || self.at("WITH")
        {
            return self.err("cobfront: screen DISPLAY (AT/LINE/COL/WITH) is not supported yet (ROADMAP: screen I/O)");
        }
        let handlers = self.handlers(&[HandlerKind::Exception], "END-DISPLAY")?;
        Ok(Stmt::Display {
            items,
            upon,
            no_advancing,
            handlers,
        })
    }

    fn s_move(&mut self) -> PResult<Stmt> {
        let corresponding = self.eat("CORRESPONDING") || self.eat("CORR");
        let from = self.operand()?;
        self.expect("TO")?;
        let mut to = vec![];
        while self.is_ident_start() {
            to.push(self.ident()?);
        }
        if to.is_empty() {
            return self.err("cobfront: MOVE needs a receiving item");
        }
        Ok(Stmt::Move {
            corresponding,
            from,
            to,
        })
    }

    fn s_add_sub(&mut self, add: bool) -> PResult<Stmt> {
        let corresponding = self.eat("CORRESPONDING") || self.eat("CORR");
        let mut operands = vec![];
        while self.is_operand_start() {
            operands.push(self.operand()?);
        }
        let kw = if add { "TO" } else { "FROM" };
        let mut to = vec![];
        let mut giving = vec![];
        if self.eat(kw) {
            to = self.targets()?;
            if self.at_kind(TokKind::Literal) || self.at_kind(TokKind::Number) {
                // ADD A TO 5 GIVING B: a literal TO/FROM operand
                return self.err(format!(
                    "cobfront: a literal after {} is only valid with GIVING; use ADD A 5 GIVING B",
                    kw
                ));
            }
        } else if add && !self.at("GIVING") {
            return self.err(format!("cobfront: expected TO or GIVING, found {}", self.found()));
        } else if !add && !(self.ext.subtract_without_from && self.at("GIVING")) {
            return self.err(format!("cobfront: expected FROM, found {}", self.found()));
        }
        if self.eat("GIVING") {
            giving = self.targets()?;
        }
        let end = if add { "END-ADD" } else { "END-SUBTRACT" };
        let handlers = self.handlers(&[HandlerKind::SizeError], end)?;
        if add {
            Ok(Stmt::Add {
                corresponding,
                operands,
                to,
                giving,
                handlers,
            })
        } else {
            Ok(Stmt::Subtract {
                corresponding,
                operands,
                from: to,
                giving,
                handlers,
            })
        }
    }

    fn s_multiply(&mut self) -> PResult<Stmt> {
        let operand = self.operand()?;
        let into = self.ext.multiply_into_giving && self.eat("INTO");
        if !into {
            self.expect("BY")?;
        }
        let save = self.i;
        let second = self.operand()?;
        if into && !self.at("GIVING") {
            return self.err("cobfront: MULTIPLY ... INTO needs GIVING");
        }
        if self.at("GIVING") {
            self.i += 1;
            let giving = self.targets()?;
            let handlers = self.handlers(&[HandlerKind::SizeError], "END-MULTIPLY")?;
            return Ok(Stmt::Multiply {
                operand,
                by: vec![],
                by_operand: Some(second),
                giving,
                handlers,
            });
        }
        self.i = save;
        let by = self.targets()?;
        if by.is_empty() {
            return self.err("cobfront: MULTIPLY ... BY needs a data item (or GIVING)");
        }
        let handlers = self.handlers(&[HandlerKind::SizeError], "END-MULTIPLY")?;
        Ok(Stmt::Multiply {
            operand,
            by,
            by_operand: None,
            giving: vec![],
            handlers,
        })
    }

    fn s_divide(&mut self) -> PResult<Stmt> {
        let operand = self.operand()?;
        let into = if self.eat("INTO") {
            true
        } else if self.eat("BY") {
            false
        } else {
            return self.err(format!("cobfront: expected INTO or BY, found {}", self.found()));
        };
        let save = self.i;
        let second = self.operand()?;
        if self.at("GIVING") {
            self.i += 1;
            let giving = self.targets()?;
            let remainder = if self.eat("REMAINDER") {
                Some(self.ident()?)
            } else {
                None
            };
            let handlers = self.handlers(&[HandlerKind::SizeError], "END-DIVIDE")?;
            return Ok(Stmt::Divide {
                operand,
                into,
                targets: vec![],
                other: Some(second),
                giving,
                remainder,
                handlers,
            });
        }
        if !into {
            return self.err("cobfront: DIVIDE ... BY needs GIVING");
        }
        self.i = save;
        let targets = self.targets()?;
        let handlers = self.handlers(&[HandlerKind::SizeError], "END-DIVIDE")?;
        Ok(Stmt::Divide {
            operand,
            into,
            targets,
            other: None,
            giving: vec![],
            remainder: None,
            handlers,
        })
    }

    fn s_compute(&mut self) -> PResult<Stmt> {
        let targets = self.targets()?;
        if targets.is_empty() {
            return self.err("cobfront: COMPUTE needs a receiving item");
        }
        if !(self.peek().is_op("=") || self.eat("EQUAL")) {
            return self.err(format!("cobfront: expected = in COMPUTE, found {}", self.found()));
        }
        if self.peek().is_op("=") {
            self.i += 1;
        }
        let expr = self.expr()?;
        let mut targets = targets;
        if self.ext.compute_trailing_rounded && self.at("ROUNDED") {
            let r = self.rounded();
            for t in targets.iter_mut() {
                if t.rounded.is_none() {
                    t.rounded = r.clone();
                }
            }
        }
        let handlers = self.handlers(&[HandlerKind::SizeError], "END-COMPUTE")?;
        Ok(Stmt::Compute {
            targets,
            expr,
            handlers,
        })
    }

    fn s_initialize(&mut self) -> PResult<Stmt> {
        const CATS: &[&str] = &[
            "ALPHABETIC",
            "ALPHANUMERIC",
            "NUMERIC",
            "ALPHANUMERIC-EDITED",
            "NUMERIC-EDITED",
            "NATIONAL",
            "NATIONAL-EDITED",
        ];
        let mut targets = vec![];
        while self.is_ident_start() {
            targets.push(self.ident()?);
        }
        let mut with_filler = false;
        let mut to_value = None;
        let mut replacing = vec![];
        let mut to_default = false;
        if self.at("WITH") && self.at_k(1, "FILLER") || self.at("FILLER") {
            self.eat("WITH");
            self.i += 1;
            with_filler = true;
        }
        if (self.at("ALL") || self.at_any(CATS)) && self.at_k(1, "TO") {
            to_value = Some(self.peek().up.clone());
            self.i += 2;
            self.expect("VALUE")?;
        }
        self.eat("THEN");
        if self.eat("REPLACING") {
            while let Some(c) = self.eat_any(CATS) {
                self.eat("DATA");
                self.expect("BY")?;
                replacing.push(InitReplacing {
                    category: c,
                    value: self.operand()?,
                });
            }
        }
        self.eat("THEN");
        if self.at("TO") && self.at_k(1, "DEFAULT") {
            self.i += 2;
            to_default = true;
        }
        Ok(Stmt::Initialize {
            targets,
            with_filler,
            to_value,
            replacing,
            to_default,
        })
    }

    fn branch(&mut self) -> PResult<Branch> {
        if self.at("NEXT") && self.at_k(1, "SENTENCE") {
            self.i += 2;
            return Ok(Branch::NextSentence);
        }
        Ok(Branch::Statements { body: self.stmt_list() })
    }

    fn s_if(&mut self) -> PResult<Stmt> {
        let cond = self.cond()?;
        self.eat("THEN");
        let then = self.branch()?;
        let otherwise = if self.eat("ELSE") { Some(self.branch()?) } else { None };
        self.eat("END-IF");
        Ok(Stmt::If { cond, then, otherwise })
    }

    fn s_evaluate(&mut self) -> PResult<Stmt> {
        let mut subjects = vec![];
        loop {
            let s = if self.at("TRUE") && !self.peek_at(1).is_op("=") {
                self.i += 1;
                EvalSubject::True
            } else if self.at("FALSE") {
                self.i += 1;
                EvalSubject::False
            } else {
                self.cond_or_expr()?
            };
            subjects.push(s);
            if !self.eat("ALSO") {
                break;
            }
        }
        let mut whens = vec![];
        let mut other = None;
        let mut pending: Vec<Vec<EvalObject>> = vec![];
        while self.at("WHEN") {
            self.i += 1;
            if self.eat("OTHER") {
                other = Some(self.stmt_list());
                break;
            }
            let mut objs = vec![];
            for (k, subj) in subjects.iter().enumerate() {
                if k > 0 {
                    self.expect("ALSO")?;
                }
                objs.push(self.eval_object(subj)?);
            }
            pending.push(objs);
            // extension: WHEN 20, 30 (and WHEN 20 ALSO 30 with one subject) are alternatives
            while self.ext.when_alternatives
                && subjects.len() == 1
                && (self.at("ALSO") || self.is_operand_start() && !self.at_verb())
            {
                self.eat("ALSO");
                let o = self.eval_object(&subjects[0])?;
                pending.push(vec![o]);
            }
            if self.at("WHEN") {
                continue;
            }
            let body = self.stmt_list();
            whens.push(WhenClause {
                conditions: std::mem::take(&mut pending),
                body,
            });
        }
        if !pending.is_empty() {
            whens.push(WhenClause {
                conditions: pending,
                body: vec![],
            });
        }
        self.eat("END-EVALUATE");
        Ok(Stmt::Evaluate { subjects, whens, other })
    }

    fn eval_object(&mut self, subj: &EvalSubject) -> PResult<EvalObject> {
        if self.eat("ANY") {
            return Ok(EvalObject::Any);
        }
        if self.at("TRUE") {
            self.i += 1;
            return Ok(EvalObject::True);
        }
        if self.at("FALSE") {
            self.i += 1;
            return Ok(EvalObject::False);
        }
        match subj {
            EvalSubject::True | EvalSubject::False => Ok(EvalObject::Cond { cond: self.cond()? }),
            EvalSubject::Cond { .. } => self.err("cobfront: a condition subject takes TRUE, FALSE or ANY"),
            EvalSubject::Expr { .. } => {
                let not = self.eat("NOT");
                let from = self.expr()?;
                // extension: WHEN 6 IS GREATER THAN 5, a condition of its own
                if self.ext.when_condition
                    && !not
                    && (self.at("IS") && self.peek_at(1).kind != TokKind::Literal || self.at_relop())
                {
                    let save = self.i;
                    self.eat("IS");
                    let neg = self.eat("NOT");
                    if self.at_relop() {
                        let op = self.relop()?;
                        let op = if neg { op.negate() } else { op };
                        let right = self.expr()?;
                        return Ok(EvalObject::Cond {
                            cond: Cond::Relation { left: from, op, right },
                        });
                    }
                    self.i = save;
                }
                let thru = if self.eat("THRU") || self.eat("THROUGH") {
                    Some(self.expr()?)
                } else {
                    None
                };
                Ok(EvalObject::Value { not, from, thru })
            }
        }
    }

    fn s_perform(&mut self) -> PResult<Stmt> {
        let mut target = None;
        let is_proc = {
            let t = self.peek();
            let wordish = (t.kind == TokKind::Word && !self.is_reserved(&t.up) && !VERBS.contains(&t.up.as_str()))
                || t.kind == TokKind::Number;
            let k1 = self.peek_at(1);
            wordish
                && !t.is_word("FOREVER")
                && !k1.is_word("TIMES")
                && !(t.kind == TokKind::Word
                    && (k1.kind == TokKind::LParen || k1.is_word("OF") || k1.is_word("IN"))
                    && self.ident_then_times())
        };
        if is_proc {
            let from = self.proc_name()?;
            let thru = if self.eat("THRU") || self.eat("THROUGH") {
                Some(self.proc_name()?)
            } else {
                None
            };
            target = Some(PerformTarget { from, thru });
        }
        let kind = self.perform_kind()?;
        let body = if target.is_none() {
            let b = self.stmt_list();
            self.expect("END-PERFORM")?;
            Some(b)
        } else {
            None
        };
        Ok(Stmt::Perform { target, kind, body })
    }

    /// `PERFORM TBL(I) TIMES`: an identifier followed by TIMES.
    fn ident_then_times(&mut self) -> bool {
        let save = self.i;
        let saved = self.diags.len();
        let ok = self.ident().is_ok() && self.at("TIMES");
        self.i = save;
        self.diags.truncate(saved);
        ok
    }

    fn perform_kind(&mut self) -> PResult<PerformKind> {
        if self.eat("FOREVER") {
            return Ok(PerformKind::Forever);
        }
        let mut test_after = false;
        if self.at("WITH") || self.at("TEST") {
            self.eat("WITH");
            self.expect("TEST")?;
            test_after = match self.eat_any(&["BEFORE", "AFTER"]).as_deref() {
                Some("AFTER") => true,
                Some(_) => false,
                None => return self.err("cobfront: WITH TEST needs BEFORE or AFTER"),
            };
        }
        if self.eat("UNTIL") {
            if self.eat("EXIT") {
                return Ok(PerformKind::Forever);
            }
            let cond = self.cond()?;
            let test_after = self.trailing_test(test_after)?;
            return Ok(PerformKind::Until { test_after, cond });
        }
        if self.eat("VARYING") {
            let mut clauses = vec![];
            loop {
                let var = self.ident()?;
                self.expect("FROM")?;
                let from = self.expr()?;
                self.expect("BY")?;
                let by = self.expr()?;
                self.expect("UNTIL")?;
                let until = self.cond()?;
                clauses.push(VaryingClause { var, from, by, until });
                if !self.eat("AFTER") {
                    break;
                }
            }
            let test_after = self.trailing_test(test_after)?;
            return Ok(PerformKind::Varying { test_after, clauses });
        }
        if self.is_operand_start() && !self.at_verb() {
            let save = self.i;
            let count = self.operand()?;
            if self.eat("TIMES") {
                return Ok(PerformKind::Times { count });
            }
            self.i = save;
        }
        if test_after {
            return self.err("cobfront: WITH TEST needs UNTIL or VARYING");
        }
        Ok(PerformKind::Once)
    }

    /// Extension: `WITH TEST AFTER|BEFORE` after the loop condition.
    fn trailing_test(&mut self, test_after: bool) -> PResult<bool> {
        if self.ext.test_after_last && (self.at("WITH") && self.at_k(1, "TEST") || self.at("TEST")) {
            self.eat("WITH");
            self.i += 1;
            return match self.eat_any(&["BEFORE", "AFTER"]).as_deref() {
                Some("AFTER") => Ok(true),
                Some(_) => Ok(false),
                None => self.err("cobfront: WITH TEST needs BEFORE or AFTER"),
            };
        }
        Ok(test_after)
    }

    fn s_goto(&mut self) -> PResult<Stmt> {
        self.eat("TO");
        let mut targets = vec![];
        while matches!(self.peek().kind, TokKind::Word | TokKind::Number)
            && !self.at("DEPENDING")
            && !self.at_boundary()
        {
            // extension: `GO TO A` then a paragraph header `B.` (several names need DEPENDING)
            if !targets.is_empty() && self.ext.paragraph_ends_sentence && self.peek_at(1).kind == TokKind::Period {
                break;
            }
            targets.push(self.proc_name()?);
        }
        let depending = if self.eat("DEPENDING") {
            self.eat("ON");
            Some(self.ident()?)
        } else {
            None
        };
        Ok(Stmt::GoTo { targets, depending })
    }

    fn s_alter(&mut self) -> PResult<Stmt> {
        let mut pairs = vec![];
        loop {
            let a = self.proc_name()?;
            self.expect("TO")?;
            if self.eat("PROCEED") {
                self.expect("TO")?;
            }
            let b = self.proc_name()?;
            pairs.push((a, b));
            if !matches!(self.peek().kind, TokKind::Word | TokKind::Number) || self.at_boundary() {
                break;
            }
        }
        Ok(Stmt::Alter { pairs })
    }

    fn s_call(&mut self) -> PResult<Stmt> {
        let program = self.operand()?;
        let mut using = vec![];
        if self.eat("USING") {
            let mut mode = PassMode::Reference;
            loop {
                if self.eat("BY") {
                    continue;
                }
                if self.eat("REFERENCE") {
                    mode = PassMode::Reference;
                    continue;
                }
                if self.eat("CONTENT") {
                    mode = PassMode::Content;
                    continue;
                }
                if self.eat("VALUE") {
                    mode = PassMode::Value;
                    continue;
                }
                if self.eat("OMITTED") {
                    using.push(CallArg { mode, value: None });
                    continue;
                }
                if self.is_operand_start() {
                    using.push(CallArg {
                        mode,
                        value: Some(self.operand()?),
                    });
                    continue;
                }
                break;
            }
        }
        let returning = if self.eat("RETURNING") || self.eat("GIVING") {
            Some(self.ident()?)
        } else {
            None
        };
        let handlers = self.handlers(&[HandlerKind::Overflow, HandlerKind::Exception], "END-CALL")?;
        Ok(Stmt::Call {
            program,
            using,
            returning,
            handlers,
        })
    }

    fn s_stop(&mut self) -> PResult<Stmt> {
        if self.eat("RUN") {
            let mut returning = None;
            if self.eat("RETURNING") || self.eat("GIVING") {
                returning = Some(self.operand()?);
            } else if self.at("WITH") {
                self.i += 1;
                let kind = self.eat_any(&["ERROR", "NORMAL"]);
                self.expect("STATUS")?;
                if self.is_operand_start() {
                    returning = Some(self.operand()?);
                } else if kind.as_deref() == Some("ERROR") {
                    returning = Some(Operand::Literal {
                        lit: Literal {
                            text: "1".into(),
                            kind: LitKind::Numeric,
                            value: "1".into(),
                        },
                    });
                }
            }
            return Ok(Stmt::Stop {
                kind: StopKind::Run { returning },
            });
        }
        if self.at_kind(TokKind::Literal) || self.at_kind(TokKind::Number) {
            return Ok(Stmt::Stop {
                kind: StopKind::Literal { value: self.operand()? },
            });
        }
        self.err(format!(
            "cobfront: expected RUN or a literal after STOP, found {}",
            self.found()
        ))
    }

    fn s_exit(&mut self) -> PResult<Stmt> {
        let kind = if self.eat("PROGRAM") {
            let returning = if self.eat("RETURNING") || self.eat("GIVING") {
                Some(self.operand()?)
            } else {
                None
            };
            ExitKind::Program { returning }
        } else if self.eat("PERFORM") {
            ExitKind::Perform {
                cycle: self.eat("CYCLE"),
            }
        } else if self.eat("PARAGRAPH") {
            ExitKind::Paragraph
        } else if self.eat("SECTION") {
            ExitKind::Section
        } else if self.eat("FUNCTION") {
            ExitKind::Function
        } else {
            ExitKind::Plain
        };
        Ok(Stmt::Exit { kind })
    }

    fn s_string(&mut self) -> PResult<Stmt> {
        let mut sources = vec![];
        loop {
            let mut items = vec![];
            while self.is_operand_start() {
                items.push(self.operand()?);
            }
            if items.is_empty() {
                break;
            }
            let delimiter = if self.eat("DELIMITED") {
                self.eat("BY");
                if self.eat("SIZE") {
                    None
                } else {
                    Some(self.operand()?)
                }
            } else {
                None
            };
            sources.push(StringSource { items, delimiter });
        }
        self.expect("INTO")?;
        let into = self.ident()?;
        let mut pointer = None;
        if self.at("WITH") || self.at("POINTER") {
            self.eat("WITH");
            self.expect("POINTER")?;
            pointer = Some(self.ident()?);
        }
        let handlers = self.handlers(&[HandlerKind::Overflow], "END-STRING")?;
        Ok(Stmt::String {
            sources,
            into,
            pointer,
            handlers,
        })
    }

    fn s_unstring(&mut self) -> PResult<Stmt> {
        // a data item, or (GnuCOBOL) a literal or function result
        let source = self.operand()?;
        let mut delimiters = vec![];
        if self.eat("DELIMITED") {
            self.eat("BY");
            loop {
                let all = self.eat("ALL");
                if !all && self.ext.unstring_by_size && self.at("SIZE") {
                    self.i += 1;
                    delimiters.push(UnstringDelim { all, value: None });
                } else {
                    delimiters.push(UnstringDelim {
                        all,
                        value: Some(self.operand()?),
                    });
                }
                if !self.eat("OR") {
                    break;
                }
            }
        }
        self.expect("INTO")?;
        let mut into = vec![];
        while self.is_ident_start() {
            let target = self.ident()?;
            let mut delimiter_in = None;
            let mut count_in = None;
            if self.eat("DELIMITER") {
                self.eat("IN");
                delimiter_in = Some(self.ident()?);
            }
            if self.eat("COUNT") {
                self.eat("IN");
                count_in = Some(self.ident()?);
            }
            into.push(UnstringTarget {
                target,
                delimiter_in,
                count_in,
            });
        }
        let mut counts = vec![];
        if self.ext.unstring_counts && self.at("COUNTS") {
            self.i += 1;
            self.eat("IN");
            while self.is_ident_start() {
                counts.push(self.ident()?);
            }
        }
        let mut pointer = None;
        let mut tallying = None;
        loop {
            if self.at("WITH") || self.at("POINTER") {
                self.eat("WITH");
                self.expect("POINTER")?;
                pointer = Some(self.ident()?);
            } else if self.eat("TALLYING") {
                self.eat("IN");
                tallying = Some(self.ident()?);
            } else {
                break;
            }
        }
        let handlers = self.handlers(&[HandlerKind::Overflow], "END-UNSTRING")?;
        Ok(Stmt::Unstring {
            source,
            delimiters,
            into,
            pointer,
            tallying,
            counts,
            handlers,
        })
    }

    fn bounds(&mut self) -> PResult<Vec<BeforeAfter>> {
        let mut v = vec![];
        while self.at("BEFORE") || self.at("AFTER") {
            let after = self.at("AFTER");
            self.i += 1;
            self.eat("INITIAL");
            v.push(BeforeAfter {
                after,
                value: self.operand()?,
            });
        }
        Ok(v)
    }

    /// Is the next thing `identifier FOR` (a new TALLYING counter)?
    fn at_counter(&mut self) -> bool {
        if !self.is_ident_start() {
            return false;
        }
        let save = self.i;
        let saved = self.diags.len();
        let ok = self.ident().is_ok() && self.at("FOR");
        self.i = save;
        self.diags.truncate(saved);
        ok
    }

    fn s_inspect(&mut self) -> PResult<Stmt> {
        // a data item, or (GnuCOBOL) a function result to TALLY in
        let target = if self.at("FUNCTION") {
            self.operand()?
        } else {
            Operand::Ident { ident: self.ident()? }
        };
        let mut tallying = vec![];
        let mut replacing = vec![];
        let mut converting = None;
        if self.eat("TALLYING") {
            while self.at_counter() {
                let counter = self.ident()?;
                self.expect("FOR")?;
                let mut items = vec![];
                loop {
                    if self.eat("CHARACTERS") {
                        items.push(TallyItem {
                            mode: InspectMode::Characters,
                            value: None,
                            bounds: self.bounds()?,
                        });
                    } else if let Some(m) = self.eat_any(&["ALL", "LEADING", "TRAILING"]) {
                        let mode = match m.as_str() {
                            "ALL" => InspectMode::All,
                            "LEADING" => InspectMode::Leading,
                            _ => InspectMode::Trailing,
                        };
                        loop {
                            let value = Some(self.operand()?);
                            items.push(TallyItem {
                                mode,
                                value,
                                bounds: self.bounds()?,
                            });
                            if !self.is_operand_start()
                                || self.at_counter()
                                || self.at_any(&["ALL", "LEADING", "TRAILING", "CHARACTERS"])
                            {
                                break;
                            }
                        }
                    } else {
                        break;
                    }
                }
                if items.is_empty() {
                    return self.err("cobfront: TALLYING ... FOR needs CHARACTERS, ALL, LEADING or TRAILING");
                }
                tallying.push(TallyFor { counter, items });
            }
        }
        if self.eat("REPLACING") {
            loop {
                if self.eat("CHARACTERS") {
                    self.expect("BY")?;
                    let to = self.operand()?;
                    replacing.push(ReplaceItem {
                        mode: InspectMode::Characters,
                        from: None,
                        to,
                        bounds: self.bounds()?,
                    });
                } else if let Some(m) = self.eat_any(&["ALL", "LEADING", "FIRST", "TRAILING"]) {
                    let mode = match m.as_str() {
                        "ALL" => InspectMode::All,
                        "LEADING" => InspectMode::Leading,
                        "FIRST" => InspectMode::First,
                        _ => InspectMode::Trailing,
                    };
                    loop {
                        let from = Some(self.operand()?);
                        self.expect("BY")?;
                        let to = self.operand()?;
                        replacing.push(ReplaceItem {
                            mode,
                            from,
                            to,
                            bounds: self.bounds()?,
                        });
                        if !self.is_operand_start()
                            || self.at_any(&["ALL", "LEADING", "FIRST", "TRAILING", "CHARACTERS"])
                        {
                            break;
                        }
                    }
                } else {
                    break;
                }
            }
            if replacing.is_empty() {
                return self.err("cobfront: REPLACING needs CHARACTERS, ALL, LEADING, FIRST or TRAILING");
            }
        }
        if self.eat("CONVERTING") {
            let from = self.operand()?;
            self.expect("TO")?;
            let to = self.operand()?;
            converting = Some(Converting {
                from,
                to,
                bounds: self.bounds()?,
            });
        }
        if tallying.is_empty() && replacing.is_empty() && converting.is_none() {
            return self.err("cobfront: INSPECT needs TALLYING, REPLACING or CONVERTING");
        }
        Ok(Stmt::Inspect {
            target,
            tallying,
            replacing,
            converting,
        })
    }

    fn s_set(&mut self) -> PResult<Stmt> {
        let mut targets = vec![];
        loop {
            if self.at("ADDRESS") && self.at_k(1, "OF") {
                self.i += 2;
                targets.push(Operand::AddressOf { ident: self.ident()? });
            } else if self.is_ident_start() {
                targets.push(Operand::Ident { ident: self.ident()? });
            } else {
                break;
            }
        }
        if targets.is_empty() {
            return self.err(format!("cobfront: SET needs a target, found {}", self.found()));
        }
        let action = if self.eat("TO") {
            if self.eat("TRUE") {
                SetAction::ToTrue
            } else if self.eat("FALSE") {
                SetAction::ToFalse
            } else if self.eat("ON") {
                SetAction::ToOn
            } else if self.eat("OFF") {
                SetAction::ToOff
            } else if self.at("NULL") || self.at("NULLS") {
                self.i += 1;
                SetAction::ToNull
            } else if self.eat("ENTRY") {
                SetAction::ToEntry { value: self.operand()? }
            } else if self.at("ADDRESS") && self.at_k(1, "OF") {
                self.i += 2;
                SetAction::ToAddressOf { ident: self.ident()? }
            } else {
                SetAction::To { value: self.operand()? }
            }
        } else if self.eat("UP") {
            self.expect("BY")?;
            SetAction::UpBy { value: self.operand()? }
        } else if self.eat("DOWN") {
            self.expect("BY")?;
            SetAction::DownBy { value: self.operand()? }
        } else {
            return self.err(format!(
                "cobfront: expected TO, UP or DOWN in SET, found {}",
                self.found()
            ));
        };
        Ok(Stmt::Set { targets, action })
    }

    fn s_search(&mut self) -> PResult<Stmt> {
        let all = self.eat("ALL");
        let table = self.ident()?;
        let varying = if self.eat("VARYING") { Some(self.ident()?) } else { None };
        let at_at_end = |p: &Parser| p.at("AT") && p.at_k(1, "END") || p.at("END") && !p.at_k(1, "PROGRAM");
        let mut at_end = None;
        if at_at_end(self) {
            self.eat("AT");
            self.i += 1;
            at_end = Some(self.at_end_body());
        }
        let mut whens = vec![];
        // extension: SEARCH T WHERE cond statements (or KEY IS cond)
        if self.ext.search_where && (self.at("WHERE") || self.at("KEY") && self.at_k(1, "IS")) {
            if !self.eat("WHERE") {
                self.i += 2;
            }
            let cond = self.cond()?;
            let body = self.stmt_list();
            whens.push(SearchWhen { cond, body: Some(body) });
        }
        while self.eat("WHEN") {
            let cond = self.cond()?;
            let body = match self.branch()? {
                Branch::NextSentence => None,
                Branch::Statements { body } => Some(body),
            };
            whens.push(SearchWhen { cond, body });
        }
        // extension: AT END after the WHENs
        if at_end.is_none() && (self.ext.search_lenient || self.ext.search_where) && at_at_end(self) {
            self.eat("AT");
            self.i += 1;
            at_end = Some(self.at_end_body());
        }
        if whens.is_empty() {
            return self.err("cobfront: SEARCH needs a WHEN");
        }
        self.eat("END-SEARCH");
        Ok(Stmt::Search {
            all,
            table,
            varying,
            at_end,
            whens,
        })
    }

    fn file_names(&mut self) -> Vec<String> {
        let mut v = vec![];
        while self.is_ident_start() {
            v.push(self.peek().up.clone());
            self.i += 1;
        }
        v
    }

    fn s_open(&mut self) -> PResult<Stmt> {
        let mut entries = vec![];
        loop {
            let mode = if self.eat("INPUT") {
                OpenMode::Input
            } else if self.eat("OUTPUT") {
                OpenMode::Output
            } else if self.eat("I-O") {
                OpenMode::InputOutput
            } else if self.eat("EXTEND") {
                OpenMode::Extend
            } else {
                break;
            };
            if self.at("SHARING") || (self.at("WITH") && self.at_k(1, "LOCK")) {
                return self.err("cobfront: OPEN SHARING/WITH LOCK is not supported yet (ROADMAP: file locking)");
            }
            let files = self.file_names();
            if files.is_empty() {
                return self.err("cobfront: OPEN needs a file name");
            }
            entries.push(OpenEntry { mode, files });
        }
        if entries.is_empty() {
            return self.err(format!(
                "cobfront: expected INPUT, OUTPUT, I-O or EXTEND, found {}",
                self.found()
            ));
        }
        Ok(Stmt::Open { entries })
    }

    fn s_close(&mut self) -> PResult<Stmt> {
        let mut files = vec![];
        while self.is_ident_start() {
            files.push(self.peek().up.clone());
            self.i += 1;
            // REEL/UNIT/WITH LOCK/WITH NO REWIND/FOR REMOVAL: no effect on disk files
            loop {
                if self.eat_any(&["REEL", "UNIT"]).is_some() {
                    self.eat("FOR");
                    self.eat("REMOVAL");
                } else if self.at("WITH") && (self.at_k(1, "LOCK") || self.at_k(1, "NO")) {
                    self.i += 2;
                    self.eat("REWIND");
                } else if self.eat("LOCK") {
                } else {
                    break;
                }
            }
        }
        Ok(Stmt::Close { files })
    }

    fn s_read(&mut self) -> PResult<Stmt> {
        let file = self.name_word()?;
        let next = self.eat("NEXT");
        let previous = self.eat("PREVIOUS");
        self.eat("RECORD");
        let into = if self.eat("INTO") { Some(self.ident()?) } else { None };
        if self.at("WITH") || self.at("LOCK") || self.at("IGNORING") {
            self.eat("WITH");
            self.eat_any(&["NO", "KEPT", "IGNORE"]);
            self.eat_any(&["LOCK", "WAIT"]);
            self.eat("IGNORING");
            self.eat("LOCK");
        }
        let key = if self.eat("KEY") {
            self.eat("IS");
            Some(self.ident()?)
        } else {
            None
        };
        let handlers = self.handlers(&[HandlerKind::AtEnd, HandlerKind::InvalidKey], "END-READ")?;
        Ok(Stmt::Read {
            file,
            next,
            previous,
            into,
            key,
            handlers,
        })
    }

    fn s_write(&mut self) -> PResult<Stmt> {
        let record = self.ident()?;
        let from = if self.eat("FROM") { Some(self.operand()?) } else { None };
        let mut advancing = None;
        if self.at("BEFORE") || self.at("AFTER") {
            let before = self.at("BEFORE");
            self.i += 1;
            self.eat("ADVANCING");
            let how = if self.eat("PAGE") {
                AdvanceHow::Page
            } else if self.peek().kind == TokKind::Word && self.mnemonics.contains(&self.peek().up) {
                let n = self.peek().up.clone();
                self.i += 1;
                AdvanceHow::Mnemonic { name: n }
            } else {
                let count = self.operand()?;
                self.eat_any(&["LINE", "LINES"]);
                AdvanceHow::Lines { count }
            };
            advancing = Some(Advancing { before, how });
        }
        let handlers = self.handlers(&[HandlerKind::InvalidKey, HandlerKind::EndOfPage], "END-WRITE")?;
        Ok(Stmt::Write {
            record,
            from,
            advancing,
            handlers,
        })
    }

    fn s_start(&mut self) -> PResult<Stmt> {
        let file = self.name_word()?;
        let mut key = None;
        if self.eat("KEY") {
            self.eat("IS");
            let not = self.eat("NOT");
            let mut op = self.relop()?;
            if not {
                op = op.negate();
            }
            key = Some((op, self.ident()?));
        }
        let handlers = self.handlers(&[HandlerKind::InvalidKey], "END-START")?;
        Ok(Stmt::Start { file, key, handlers })
    }

    fn sort_keys(&mut self) -> PResult<Vec<SortKey>> {
        let mut keys = vec![];
        loop {
            self.eat("ON");
            let asc = if self.eat("ASCENDING") {
                true
            } else if self.eat("DESCENDING") {
                false
            } else {
                break;
            };
            self.eat("KEY");
            self.eat("IS");
            let mut k = vec![];
            while self.is_ident_start() {
                k.push(self.ident()?);
            }
            keys.push(SortKey {
                ascending: asc,
                keys: k,
            });
        }
        Ok(keys)
    }

    fn collating(&mut self) -> Option<String> {
        if self.at("COLLATING") || self.at("SEQUENCE") {
            self.eat("COLLATING");
            self.eat("SEQUENCE");
            self.eat("IS");
            let n = self.peek().up.clone();
            self.i += 1;
            Some(n)
        } else {
            None
        }
    }

    fn proc_range(&mut self) -> PResult<PerformTarget> {
        self.eat("PROCEDURE");
        self.eat("IS");
        let from = self.proc_name()?;
        let thru = if self.eat("THRU") || self.eat("THROUGH") {
            Some(self.proc_name()?)
        } else {
            None
        };
        Ok(PerformTarget { from, thru })
    }

    fn sort_output(&mut self) -> PResult<SortOutput> {
        if self.eat("OUTPUT") {
            return Ok(SortOutput::Procedure {
                target: self.proc_range()?,
            });
        }
        if self.eat("GIVING") {
            return Ok(SortOutput::Giving {
                files: self.file_names(),
            });
        }
        Ok(SortOutput::None)
    }

    fn s_sort(&mut self) -> PResult<Stmt> {
        let file = self.ident()?;
        let keys = self.sort_keys()?;
        let mut duplicates = false;
        if self.at("WITH") || self.at("DUPLICATES") {
            self.eat("WITH");
            self.expect("DUPLICATES")?;
            self.eat("IN");
            self.eat("ORDER");
            duplicates = true;
        }
        let collating = self.collating();
        let input = if self.eat("INPUT") {
            SortInput::Procedure {
                target: self.proc_range()?,
            }
        } else if self.eat("USING") {
            SortInput::Using {
                files: self.file_names(),
            }
        } else {
            SortInput::None
        };
        let output = self.sort_output()?;
        Ok(Stmt::Sort {
            file,
            keys,
            duplicates,
            collating,
            input,
            output,
        })
    }

    fn s_merge(&mut self) -> PResult<Stmt> {
        let file = self.name_word()?;
        let keys = self.sort_keys()?;
        let collating = self.collating();
        self.expect("USING")?;
        let using = self.file_names();
        let output = self.sort_output()?;
        Ok(Stmt::Merge {
            file,
            keys,
            collating,
            using,
            output,
        })
    }
}

fn flush_para(sec: &mut Section, para: Paragraph) {
    if !para.name.is_empty() || !para.sentences.is_empty() {
        sec.paragraphs.push(para);
    }
}

#[cfg(test)]
mod tests {
    use crate::ast::*;
    use crate::preprocess::{MemLoader, Options};
    use crate::source::{ReadOptions, SourceFormat};

    fn parse_free(src: &str) -> crate::Parsed {
        let opts = Options {
            read: ReadOptions {
                format: Some(SourceFormat::Free),
                ..Default::default()
            },
            // these tests are about syntax: P1 and P2 needn't exist
            resolve_names: false,
            ..Default::default()
        };
        crate::parse_source(src, "t.cbl", &mut MemLoader::default(), &opts)
    }

    fn proc(body: &str, data: &str) -> Vec<Statement> {
        let src = format!(
            "IDENTIFICATION DIVISION. PROGRAM-ID. T. DATA DIVISION. WORKING-STORAGE SECTION. {}\nPROCEDURE DIVISION.\n{}\n",
            data, body
        );
        let p = parse_free(&src);
        assert!(!p.has_errors(), "{:?}", p.render_diagnostics());
        let pd = p.unit.programs[0].procedure.as_ref().unwrap();
        pd.sections[0].paragraphs[0]
            .sentences
            .iter()
            .flat_map(|s| s.statements.clone())
            .collect()
    }

    fn cond_of(s: &Statement) -> String {
        match &s.stmt {
            Stmt::If { cond, .. } => crate::printer::cond(cond),
            other => panic!("not an IF: {:?}", other),
        }
    }

    #[test]
    fn abbreviated_relations_expand() {
        let d = "01 A PIC 9. 01 B PIC 9. 01 C PIC 9.";
        let s = proc("IF A = 1 OR 2 OR > B DISPLAY 'Y'.", d);
        assert_eq!(cond_of(&s[0]), "(((A = 1) OR (A = 2)) OR (A > B))");
        let s = proc("IF A NOT = B AND C CONTINUE.", d);
        assert_eq!(cond_of(&s[0]), "((A <> B) AND (A <> C))");
        let s = proc("IF A > B AND NOT < C CONTINUE.", d);
        assert_eq!(cond_of(&s[0]), "((A > B) AND (A >= C))");
    }

    #[test]
    fn condition_names_vs_objects() {
        let d = "01 A PIC 9. 88 A-OK VALUE 1 THRU 3. 01 B PIC 9.";
        let s = proc("IF A = B OR A-OK CONTINUE.", d);
        assert_eq!(cond_of(&s[0]), "((A = B) OR A-OK)");
        let s = proc("IF (A + 1) > B AND A IS NUMERIC AND B IS NOT ZERO CONTINUE.", d);
        assert_eq!(
            cond_of(&s[0]),
            "((((A + 1) > B) AND (A IS NUMERIC)) AND (B IS NOT ZERO))"
        );
        let s = proc("IF NOT (A = 1 OR 2) CONTINUE.", d);
        assert_eq!(cond_of(&s[0]), "(NOT ((A = 1) OR (A = 2)))");
        let s = proc("IF A GREATER THAN OR EQUAL TO B CONTINUE.", d);
        assert_eq!(cond_of(&s[0]), "(A >= B)");
    }

    #[test]
    fn evaluate_forms() {
        let d = "01 A PIC 9. 01 B PIC 9.";
        let s = proc(
            "EVALUATE A ALSO TRUE WHEN 1 THRU 3 ALSO B > 2 WHEN 5 ALSO ANY DISPLAY 'X' WHEN OTHER CONTINUE END-EVALUATE.",
            d,
        );
        let Stmt::Evaluate { subjects, whens, other } = &s[0].stmt else {
            panic!()
        };
        assert_eq!(subjects.len(), 2);
        assert_eq!(whens.len(), 1);
        assert_eq!(whens[0].conditions.len(), 2);
        assert!(other.is_some());
    }

    #[test]
    fn perform_forms() {
        let d = "01 I PIC 9. 01 N PIC 9.";
        let s = proc(
            "PERFORM P1 THRU P2. PERFORM P1 N TIMES. PERFORM VARYING I FROM 1 BY 1 UNTIL I > 3 DISPLAY I END-PERFORM. PERFORM 3 TIMES CONTINUE END-PERFORM. PERFORM WITH TEST AFTER UNTIL I = 0 SUBTRACT 1 FROM I END-PERFORM. PERFORM FOREVER EXIT PERFORM END-PERFORM.",
            d,
        );
        assert_eq!(s.len(), 6);
        let Stmt::Perform {
            target: Some(t),
            kind: PerformKind::Once,
            ..
        } = &s[0].stmt
        else {
            panic!()
        };
        assert_eq!(t.thru.as_deref(), Some("P2"));
        assert!(matches!(
            &s[1].stmt,
            Stmt::Perform {
                target: Some(_),
                kind: PerformKind::Times { .. },
                ..
            }
        ));
        assert!(matches!(
            &s[2].stmt,
            Stmt::Perform {
                target: None,
                kind: PerformKind::Varying { .. },
                body: Some(_)
            }
        ));
        assert!(matches!(
            &s[3].stmt,
            Stmt::Perform {
                target: None,
                kind: PerformKind::Times { .. },
                ..
            }
        ));
        assert!(matches!(
            &s[4].stmt,
            Stmt::Perform {
                kind: PerformKind::Until { test_after: true, .. },
                ..
            }
        ));
        assert!(matches!(
            &s[5].stmt,
            Stmt::Perform {
                kind: PerformKind::Forever,
                ..
            }
        ));
    }

    #[test]
    fn handlers_nest_and_terminate() {
        let d = "01 A PIC 9. 01 B PIC 9.";
        let s = proc(
            "ADD A TO B ON SIZE ERROR ADD 1 TO A NOT ON SIZE ERROR DISPLAY 'N' END-ADD DISPLAY 'AFTER' END-ADD.",
            d,
        );
        let Stmt::Add { handlers, .. } = &s[0].stmt else {
            panic!()
        };
        assert_eq!(handlers.len(), 1);
        // the inner ADD takes the NOT ON SIZE ERROR and its END-ADD
        let Stmt::Add { handlers: inner, .. } = &handlers[0].body[0].stmt else {
            panic!()
        };
        assert_eq!(inner.len(), 1);
        assert!(inner[0].not);
        assert!(matches!(handlers[0].body[1].stmt, Stmt::Display { .. }));
    }

    #[test]
    fn identifiers() {
        let d = "01 G. 05 T OCCURS 5 INDEXED BY X. 10 F PIC X(4). 01 I PIC 9.";
        let s = proc(
            "MOVE F OF T IN G (I + 1) (2:1) TO F(X - 1). MOVE FUNCTION UPPER-CASE(F(1))(1:2) TO F(2).",
            d,
        );
        let Stmt::Move {
            from: Operand::Ident { ident },
            to,
            ..
        } = &s[0].stmt
        else {
            panic!()
        };
        assert_eq!(ident.qualifiers, vec!["T", "G"]);
        assert_eq!(ident.subscripts.len(), 1);
        assert!(ident.refmod.is_some());
        assert_eq!(crate::printer::ident(&to[0]), "F (X - 1)");
        let Stmt::Move {
            from: Operand::Function { call },
            ..
        } = &s[1].stmt
        else {
            panic!()
        };
        assert_eq!(call.args.len(), 1);
        assert!(call.refmod.is_some());
    }

    #[test]
    fn data_tree_and_pictures() {
        let p = parse_free(
            "IDENTIFICATION DIVISION. PROGRAM-ID. T. DATA DIVISION. WORKING-STORAGE SECTION.
             01 R. 05 A PIC S9(5)V99 COMP-3. 05 B PIC X(3) OCCURS 2 TO 9 DEPENDING ON N. 88 B-X VALUE 'X' 'Y'.
                05 FILLER PIC X VALUE SPACE. 66 RN RENAMES A THRU B.
             77 N PIC 9 VALUE 3. 78 K VALUE 10.",
        );
        assert!(!p.has_errors(), "{:?}", p.render_diagnostics());
        let ws = &p.unit.programs[0].data.working_storage;
        assert_eq!(ws.len(), 3);
        let r = &ws[0];
        assert_eq!(r.children.len(), 4);
        let a = &r.children[0];
        assert_eq!(a.usage, Some(Usage::Packed));
        assert_eq!(a.picture.as_ref().unwrap().scale, 2);
        let b = &r.children[1];
        assert_eq!(b.occurs.as_ref().unwrap().max, 9);
        assert_eq!(b.children[0].condition_values.len(), 2);
        assert!(r.children[2].name.is_none());
        assert!(r.children[3].renames.is_some());
        assert!(ws[2].constant.is_some());
    }

    #[test]
    fn errors_are_loud_and_local() {
        let p = parse_free(
            "IDENTIFICATION DIVISION. PROGRAM-ID. T. PROCEDURE DIVISION. DISPLAY 'A'. GENERATE RPT. DISPLAY 'B'.",
        );
        assert!(p.has_errors());
        let stmts = p.unit.programs[0].statements();
        assert_eq!(stmts.len(), 3);
        assert!(matches!(stmts[1].stmt, Stmt::Unparsed { .. }));
        assert!(p.render_diagnostics()[0].contains("GENERATE"));
    }

    #[test]
    fn sections_paragraphs_nested_programs() {
        let p = parse_free(
            "IDENTIFICATION DIVISION. PROGRAM-ID. OUTER. PROCEDURE DIVISION.
             MAIN SECTION. P1. DISPLAY 'A'. 100-P2. EXIT. OTHER-SEC SECTION. STOP RUN.
             IDENTIFICATION DIVISION. PROGRAM-ID. INNER IS COMMON. PROCEDURE DIVISION. GOBACK. END PROGRAM INNER.
             END PROGRAM OUTER.",
        );
        assert!(!p.has_errors(), "{:?}", p.render_diagnostics());
        let o = &p.unit.programs[0];
        let pd = o.procedure.as_ref().unwrap();
        assert_eq!(pd.sections.len(), 2);
        assert_eq!(pd.sections[0].paragraphs.len(), 2);
        assert_eq!(pd.sections[0].paragraphs[1].name, "100-P2");
        assert_eq!(o.nested.len(), 1);
        assert_eq!(o.nested[0].attributes, vec!["COMMON"]);
    }
}
