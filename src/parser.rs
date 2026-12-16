use crate::ast::*;
use crate::lexer::Tok;

// ============================== Parser ==============================

const STMT_KEYWORDS: &[&str] = &[
    "IDENTIFICATION", "DATA", "PROCEDURE", "MOVE", "ADD", "SUBTRACT", "COMPUTE",
    "DISPLAY", "IF", "ELSE", "END-IF", "PERFORM", "END-PERFORM", "GO", "GOBACK",
    "STOP", "THEN", "UNTIL",
    "MULTIPLY", "DIVIDE", "EVALUATE", "WHEN", "OTHER", "END-EVALUATE",
    "STRING", "UNSTRING", "INTO", "DELIMITED", "TALLYING", "INSPECT",
    "REPLACING", "CONTINUE", "EXIT", "GIVING", "NEXT", "SENTENCE",
    "OPEN", "WRITE", "READ", "CLOSE", "AT", "END", "INPUT", "OUTPUT",
    "SET", "CALL", "USING", "RETURNING", "PROGRAM", "PARAGRAPH", "CYCLE",
];

/// Intrinsic functions usable inside COMPUTE expressions.
const FUNCS: &[&str] = &["LENGTH", "INTEGER", "MAX", "MIN", "SUM", "MEAN", "NUMVAL"];

pub struct Parser {
    toks: Vec<Tok>,
    /// Parallel to `toks`: 1-based source line each token starts on.
    lines: Vec<u32>,
    pos: usize,
}

impl Parser {
    pub fn new(toks: Vec<Tok>, lines: Vec<u32>) -> Self {
        Parser { toks, lines, pos: 0 }
    }

    /// Prefix an error message with the source line of the token the
    /// parser is sitting on when the error is produced.
    fn perr(&self, m: String) -> String {
        let ln = self
            .lines
            .get(self.pos)
            .or_else(|| self.lines.last())
            .copied()
            .unwrap_or(0);
        format!("line {}: {}", ln, m)
    }

    /// Source line of the token the parser is currently sitting on
    /// (0 when the token list is empty).
    fn cur_line(&self) -> u32 {
        self.lines
            .get(self.pos)
            .or_else(|| self.lines.last())
            .copied()
            .unwrap_or(0)
    }

    fn peek(&self) -> &Tok {
        self.toks.get(self.pos).unwrap_or(&Tok::Eof)
    }
    fn peek_at(&self, off: usize) -> &Tok {
        self.toks.get(self.pos + off).unwrap_or(&Tok::Eof)
    }
    fn eat(&mut self) -> Tok {
        let t = self.peek().clone();
        self.pos += 1;
        t
    }
    fn at_word(&self, w: &str) -> bool {
        matches!(self.peek(), Tok::Word(x) if x == w)
    }
    fn eat_word(&mut self, w: &str) -> Result<(), String> {
        if self.at_word(w) {
            self.pos += 1;
            Ok(())
        } else {
            Err(self.perr(format!("expected {}, found {:?}", w, self.peek())))
        }
    }
    fn eat_dot(&mut self) {
        if matches!(self.peek(), Tok::Dot) {
            self.pos += 1;
        }
    }

    /// Parse every program unit in the file. A file may hold several
    /// units, each a complete IDENTIFICATION/DATA/PROCEDURE DIVISION;
    /// units are separated by `END PROGRAM name.` and/or the next
    /// `IDENTIFICATION DIVISION`. `parse()` parses one unit.
    pub fn parse_all(&mut self) -> Result<Vec<Program>, String> {
        let mut progs = Vec::new();
        loop {
            let p = self.parse()?;
            // consume an optional trailing `END PROGRAM name.`
            if self.at_unit_end() {
                self.eat(); // END
                self.eat(); // PROGRAM
                if matches!(self.peek(), Tok::Word(_)) {
                    self.eat(); // name
                }
                self.eat_dot();
            }
            progs.push(p);
            let more = match self.peek() {
                Tok::Eof => false,
                Tok::Word(w) if w == "IDENTIFICATION" => true,
                _ => self.at_unit_end(),
            };
            if !more {
                if !matches!(self.peek(), Tok::Eof) {
                    return Err(self
                        .perr(format!("unexpected {:?} after end of program", self.peek())));
                }
                break;
            }
        }
        Ok(progs)
    }

    /// True at `END PROGRAM` (the terminator of a program unit).
    fn at_unit_end(&self) -> bool {
        self.at_word("END")
            && matches!(self.peek_at(1), Tok::Word(w) if w == "PROGRAM")
    }

    pub fn parse(&mut self) -> Result<Program, String> {
        // ---- IDENTIFICATION DIVISION ----
        self.eat_word("IDENTIFICATION")?;
        self.eat_word("DIVISION")?;
        self.eat_dot();
        let mut program_id = String::from("MAIN");
        loop {
            match self.peek() {
                Tok::Word(w) if w == "DATA" || w == "PROCEDURE" => break,
                Tok::Eof => return Err(self.perr("missing PROCEDURE DIVISION".into())),
                Tok::Word(w) if w == "PROGRAM-ID" || w == "PROGRAM" => {
                    self.eat();
                    self.eat_dot();
                    if let Tok::Word(id) = self.eat() {
                        program_id = id;
                    }
                    self.eat_dot();
                }
                Tok::Dot => { self.eat(); }
                _ => { self.eat(); }
            }
        }

        // ---- DATA DIVISION ----
        // (optional: a program may consist of just an IDENTIFICATION
        // DIVISION and a PROCEDURE DIVISION)
        let mut data: Vec<DataItem> = Vec::new();
        let mut files: Vec<FileDecl> = Vec::new();
        let mut linkage: Vec<String> = Vec::new();
        let mut saw_work = false;
        if !self.at_word("PROCEDURE") {
            self.eat_word("DATA")?;
            self.eat_word("DIVISION")?;
            self.eat_dot();
            // Sections may appear in either order: standard COBOL puts FILE
            // SECTION first, but many simple programs only have WORKING-STORAGE.
                while !matches!(self.peek(), Tok::Eof) && !self.at_word("PROCEDURE") {
                if self.at_word("WORKING-STORAGE") && !saw_work {
                    self.eat(); // WORKING
                    self.eat_word("SECTION")?;
                    self.eat_dot();
                    data.extend(self.parse_working_storage()?);
                    saw_work = true;
                } else if self.at_word("LINKAGE") && linkage.is_empty() {
                    // LINKAGE SECTION: the parameters a CALL ... USING binds.
                    // Only 01-level items are parameters, in declaration order.
                    self.eat(); // LINKAGE
                    self.eat_word("SECTION")?;
                    self.eat_dot();
                    let items = self.parse_working_storage()?;
                    for it in &items {
                        if it.level == 1 {
                            linkage.push(it.name.clone());
                        }
                    }
                    data.extend(items);
                } else if (self.at_word("FILE") || self.at_word("FD")) && files.is_empty() {
                    if self.at_word("FILE") {
                        self.eat(); // FILE
                        self.eat_word("SECTION")?;
                        self.eat_dot();
                    }
                    // Accepts the full "FILE SECTION." header or a bare "FD".
                    files = self.parse_file_section(&mut data)?;
                } else {
                    break;
                }
            }

        }
        // Neither section is strictly required: a program may have only a
        // FILE SECTION, or neither (just PROCEDURE DIVISION).

        // ---- PROCEDURE DIVISION ----
        self.eat_word("PROCEDURE")?;
        self.eat_word("DIVISION")?;
        self.eat_dot();
        let paragraphs = self.parse_procedure()?;

        Ok(Program { program_id, data, files, paragraphs, linkage })
    }

    // ---- FILE SECTION ----

    /// Parse `FD name.` entries plus their 01-level record areas. Each
    /// record area becomes a DataItem in `data` (so codegen allocates it
    /// like any other variable); the FileDecl just remembers the names.
    fn parse_file_section(&mut self, data: &mut Vec<DataItem>) -> Result<Vec<FileDecl>, String> {
        let mut files = Vec::new();
        while !matches!(self.peek(), Tok::Eof)
            && !self.at_word("PROCEDURE")
            && !self.at_word("WORKING-STORAGE")
        {
            if matches!(self.peek(), Tok::Dot) {
                self.eat();
                continue;
            }
            if !self.at_word("FD") {
                let t = self.eat();
                return Err(self.perr(format!("expected FD in FILE SECTION, found {:?}", t)));
            }
            self.eat(); // FD
            let fname = match self.eat() {
                Tok::Word(w) => w,
                t => return Err(self.perr(format!("expected file name after FD, found {:?}", t))),
            };
            self.eat_dot();
            // Optional `STATUS IS var` / `STATUS var` clause: names a
            // two-char area that receives the I/O status code ("00" ok,
            // "10" end of file, "35" file not found, "30" other I/O error)
            // instead of the runtime aborting.
            let mut status: Option<String> = None;
            if self.at_word("STATUS") {
                self.eat();
                if self.at_word("IS") {
                    self.eat();
                }
                if let Tok::Word(w) = self.eat() {
                    status = Some(w);
                }
            }
            // tolerate descriptive clauses before the record description
            // (ORGANIZATION, RECORDING MODE, ACCESS, RESERVE, ...)
            while !matches!(self.peek(), Tok::Num(_))
                && !matches!(self.peek(), Tok::Eof)
                && !self.at_word("PROCEDURE")
            {
                self.eat();
            }
            let (rec_name, rec_len) = self.parse_record_block()?;
            data.push(DataItem {
                    occurs: Vec::new(),
                    odo: None,
                    redefines: None,
                    comp3: false,
                    signed: false,
                name: rec_name.clone(),
                level: 1,
                alnum: true, // records are flat byte buffers
                int_digits: rec_len,
                dec_digits: 0,
                len: rec_len,
                value: None,
                cond88: None,
            });
            files.push(FileDecl { name: fname, record: rec_name, status });
        }
        Ok(files)
    }

    /// Parse one record area: a level-1 item, optionally followed by
    /// subordinate (02..49) fields. Returns (record name, total length).
    fn parse_record_block(&mut self) -> Result<(String, i32), String> {
        let mut rec_name = String::new();
        let mut own_len = 0i32;
        let mut sub_len = 0i32;
        let mut is_group = false;
        while matches!(self.peek(), Tok::Num(_)) {
            let lvl = match self.eat() {
                Tok::Num(n) => n as u8,
                _ => unreachable!("peeked Num"),
            };
            if lvl == 88 {
                // condition name: skip its sentence
                if matches!(self.eat(), Tok::Word(_)) {}
                while !matches!(self.peek(), Tok::Dot | Tok::Eof) {
                    self.eat();
                }
                self.eat_dot();
                continue;
            }
            let nm = match self.eat() {
                Tok::Word(w) => w,
                t => return Err(self.perr(format!("expected record field name, found {:?}", t))),
            };
            let mut len = 0;
            if self.at_word("PIC") || self.at_word("PICTURE") {
                len = self.parse_pic_len()?;
            }
            if self.at_word("VALUE") || self.at_word("VALUES") {
                self.eat();
                if self.at_word("ARE") || self.at_word("IS") {
                    self.eat();
                }
                if !matches!(self.peek(), Tok::Dot | Tok::Eof) {
                    self.eat();
                }
            }
            self.eat_dot();
            if lvl == 1 {
                rec_name = nm;
                own_len = len;
                is_group = len == 0;
            } else {
                sub_len += len;
            }
            if !is_group {
                break;
            }
            // a group record continues with subordinate fields
            if !matches!(self.peek(), Tok::Num(n) if (2i64..=49).contains(&n)) {
                break;
            }
        }
        let len = if own_len > 0 { own_len } else { sub_len };
        if rec_name.is_empty() {
            return Err(self.perr("file record has no name".into()));
        }
        if len <= 0 {
            return Err(self.perr(format!(
                "record '{}' has zero length — give it a PIC clause", rec_name)));
        }
        Ok((rec_name, len))
    }

    /// Parse a PIC clause and return only the total field length.
    /// Mirrors the token shapes handled in parse_working_storage.
    fn parse_pic_len(&mut self) -> Result<i32, String> {
        self.eat(); // PIC | PICTURE
        if self.at_word("IS") {
            self.eat();
        }
        let mut total = 0i32;
        loop {
            let brk = match self.peek() {
                Tok::Dot | Tok::Eof => true,
                Tok::Word(w) =>
                    matches!(w.as_str(), "VALUE" | "VALUES" | "PIC" | "PICTURE" | "IS" | "OCCURS"),
                _ => false,
            };
            if brk {
                break;
            }
            let repeat = |p: &mut Self| -> Option<i32> {
                if matches!(p.peek(), Tok::LParen) {
                    p.eat();
                    let c = if let Tok::Num(n) = p.eat() { n } else { 1 };
                    if matches!(p.peek(), Tok::RParen) {
                        p.eat();
                    }
                    Some(c as i32)
                } else {
                    None
                }
            };
            match self.eat() {
                Tok::Word(w) if w == "X" => {
                    total += repeat(self).unwrap_or(1);
                }
                Tok::Word(w) if !w.is_empty() && w.chars().all(|c| c == 'X') => {
                    // adjacent X repetition: "XX" = two alphanumeric chars
                    let c = w.len() as i32;
                    match repeat(self) {
                        Some(r) => total += c * r,
                        None => total += c,
                    }
                }
                Tok::Word(w) if w.len() > 1 && w.starts_with('S')
                        && w[1..].chars().all(|c| c.is_ascii_digit()) => {
                    let mut d = (w.len() - 1) as i32;
                    if let Some(c) = repeat(self) {
                        d *= c;
                    }
                    total += d;
                }
                Tok::Word(w) if !w.is_empty() && w.chars().all(|c| c.is_ascii_digit()) => {
                    total += w.len() as i32;
                }
                Tok::Word(w) if w.starts_with('V') || w == "V" => {
                    // decimal point position: in a flat record buffer the
                    // digits still occupy characters
                    let rest = &w[1..];
                    if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                        total += rest.len() as i32;
                    } else if let Tok::Num(n) = self.peek().clone() {
                        self.eat();
                        total += n.to_string().len() as i32;
                    }
                }
                Tok::Num(n) => {
                    let digits = n.to_string().len() as i32;
                    match repeat(self) {
                        Some(c) => total += digits * c,
                        None => total += digits,
                    }
                }
                Tok::LParen => {
                    if let Tok::Num(n) = self.eat() {
                        total += n as i32;
                    }
                    if matches!(self.peek(), Tok::RParen) {
                        self.eat();
                    }
                }
                other => return Err(self.perr(format!("bad PIC syntax in record: {:?}", other))),
            }
        }
        Ok(total)
    }

    // ---- file I/O statements ----

    fn stmt_open(&mut self) -> Result<Stmt, String> {
        self.eat(); // OPEN
        let mode = match self.peek() {
            Tok::Word(w) => match w.as_str() {
                "INPUT" => { self.eat(); FileMode::Input }
                "OUTPUT" | "I-O" | "EXTEND" => { self.eat(); FileMode::Output }
                _ => {
                    return Err(self.perr(format!(
                        "expected INPUT or OUTPUT after OPEN, found '{}'", w)))
                }
            },
            t => return Err(self.perr(format!("expected file mode after OPEN, found {:?}", t))),
        };
        let file = match self.eat() {
            Tok::Word(w) => w,
            t => return Err(self.perr(format!("expected file name after OPEN mode, found {:?}", t))),
        };
        Ok(Stmt::Open { file, mode })
    }

    fn stmt_write(&mut self) -> Result<Stmt, String> {
        self.eat(); // WRITE
        let record = match self.eat() {
            Tok::Word(w) => w,
            t => return Err(self.perr(format!("expected record name after WRITE, found {:?}", t))),
        };
        Ok(Stmt::Write { record })
    }

    fn stmt_read(&mut self) -> Result<Stmt, String> {
        self.eat(); // READ
        let file = match self.eat() {
            Tok::Word(w) => w,
            t => return Err(self.perr(format!("expected file name after READ, found {:?}", t))),
        };
        self.eat_word("INTO")?;
        let into = match self.eat() {
            Tok::Word(w) => w,
            t => return Err(self.perr(format!("expected record name after READ ... INTO, found {:?}", t))),
        };
        let mut at_end = Vec::new();
        if self.at_word("AT") {
            self.eat();
            self.eat_word("END")?;
            // inline AT END body: exactly one statement
            if let Tok::Word(w) = self.peek() {
                if STMT_KEYWORDS.contains(&w.as_str()) {
                    at_end.push(self.statement()?);
                }
            }
        }
        Ok(Stmt::Read { file, into, at_end })
    }

    /// `CALL 'name' [USING [BY REFERENCE|BY CONTENT|BY VALUE] arg, ...]
    ///          [RETURNING field]`
    fn stmt_call(&mut self) -> Result<Stmt, String> {
        self.eat(); // CALL
        let name = match self.eat() {
            Tok::Word(w) => w,
            Tok::StrLit(s) => s,
            t => return Err(self.perr(format!("expected program name after CALL, found {:?}", t))),
        };
        let mut args: Vec<(String, Pass)> = Vec::new();
        if self.at_word("USING") {
            self.eat();
            loop {
                let pass = if self.at_word("BY") {
                    self.eat();
                    if self.at_word("REFERENCE") {
                        self.eat();
                        Pass::Ref
                    } else if self.at_word("CONTENT") || self.at_word("VALUE") {
                        self.eat();
                        Pass::Content
                    } else {
                        return Err(self.perr(
                            "expected REFERENCE, CONTENT or VALUE after BY".into()));
                    }
                } else {
                    Pass::Ref
                };
                let a = match self.eat() {
                    Tok::Word(w) => w,
                    t => return Err(self.perr(format!("expected argument name, found {:?}", t))),
                };
                args.push((a, pass));
                if matches!(self.peek(), Tok::Comma) {
                    self.eat();
                    continue;
                }
                break;
            }
        }
        let mut returning = None;
        if self.at_word("RETURNING") {
            self.eat();
            returning = Some(match self.eat() {
                Tok::Word(w) => w,
                t => return Err(self.perr(format!("expected field name after RETURNING, found {:?}", t))),
            });
        }
        Ok(Stmt::Call { name, args, returning })
    }

    fn stmt_close(&mut self) -> Result<Stmt, String> {
        self.eat(); // CLOSE
        let file = match self.eat() {
            Tok::Word(w) => w,
            t => return Err(self.perr(format!("expected file name after CLOSE, found {:?}", t))),
        };
        Ok(Stmt::Close { file })
    }

    fn parse_working_storage(&mut self) -> Result<Vec<DataItem>, String> {
        let mut items = Vec::new();
        while !matches!(self.peek(), Tok::Eof)
            && !self.at_word("PROCEDURE")
            && !self.at_word("FILE")
            && !self.at_word("FD")
            && !self.at_word("WORKING-STORAGE")
            && !self.at_word("LINKAGE")
            && !self.at_word("IDENTIFICATION")
        {
            if matches!(self.peek(), Tok::Dot) {
                self.eat();
                continue;
            }
            // level number
            let level = match self.eat() {
                Tok::Num(n) => n as u8,
                t => return Err(self.perr(format!("expected level number in WORKING-STORAGE, found {:?}", t))),
            };
            let name = match self.eat() {
                Tok::Word(w) => w,
                t => return Err(self.perr(format!("expected data name, found {:?}", t))),
            };

            // ---- 88-level condition name ----
            if level == 88 {
                let mut spec = Cond88Spec { any: false, lo: None, hi: None, sval: None };
                self.eat_word("VALUE")?;
                if self.at_word("ANY") {
                    self.eat();
                    spec.any = true;
                } else {
                    match self.eat() {
                        Tok::StrLit(s) => spec.sval = Some(s),
                        Tok::Num(n) => { spec.lo = Some(n * 100); spec.hi = Some(n * 100); }
                        Tok::Dec(v) => { spec.lo = Some(v); spec.hi = Some(v); }
                        t => return Err(self.perr(format!("bad 88 VALUE clause, found {:?}", t))),
                    }
                    if self.at_word("THRU") || self.at_word("THROUGH") {
                        self.eat();
                        match self.eat() {
                            Tok::Num(n) => spec.hi = Some(n * 100),
                            Tok::Dec(v) => spec.hi = Some(v),
                            t => return Err(self.perr(format!("bad THRU clause, found {:?}", t))),
                        }
                    }
                }
                self.eat_dot();
                items.push(DataItem {
                    name,
                    level: 88,
                    alnum: false,
                    int_digits: 0,
                    dec_digits: 0,
                    len: 0,
                    value: None,
                    cond88: Some(spec),
                    occurs: Vec::new(),
                    odo: None,
                    redefines: None,
                    comp3: false,
                    signed: false,
                });
                continue;
            }

            let mut alnum = false;
            let mut signed = false; // PIC carried a leading S
            let mut int_digits = 0;
            let mut dec_digits = 0;
            let mut have_pic = false;
            let mut occurs: Vec<i32> = Vec::new();
            let mut odo: Option<String> = None;

            // REDEFINES <name> — this item overlays an earlier one. May
            // appear before or after the PIC clause.
            let mut redefines: Option<String> = None;
            let mut comp3 = false;
            // USAGE [IS] INDEX — index items are plain numeric here.
            if self.at_word("REDEFINES") {
                self.eat();
                redefines = Some(match self.eat() {
                    Tok::Word(w) => w,
                    t => return Err(self.perr(
                        format!("expected item name after REDEFINES, found {:?}", t))),
                });
            }
            if self.at_word("USAGE") {
                self.eat();
                if self.at_word("IS") {
                    self.eat();
                }
                match self.eat() {
                    Tok::Word(w) => {
                        // INDEX / BINARY / ... accepted; COMP-3 / PACKED-DECIMAL
                        // recorded and validated below
                        if w == "COMP-3" || w == "COMP3" || w == "PACKED-DECIMAL" || w == "PACKED" {
                            comp3 = true;
                        }
                    }
                    t => return Err(self.perr(format!("bad USAGE clause, found {:?}", t))),
                }
            }

            if self.at_word("PIC") || self.at_word("PICTURE") {
                self.eat();
                if self.at_word("IS") {
                    self.eat();
                }
                have_pic = true;
                // Token shapes produced for PIC clauses:
                //   "X(10)"  -> Word(X) LParen Num RParen
                //   "9(3)"   -> Num(9) LParen Num RParen
                //   "99"     -> Num(99)
                //   "V99"    -> Word(V99)
                //   "99V99"  -> Num(99) Word(V99)
                loop {
                    let brk = match self.peek() {
                        Tok::Dot | Tok::Eof => true,
                        Tok::Word(w) =>
                            matches!(w.as_str(), "VALUE" | "VALUES" | "PIC" | "PICTURE" | "IS" | "OCCURS"
                                | "USAGE" | "REDEFINES"),
                        _ => false,
                    };
                    if brk {
                        break;
                    }
                    // helper: consume an optional "(n)" repeat factor
                    let repeat = |p: &mut Self| -> Option<i32> {
                        if matches!(p.peek(), Tok::LParen) {
                            p.eat();
                            let c = if let Tok::Num(n) = p.eat() { n } else { 1 };
                            if matches!(p.peek(), Tok::RParen) { p.eat(); }
                            Some(c as i32)
                        } else {
                            None
                        }
                    };
                    match self.eat() {
                        Tok::Word(w) if w == "X" => {
                            alnum = true;
                            int_digits = repeat(self).unwrap_or(1);
                        }
                        Tok::Word(w) if !w.is_empty() && w.chars().all(|c| c == 'X') => {
                            // adjacent X repetition: "XX" = two alphanumeric chars
                            alnum = true;
                            let c = w.len() as i32;
                            match repeat(self) {
                                Some(r) => int_digits += c * r,
                                None => int_digits += c,
                            }
                        }
                        // Signed numeric PIC: "S9", "S9(3)", "S99". The S
                        // now drives true storage sign: negative values get
                        // the overpunch / D-nibble when the field is part of
                        // a byte-level REDEFINES group (see bytes.rs).
                        Tok::Word(w) if w.len() > 1 && w.starts_with('S')
                                && w[1..].chars().all(|c| c.is_ascii_digit()) => {
                            signed = true;
                            int_digits += (w.len() - 1) as i32;
                            if let Some(c) = repeat(self) { int_digits *= c; }
                        }
                        Tok::Word(w) if !w.is_empty() && w.chars().all(|c| c.is_ascii_digit()) => {
                            int_digits += w.len() as i32;
                        }
                        Tok::Word(w) if w.starts_with('V') => {
                            let rest = &w[1..];
                            if rest.chars().all(|c| c.is_ascii_digit()) && !rest.is_empty() {
                                // V99 means two decimal places: count the digits
                                dec_digits = rest.len() as i32;
                            } else {
                                // bare "V" followed by digit tokens
                                match self.peek() {
                                    Tok::Num(n) => { dec_digits = *n as i32; self.eat(); }
                                    _ => return Err(self.perr("expected digits after V".into())),
                                }
                            }
                        }
                        Tok::Word(w) if w == "V" => {
                            match self.peek() {
                                Tok::Num(n) => { dec_digits = *n as i32; self.eat(); }
                                _ => return Err(self.perr("expected digits after V".into())),
                            }
                        }
                        Tok::Num(n) => {
                            let digits = n.to_string().len() as i32;
                            match repeat(self) {
                                Some(c) => int_digits += digits * c,
                                None => int_digits += digits,
                            }
                        }
                        Tok::LParen => {
                            // tolerate a bare (n)
                            if let Tok::Num(n) = self.eat() {
                                if alnum { int_digits = n as i32 } else { int_digits += n as i32 };
                            }
                            if matches!(self.peek(), Tok::RParen) { self.eat(); }
                        }
                        other => return Err(self.perr(format!("bad PIC syntax: {:?}", other))),
                    }
                }
            }

            // USAGE may also follow the PIC clause directly, before VALUE
            if self.at_word("USAGE") {
                self.eat();
                if self.at_word("IS") {
                    self.eat();
                }
                match self.eat() {
                    Tok::Word(w) => {
                        if w == "COMP-3" || w == "COMP3" || w == "PACKED-DECIMAL" || w == "PACKED" {
                            comp3 = true;
                        }
                    }
                    t => return Err(self.perr(format!("bad USAGE clause, found {:?}", t))),
                }
            }

            let mut value = None;
            if self.at_word("VALUE") || self.at_word("VALUES") {
                self.eat();
                if self.at_word("ARE") || self.at_word("IS") {
                    self.eat();
                }
                if self.at_word("ZERO") || self.at_word("ZEROES") {
                    self.eat();
                    value = Some(Item::Num(0));
                } else {
                    let neg = if matches!(self.peek(), Tok::Op(o) if o == "-") {
                        self.eat();
                        true
                    } else {
                        false
                    };
                    match self.eat() {
                        Tok::StrLit(s) => value = Some(Item::Str(s)),
                        Tok::Hex(b) => value = Some(Item::Hex(b)),
                        Tok::Num(n) => value =
                            Some(Item::Num(if neg { -n * 100 } else { n * 100 })),
                        Tok::Dec(v) => value = Some(Item::Num(if neg { -v } else { v })),
                        Tok::Word(w) => value = Some(Item::Var(w)),
                        t => return Err(self.perr(format!("bad VALUE clause, found {:?}", t))),
                    }
                }
            }

            // OCCURS n TIMES clause (chains for nested / multi-dimensional tables)
            while self.at_word("OCCURS") {
                self.eat();
                let mut dim = match self.eat() {
                    Tok::Num(n) if n >= 1 => n as i32,
                    t => return Err(self.perr(format!("bad OCCURS count, found {:?}", t))),
                };
                if self.at_word("TO") {
                    self.eat();
                    dim = match self.eat() {
                        Tok::Num(n) if n >= 1 => n as i32,
                        t => return Err(self.perr(format!("bad OCCURS max, found {:?}", t))),
                    };
                }
                self.eat_word("TIMES")?;
                if self.at_word("DEPENDING") {
                    self.eat();
                    self.eat_word("ON")?;
                    odo = match self.eat() {
                        Tok::Word(w) => Some(w),
                        t => return Err(self.perr(format!("bad DEPENDING ON name, found {:?}", t))),
                    };
                }
                occurs.push(dim);
            }
            if odo.is_some() && occurs.len() > 1 {
                return Err(self.perr(
                    "DEPENDING ON is not supported on nested (multi-dimensional) tables yet".into(),
                ));
            }

            // tolerant second chance: REDEFINES / USAGE written after OCCURS
            if redefines.is_none() && self.at_word("REDEFINES") {
                self.eat();
                redefines = Some(match self.eat() {
                    Tok::Word(w) => w,
                    t => return Err(self.perr(
                        format!("expected item name after REDEFINES, found {:?}", t))),
                });
            }
            if self.at_word("USAGE") {
                self.eat();
                if self.at_word("IS") {
                    self.eat();
                }
                match self.eat() {
                    Tok::Word(w) => {
                        if w == "COMP-3" || w == "COMP3" || w == "PACKED-DECIMAL" || w == "PACKED" {
                            comp3 = true;
                        }
                    }
                    t => return Err(self.perr(format!("bad USAGE clause, found {:?}", t))),
                }
            }

            // second chance: OCCURS written after REDEFINES
            // (standard order is PIC, REDEFINES, OCCURS)
            // OCCURS n TIMES clause (chains for nested / multi-dimensional tables)
            while self.at_word("OCCURS") {
                self.eat();
                let mut dim = match self.eat() {
                    Tok::Num(n) if n >= 1 => n as i32,
                    t => return Err(self.perr(format!("bad OCCURS count, found {:?}", t))),
                };
                if self.at_word("TO") {
                    self.eat();
                    dim = match self.eat() {
                        Tok::Num(n) if n >= 1 => n as i32,
                        t => return Err(self.perr(format!("bad OCCURS max, found {:?}", t))),
                    };
                }
                self.eat_word("TIMES")?;
                if self.at_word("DEPENDING") {
                    self.eat();
                    self.eat_word("ON")?;
                    odo = match self.eat() {
                        Tok::Word(w) => Some(w),
                        t => return Err(self.perr(format!("bad DEPENDING ON name, found {:?}", t))),
                    };
                }
                occurs.push(dim);
            }
            // defaults when PIC omitted
            if !have_pic {
                match &value {
                    Some(Item::Str(s)) => { alnum = true; int_digits = s.len() as i32; }
                    Some(Item::Hex(b)) => { alnum = true; int_digits = b.len() as i32; }
                    _ => { int_digits = 9; dec_digits = 2; }
                }
            }
            let len = if alnum { int_digits } else { int_digits + dec_digits };
            if comp3 && alnum {
                return Err(self.perr(
                    "USAGE COMP-3 requires a numeric PIC — an alphanumeric item cannot be packed".into()));
            }
            items.push(DataItem { name, level, alnum, int_digits, dec_digits, len, value, cond88: None, occurs, odo, redefines, comp3, signed });
            self.eat_dot();
        }
        Ok(items)
    }

    fn parse_procedure(&mut self) -> Result<Vec<(String, Vec<Stmt>, Vec<u32>)>, String> {
        let mut paragraphs: Vec<(String, Vec<Stmt>, Vec<u32>)> = Vec::new();
        let mut cur_name = String::new();
        let mut cur_body: Vec<Stmt> = Vec::new();
        let mut cur_lines: Vec<u32> = Vec::new();

        while !matches!(self.peek(), Tok::Eof) {
            // Unit boundaries end this procedure division: an explicit
            // `END PROGRAM name.` or the start of the next program unit.
            if self.at_unit_end() {
                break;
            }
            if self.at_word("IDENTIFICATION")
                && matches!(self.peek_at(1), Tok::Word(w) if w == "DIVISION")
            {
                break;
            }
            // paragraph header: non-keyword word followed by '.'
            if let Tok::Word(w) = self.peek() {
                let is_kw = STMT_KEYWORDS.contains(&w.as_str());
                if !is_kw && matches!(self.peek_at(1), Tok::Dot) {
                    if !cur_body.is_empty() || !cur_name.is_empty() {
                        paragraphs.push((std::mem::take(&mut cur_name),
                                         std::mem::take(&mut cur_body),
                                         std::mem::take(&mut cur_lines)));
                    }
                    cur_name = w.clone();
                    self.eat();
                    self.eat(); // '.'
                    continue;
                }
            }
            if matches!(self.peek(), Tok::Dot) {
                self.eat();
                continue;
            }
            let ln = self.cur_line();
            let s = self.statement()?;
            cur_body.push(s);
            cur_lines.push(ln);
            self.eat_dot(); // end of sentence
        }
        if !cur_body.is_empty() || !cur_name.is_empty() {
            paragraphs.push((cur_name, cur_body, cur_lines));
        }
        if paragraphs.is_empty() {
            paragraphs.push(("MAIN".into(), Vec::new(), Vec::new()));
        }
        if paragraphs[0].0.is_empty() {
            paragraphs[0].0 = "MAIN".into();
        }
        Ok(paragraphs)
    }

    // ---- statements ----

    fn statement(&mut self) -> Result<Stmt, String> {
        let w = match self.peek() {
            Tok::Word(w) => w.clone(),
            t => return Err(self.perr(format!("expected statement, found {:?}", t))),
        };
        match w.as_str() {
            "DISPLAY" => self.stmt_display(),
            "MOVE" => self.stmt_move(),
            "ADD" => self.stmt_add(),
            "SUBTRACT" => self.stmt_subtract(),
            "COMPUTE" => self.stmt_compute(),
            "MULTIPLY" => self.stmt_multiply(),
            "DIVIDE" => self.stmt_divide(),
            "IF" => self.stmt_if(),
            "EVALUATE" => self.stmt_evaluate(),
            "STRING" => self.stmt_string(),
            "UNSTRING" => self.stmt_unstring(),
            "INSPECT" => self.stmt_inspect(),
            "CONTINUE" => { self.eat(); Ok(Stmt::Continue) }
            "NEXT" => {
                self.eat();
                self.eat_word("SENTENCE")?;
                Ok(Stmt::Continue)
            }
            "EXIT" => {
                self.eat();
                if self.at_word("PARAGRAPH") {
                    self.eat();
                    Ok(Stmt::ExitParagraph)
                } else if self.at_word("PERFORM") {
                    self.eat();
                    let cycle = self.at_word("CYCLE");
                    if cycle {
                        self.eat();
                    }
                    Ok(Stmt::ExitPerform { cycle })
                } else if self.at_word("PROGRAM") {
                    self.eat();
                    Ok(Stmt::ExitProgram)
                } else if self.at_word("SECTION") {
                    // Fail loudly: PROCEDURE DIVISION sections are not parsed,
                    // so there is no section for EXIT SECTION to leave.
                    Err(self.perr("EXIT SECTION is not supported (PROCEDURE DIVISION sections are not implemented)".to_string()))
                } else {
                    Ok(Stmt::Exit)
                }
            }
            "PERFORM" => self.stmt_perform(),
            "GO" => {
                self.eat();
                if self.at_word("TO") {
                    self.eat();
                    let target = match self.eat() {
                        Tok::Word(x) => x,
                        t => return Err(self.perr(format!("expected paragraph name, found {:?}", t))),
                    };
                    Ok(Stmt::GoTo(target))
                } else {
                    Ok(Stmt::GoBack)
                }
            }
            "GOBACK" => { self.eat(); Ok(Stmt::GoBack) }
            "CALL" => self.stmt_call(),
            "STOP" => { self.eat(); self.eat_word("RUN")?; Ok(Stmt::StopRun) }
            "OPEN" => self.stmt_open(),
            "WRITE" => self.stmt_write(),
            "READ" => self.stmt_read(),
            "CLOSE" => self.stmt_close(),
            "SET" => self.stmt_set(),
            _ => Err(self.perr(format!("unknown statement '{}'", w))),
        }
    }

    fn item(&mut self) -> Result<Item, String> {
        match self.eat() {
            // NOTE: Item::Num is stored already scaled by 100
            Tok::Num(n) => Ok(Item::Num(n * 100)),
            Tok::Dec(v) => Ok(Item::Num(v)),
            Tok::StrLit(s) => Ok(Item::Str(s)),
            Tok::Hex(b) => Ok(Item::Hex(b)),
            Tok::Word(w) => {
                if matches!(self.peek(), Tok::LParen) {
                    // subscripted item: NAME(expr)
                    let mut idxs = Vec::new();
                    while matches!(self.peek(), Tok::LParen) {
                        self.eat(); // (
                        loop {
                            let e = self.expr()?;
                            idxs.push(e);
                            if matches!(self.peek(), Tok::Comma) {
                                self.eat();
                                continue;
                            }
                            break;
                        }
                        match self.eat() {
                            Tok::RParen => {}
                            t => {
                                return Err(self.perr(format!(
                                    "expected ')' after subscript, found {:?}", t
                                )))
                            }
                        }
                    }
                    return Ok(Item::Sub(w, idxs));
                }
                Ok(match w.as_str() {
                    // COBOL special registers / literals
                    "ZERO" | "ZEROS" | "ZEROES" => Item::Num(0),
                    "SPACES" | "SPACE" => Item::Str(" ".repeat(10)),
                    "HIGH-VALUES" => Item::Str("\u{FF}".repeat(10)),
                    "LOW-VALUES" => Item::Str("\u{0}".repeat(10)),
                    _ => Item::Var(w),
                })
            }
            t => Err(self.perr(format!("expected literal or name, found {:?}", t))),
        }
    }

    // ---- condition parsing (IF / PERFORM UNTIL / EVALUATE) ----

    /// Does the upcoming token sequence start a relational comparison?
    fn at_cmp_start(&self) -> bool {
        match self.peek() {
            Tok::Op(o) => matches!(o.as_str(), "=" | "<>" | "<" | "<=" | ">" | ">="),
            Tok::Word(w) => matches!(
                w.as_str(),
                "IS" | "ARE" | "EQUALS" | "EQUAL" | "GREATER" | "LESS" | "MORE" | "THAN" | "NOT"
            ),
            _ => false,
        }
    }

    /// After a leading NOT, does a comparison follow (vs. a bare condition name)?
    fn not_cmp_follows(&self) -> bool {
        match self.peek_at(1) {
            Tok::Op(o) => matches!(o.as_str(), "=" | "<>" | "<" | "<=" | ">" | ">="),
            Tok::Word(w) => matches!(
                w.as_str(),
                "EQUAL" | "EQUALS" | "GREATER" | "LESS" | "MORE" | "THAN"
            ),
            _ => false,
        }
    }

    fn negate_op(op: CmpOp) -> CmpOp {
        match op {
            CmpOp::Eq => CmpOp::Ne,
            CmpOp::Ne => CmpOp::Eq,
            CmpOp::Lt => CmpOp::Ge,
            CmpOp::Le => CmpOp::Gt,
            CmpOp::Gt => CmpOp::Le,
            CmpOp::Ge => CmpOp::Lt,
        }
    }

    /// Condition with AND / OR connectives. AND binds tighter than OR,
    /// matching COBOL's condition-name precedence rules.
    fn parse_cond_or(&mut self) -> Result<Cond, String> {
        let mut lhs = self.parse_cond_and()?;
        while self.at_word("OR") {
            self.eat();
            let rhs = self.parse_cond_and()?;
            lhs = Cond::Or(Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_cond_and(&mut self) -> Result<Cond, String> {
        let mut lhs = self.parse_cond()?;
        while self.at_word("AND") {
            self.eat();
            let rhs = self.parse_cond()?;
            lhs = Cond::And(Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    /// Parse a full simple condition: relational comparison, or a bare
    /// truth test (88-level condition name / numeric literal), optionally
    /// negated.
    fn parse_cond(&mut self) -> Result<Cond, String> {
        let mut not = false;
        if self.at_word("NOT") && !self.not_cmp_follows() {
            self.eat();
            not = true;
        }
        // Parenthesized grouping: IF (A > B) AND (C < D), IF NOT (A > B)
        if matches!(self.peek(), Tok::LParen) {
            self.eat();
            let inner = self.parse_cond_or()?;
            match self.eat() {
                Tok::RParen => {}
                t => return Err(self.perr(format!("expected ')', found {:?}", t))),
            }
            return Ok(if not { Cond::Not(Box::new(inner)) } else { inner });
        }
        let lhs = self.item()?;
        if self.at_cmp_start() {
            let op = self.cmp_op()?;
            let rhs = self.item()?;
            let op = if not { Self::negate_op(op) } else { op };
            Ok(Cond::Cmp { lhs, op, rhs })
        } else {
            Ok(Cond::Test { item: lhs, not })
        }
    }

    fn single_operand(&mut self) -> Result<Operand, String> {
        match self.eat() {
            Tok::Num(n) => Ok(Operand::Num(n * 100)),
            Tok::Dec(v) => Ok(Operand::Num(v)),
            Tok::Word(w) => Ok(Operand::Var(w)),
            t => Err(self.perr(format!("expected operand, found {:?}", t))),
        }
    }

    fn name_after(&mut self, what: &str) -> Result<String, String> {
        match self.eat() {
            Tok::Word(w) => Ok(w),
            t => Err(self.perr(format!("expected {} name, found {:?}", what, t))),
        }
    }

    /// Optional `DELIMITED BY SIZE|SPACE|literal`.
    fn parse_delim(&mut self) -> Result<Option<Delim>, String> {
        if !self.at_word("DELIMITED") {
            return Ok(None);
        }
        self.eat();
        self.eat_word("BY")?;
        Ok(Some(match self.eat() {
            Tok::Word(w) if w == "SIZE" => Delim::Size,
            Tok::Word(w) if w == "SPACE" || w == "SPACES" => Delim::Space,
            Tok::StrLit(s) => Delim::Lit(s),
            t => return Err(self.perr(format!("bad delimiter, found {:?}", t))),
        }))
    }

    fn parse_inspect_mode(&mut self) -> Result<InspectMode, String> {
        if self.at_word("ALL") {
            self.eat();
            Ok(InspectMode::All)
        } else if self.at_word("LEADING") {
            self.eat();
            Ok(InspectMode::Leading)
        } else if self.at_word("TRAILING") {
            self.eat();
            Ok(InspectMode::Trailing)
        } else {
            Err(self.perr(format!("expected ALL/LEADING/TRAILING, found {:?}", self.peek())))
        }
    }

    fn parse_inspect_target(&mut self) -> Result<InspectTarget, String> {
        match self.eat() {
            Tok::StrLit(s) => Ok(InspectTarget::Lit(s)),
            Tok::Word(w) if w == "SPACES" || w == "SPACE" => Ok(InspectTarget::Spaces),
            t => Err(self.perr(format!("bad INSPECT target, found {:?}", t))),
        }
    }

    fn stmt_display(&mut self) -> Result<Stmt, String> {
        self.eat(); // DISPLAY
        let mut items = Vec::new();
        loop {
            match self.peek() {
                Tok::StrLit(_) | Tok::Num(_) | Tok::Hex(_) => items.push(self.item()?),
                Tok::Word(w) => {
                    if STMT_KEYWORDS.contains(&w.as_str()) {
                        break;
                    }
                    items.push(self.item()?);
                }
                _ => break,
            }
            if matches!(self.peek(), Tok::Comma) {
                self.eat();
            }
        }
        if items.is_empty() {
            return Err(self.perr("DISPLAY with no operands".into()));
        }
        Ok(Stmt::Display(items))
    }

    fn stmt_move(&mut self) -> Result<Stmt, String> {
        self.eat(); // MOVE
        let src = self.item()?;
        self.eat_word("TO")?;
        let dst = match self.eat() {
            Tok::Word(w) => w,
            t => return Err(self.perr(format!("expected destination name, found {:?}", t))),
        };
        let sub = if matches!(self.peek(), Tok::LParen) {
            let mut idxs = Vec::new();
            while matches!(self.peek(), Tok::LParen) {
                self.eat();
                loop {
                    let e = self.expr()?;
                    idxs.push(e);
                    if matches!(self.peek(), Tok::Comma) {
                        self.eat();
                        continue;
                    }
                    break;
                }
                match self.eat() {
                    Tok::RParen => {}
                    t => return Err(self.perr(format!("expected ')' after subscript, found {:?}", t))),
                }
            }
            Some(idxs)
        } else {
            None
        };
        Ok(Stmt::Move { src, dst, sub })
    }

    fn arithmetic_operands(&mut self, end_word: &str) -> Result<(Vec<Operand>, String), String> {
        let mut operands = Vec::new();
        loop {
            match self.peek() {
                Tok::Word(w) if w == end_word => break,
                Tok::Num(n) => { let n = *n; self.eat(); operands.push(Operand::Num(n * 100)); }
                Tok::Dec(v) => { let v = *v; self.eat(); operands.push(Operand::Num(v)); }
                Tok::Word(w) => { operands.push(Operand::Var(w.clone())); self.eat(); }
                Tok::Comma => { self.eat(); }
                t => return Err(self.perr(format!("bad operand in arithmetic, found {:?}", t))),
            }
        }
        self.eat_word(end_word)?;
        let into = match self.eat() {
            Tok::Word(w) => w,
            t => return Err(self.perr(format!("expected target name, found {:?}", t))),
        };
        Ok((operands, into))
    }

    /// Scan ahead for the first terminator keyword among `words`.
    fn scan_arith_end(&self, words: &[&str]) -> String {
        let mut i = self.pos;
        while let Some(t) = self.toks.get(i) {
            match t {
                Tok::Word(w) => {
                    for kw in words {
                        if w == *kw { return kw.to_string(); }
                    }
                    i += 1;
                }
                Tok::Eof | Tok::Dot => break,
                _ => i += 1,
            }
        }
        words[0].to_string()
    }

    /// Optional trailing `GIVING target`.
    fn eat_giving_target(&mut self) -> Result<Option<String>, String> {
        if !self.at_word("GIVING") {
            return Ok(None);
        }
        self.eat();
        match self.eat() {
            Tok::Word(w) => Ok(Some(w)),
            t => Err(self.perr(format!("expected GIVING target name, found {:?}", t))),
        }
    }

    fn stmt_add(&mut self) -> Result<Stmt, String> {
        self.eat(); // ADD
        // ADD a b TO c | ADD a b GIVING d | ADD a TO b GIVING d
        let end = self.scan_arith_end(&["TO", "GIVING"]);
        let (operands, target) = self.arithmetic_operands(&end)?;
        if end == "GIVING" {
            // bare form: target is the GIVING destination, seeds from zero
            let rounded = self.eat_rounded();
            return Ok(Stmt::Add { operands, base: None, into: target, rounded });
        }
        let into = self.eat_giving_target()?.unwrap_or_else(|| target.clone());
        let rounded = self.eat_rounded();
        Ok(Stmt::Add { operands, base: Some(target), into, rounded })
    }

    /// Consume a trailing ROUNDED clause (COBOL rounds the result to the
    /// decimal places of the receiving field).
    fn eat_rounded(&mut self) -> bool {
        if self.at_word("ROUNDED") {
            self.eat();
            true
        } else {
            false
        }
    }

    /// SET <idx> TO <item> | SET <idx> UP BY <item> | SET <idx> DOWN BY <item>
    /// Desugars to MOVE / ADD / SUBTRACT on the (numeric) index variable.
    fn stmt_set(&mut self) -> Result<Stmt, String> {
        self.eat(); // SET
        let var = match self.eat() {
            Tok::Word(w) => w,
            t => return Err(self.perr(format!("expected index name after SET, found {:?}", t))),
        };
        if self.at_word("UP") || self.at_word("DOWN") {
            let up = self.at_word("UP");
            self.eat();
            self.eat_word("BY")?;
            let n = match self.item()? {
                Item::Num(v) => Operand::Num(v),
                Item::Var(v) => Operand::Var(v),
                other => {
                    return Err(self.perr(format!(
                        "SET UP/DOWN BY requires a numeric operand, found {:?}", other)))
                }
            };
            Ok(if up {
                Stmt::Add {
                    operands: vec![n],
                    base: Some(var.clone()),
                    into: var,
                    rounded: false,
                }
            } else {
                Stmt::Subtract {
                    operands: vec![n],
                    base: Some(var.clone()),
                    into: var,
                    rounded: false,
                }
            })
        } else {
            self.eat_word("TO")?;
            let src = self.item()?;
            match src {
                Item::Num(_) | Item::Var(_) => Ok(Stmt::Move { src, dst: var, sub: None }),
                Item::Hex(_) => Err(self.perr(format!(
                    "SET target '{}' is numeric; a hex literal is not valid here", var))),
                Item::Str(s) => Err(self.perr(format!(
                    "SET target '{}' is numeric; string literal {:?} is not valid",
                    var, s))),
                Item::Sub(..) => Err(self.perr(
                    "SET TO requires a literal or variable, not a subscripted item".into())),
            }
        }
    }

    fn stmt_subtract(&mut self) -> Result<Stmt, String> {
        self.eat(); // SUBTRACT
        // SUBTRACT a FROM b | SUBTRACT a b GIVING c | SUBTRACT a FROM b GIVING c
        // (TO is also accepted for FROM as a convenience)
        let end = self.scan_arith_end(&["FROM", "TO", "GIVING"]);
        let (operands, target) = self.arithmetic_operands(&end)?;
        if end == "GIVING" {
            let rounded = self.eat_rounded();
            return Ok(Stmt::Subtract { operands, base: None, into: target, rounded });
        }
        let into = self.eat_giving_target()?.unwrap_or_else(|| target.clone());
        let rounded = self.eat_rounded();
        Ok(Stmt::Subtract { operands, base: Some(target), into, rounded })
    }

    fn stmt_compute(&mut self) -> Result<Stmt, String> {
        self.eat(); // COMPUTE
        let var = match self.eat() {
            Tok::Word(w) => w,
            t => return Err(self.perr(format!("expected target name, found {:?}", t))),
        };
        let sub = if matches!(self.peek(), Tok::LParen) {
            let mut idxs = Vec::new();
            while matches!(self.peek(), Tok::LParen) {
                self.eat();
                loop {
                    let e = self.expr()?;
                    idxs.push(e);
                    if matches!(self.peek(), Tok::Comma) {
                        self.eat();
                        continue;
                    }
                    break;
                }
                match self.eat() {
                    Tok::RParen => {}
                    t => return Err(self.perr(format!("expected ')' after subscript, found {:?}", t))),
                }
            }
            Some(idxs)
        } else {
            None
        };
        match self.peek() {
            Tok::Op(o) if o == "=" => { self.eat(); }
            _ => {
                if self.at_word("IS") { self.eat(); }
                if self.at_word("EQUAL") { self.eat(); }
                if self.at_word("TO") { self.eat(); }
            }
        }
        let expr = self.expr()?;
        let rounded = self.eat_rounded();
        Ok(Stmt::Compute { var, sub, expr, rounded })
    }

    fn expr(&mut self) -> Result<Expr, String> {
        let mut lhs = self.term()?;
        while let Tok::Op(o) = self.peek() {
            if o == "+" || o == "-" {
                let op = o.chars().next().unwrap();
                self.eat();
                let rhs = self.term()?;
                lhs = Expr::Bin { op, lhs: Box::new(lhs), rhs: Box::new(rhs) };
            } else {
                break;
            }
        }
        Ok(lhs)
    }

    fn term(&mut self) -> Result<Expr, String> {
        let mut lhs = self.factor()?;
        while let Tok::Op(o) = self.peek() {
            if o == "*" || o == "/" {
                let op = o.chars().next().unwrap();
                self.eat();
                let rhs = self.factor()?;
                lhs = Expr::Bin { op, lhs: Box::new(lhs), rhs: Box::new(rhs) };
            } else {
                break;
            }
        }
        Ok(lhs)
    }

    fn factor(&mut self) -> Result<Expr, String> {
        match self.peek() {
            Tok::LParen => {
                self.eat();
                let e = self.expr()?;
                if matches!(self.peek(), Tok::RParen) { self.eat(); }
                Ok(e)
            }
            Tok::Num(n) => { let n = *n; self.eat(); Ok(Expr::Num(n * 100)) }
            Tok::Dec(v) => { let v = *v; self.eat(); Ok(Expr::Num(v)) }
            Tok::Op(o) if o == "-" => {
                self.eat();
                let e = self.factor()?;
                Ok(Expr::Bin { op: '*', lhs: Box::new(Expr::Num(-1)), rhs: Box::new(e) })
            }
            Tok::Word(w) => {
                let w = w.clone();
                if FUNCS.contains(&w.as_str()) && matches!(self.peek_at(1), Tok::LParen) {
                    self.eat(); // function name
                    self.eat(); // (
                    let mut args = vec![self.expr()?];
                    while matches!(self.peek(), Tok::Comma) {
                        self.eat();
                        args.push(self.expr()?);
                    }
                    match self.eat() {
                        Tok::RParen => {}
                        t => {
                            return Err(self.perr(format!(
                                "expected ')' in call to {}, found {:?}", w, t
                            )))
                        }
                    }
                    return Ok(Expr::Call { name: w, args });
                }
                if matches!(self.peek_at(1), Tok::LParen) {
                    // subscripted reference: NAME(expr)
                    self.eat(); // name
                    let mut idxs = Vec::new();
                    while matches!(self.peek(), Tok::LParen) {
                        self.eat(); // (
                        loop {
                            let idx = self.expr()?;
                            idxs.push(idx);
                            if matches!(self.peek(), Tok::Comma) {
                                self.eat();
                                continue;
                            }
                            break;
                        }
                        match self.eat() {
                            Tok::RParen => {}
                            t => {
                                return Err(self.perr(format!(
                                    "expected ')' after subscript, found {:?}", t
                                )))
                            }
                        }
                    }
                    return Ok(Expr::Subscript { name: w, indexes: idxs });
                }
                self.eat();
                Ok(Expr::Var(w))
            }
            t => Err(self.perr(format!("expected expression, found {:?}", t))),
        }
    }

    fn cmp_op(&mut self) -> Result<CmpOp, String> {
        if let Tok::Op(o) = self.peek() {
            let o = o.clone();
            self.eat();
            return Ok(match o.as_str() {
                "=" => CmpOp::Eq,
                "<>" => CmpOp::Ne,
                "<" => CmpOp::Lt,
                "<=" => CmpOp::Le,
                ">" => CmpOp::Gt,
                ">=" => CmpOp::Ge,
                _ => return Err(self.perr(format!("bad operator '{}'", o))),
            });
        }
        if self.at_word("IS") || self.at_word("ARE") || self.at_word("EQUALS") {
            // peek ahead for word forms; 'EQUALS' consumed only if followed by TO
            if !self.at_word("EQUALS") {
                self.eat();
            }
        }
        if self.at_word("NOT") {
            self.eat();
            if self.at_word("EQUAL") || self.at_word("EQUALS") {
                self.eat();
                if self.at_word("TO") { self.eat(); }
                return Ok(CmpOp::Ne);
            }
            if self.at_word("GREATER") || self.at_word("MORE") {
                self.eat();
                if self.at_word("THAN") { self.eat(); }
                return Ok(CmpOp::Le);
            }
            if self.at_word("LESS") {
                self.eat();
                if self.at_word("THAN") { self.eat(); }
                return Ok(CmpOp::Ge);
            }
        }
        if self.at_word("GREATER") || self.at_word("MORE") {
            self.eat();
            if self.at_word("THAN") { self.eat(); }
            return Ok(CmpOp::Gt);
        }
        if self.at_word("LESS") {
            self.eat();
            if self.at_word("THAN") { self.eat(); }
            return Ok(CmpOp::Lt);
        }
        if self.at_word("EQUAL") || self.at_word("EQUALS") {
            self.eat();
            if self.at_word("TO") { self.eat(); }
            return Ok(CmpOp::Eq);
        }
        Err(self.perr(format!("expected comparison operator, found {:?}", self.peek())))
    }

    /// Parse a statement block, stopping at any of `stops` (keyword not
    /// consumed) or at '.' (consumed).
    fn stmt_block(&mut self, stops: &[&str]) -> Result<Vec<Stmt>, String> {
        let mut out = Vec::new();
        loop {
            if let Tok::Word(w) = self.peek() {
                if stops.contains(&w.as_str()) {
                    break;
                }
            }
            if matches!(self.peek(), Tok::Dot) {
                self.eat();
                break;
            }
            if matches!(self.peek(), Tok::Eof) {
                break;
            }
            let s = self.statement()?;
            out.push(s);
            if matches!(self.peek(), Tok::Dot) {
                self.eat();
                break;
            }
        }
        Ok(out)
    }

    fn stmt_if(&mut self) -> Result<Stmt, String> {
        self.eat(); // IF
        let cond = self.parse_cond_or()?;
        if self.at_word("THEN") {
            self.eat();
        }
        let then_body = self.stmt_block(&["ELSE", "END-IF"])?;
        let mut else_body = Vec::new();
        if self.at_word("ELSE") {
            self.eat();
            else_body = self.stmt_block(&["END-IF"])?;
        }
        // END-IF is optional for single-sentence inline IFs (ended by '.')
        self.eat_word("END-IF").ok();
        Ok(Stmt::If { cond, then_body, else_body })
    }

    fn stmt_perform(&mut self) -> Result<Stmt, String> {
        self.eat(); // PERFORM

        if self.at_word("UNTIL") {
            self.eat();
            let cond = self.parse_cond_or()?;
            let body = self.stmt_block(&["END-PERFORM"])?;
            self.eat_word("END-PERFORM").ok();
            return Ok(Stmt::PerformUntil { cond, body });
        }

        if let Tok::Num(n) = self.peek() {
            let n = *n;
            let next_is_times = matches!(self.peek_at(1), Tok::Word(w) if w == "TIMES" || w == "TIME");
            if next_is_times {
                self.eat();
                self.eat(); // TIMES
                let body = self.stmt_block(&["END-PERFORM"])?;
                self.eat_word("END-PERFORM")?;
                return Ok(Stmt::PerformTimes { count: n, body });
            }
        }

        // PERFORM paragraph-name
        match self.eat() {
            Tok::Word(w) => Ok(Stmt::PerformPara(w)),
            t => Err(self.perr(format!("unsupported PERFORM form, found {:?}", t))),
        }
    }

    fn stmt_multiply(&mut self) -> Result<Stmt, String> {
        self.eat(); // MULTIPLY
        let a = self.single_operand()?;
        let by = if self.at_word("BY") {
            self.eat();
            true
        } else if self.at_word("INTO") {
            self.eat();
            false
        } else {
            return Err(self.perr("expected BY or INTO in MULTIPLY".into()));
        };
        let b = self.single_operand()?;
        let giving = if self.at_word("GIVING") {
            self.eat();
            Some(self.name_after("GIVING")?)
        } else {
            None
        };
        let rounded = self.eat_rounded();
        Ok(Stmt::Multiply { a, b, by, giving, rounded })
    }

    fn stmt_divide(&mut self) -> Result<Stmt, String> {
        self.eat(); // DIVIDE
        let a = self.single_operand()?;
        let by = if self.at_word("BY") {
            self.eat();
            true
        } else if self.at_word("INTO") {
            self.eat();
            false
        } else {
            return Err(self.perr("expected BY or INTO in DIVIDE".into()));
        };
        let b = self.single_operand()?;
        let giving = if self.at_word("GIVING") {
            self.eat();
            Some(self.name_after("GIVING")?)
        } else {
            None
        };
        let rounded = self.eat_rounded();
        Ok(Stmt::Divide { a, b, by, giving, rounded })
    }

    fn stmt_evaluate(&mut self) -> Result<Stmt, String> {
        self.eat(); // EVALUATE
        let subject = if self.at_word("TRUE") {
            self.eat();
            None
        } else {
            Some(self.item()?)
        };
        let mut whens: Vec<(EvalWhen, Vec<Stmt>)> = Vec::new();
        let mut other: Vec<Stmt> = Vec::new();
        let mut have_other = false;
        while self.at_word("WHEN") {
            self.eat();
            if self.at_word("OTHER") {
                self.eat();
                if have_other {
                    return Err(self.perr("duplicate WHEN OTHER".into()));
                }
                have_other = true;
                other = self.stmt_block(&["WHEN", "END-EVALUATE"])?;
                continue;
            }
            let w = if subject.is_none() {
                // relational conditions joined by AND, or bare condition-name tests
                let mut pairs: Vec<(bool, Item, CmpOp, Item)> = Vec::new();
                let mut tests: Vec<(Item, bool)> = Vec::new();
                #[allow(unused_assignments)] // the loop always assigns before the first read
                let mut is_test = false;
                loop {
                    let mut not = false;
                    if self.at_word("NOT") && !self.not_cmp_follows() {
                        self.eat();
                        not = true;
                    }
                    let lhs = self.item()?;
                    if self.at_cmp_start() {
                        let op = self.cmp_op()?;
                        let rhs = self.item()?;
                        is_test = false;
                        pairs.push((not, lhs, op, rhs));
                    } else {
                        is_test = true;
                        tests.push((lhs, not));
                    }
                    if self.at_word("AND") {
                        self.eat();
                        continue;
                    }
                    break;
                }
                if is_test && !pairs.is_empty() {
                    return Err(self.perr("mixed condition forms in WHEN".into()));
                }
                if is_test {
                    EvalWhen::Test { items: tests }
                } else {
                    EvalWhen::Cond { pairs }
                }
            } else {
                let mut items = vec![self.item()?];
                while matches!(self.peek(), Tok::Comma) {
                    self.eat();
                    items.push(self.item()?);
                }
                EvalWhen::Values { items }
            };
            if self.at_word("THEN") {
                self.eat();
            }
            let body = self.stmt_block(&["WHEN", "END-EVALUATE"])?;
            whens.push((w, body));
        }
        // END-EVALUATE is optional when a '.' closed the sentence
        self.eat_word("END-EVALUATE").ok();
        Ok(Stmt::Evaluate { subject, whens, other })
    }

    fn stmt_string(&mut self) -> Result<Stmt, String> {
        self.eat(); // STRING
        let mut parts = Vec::new();
        while !self.at_word("INTO") {
            let src = self.item()?;
            let delim = self.parse_delim()?;
            parts.push(StringPart { src, delim });
            if parts.len() > 64 {
                return Err(self.perr("too many STRING parts".into()));
            }
        }
        self.eat_word("INTO")?;
        let into = self.name_after("INTO")?;
        Ok(Stmt::StringConcat { parts, into })
    }

    fn stmt_unstring(&mut self) -> Result<Stmt, String> {
        self.eat(); // UNSTRING
        let src = self.item()?;
        let default_delim = self.parse_delim()?;
        self.eat_word("INTO")?;
        let mut dests: Vec<(String, Option<Delim>)> = Vec::new();
        loop {
            let name = match self.eat() {
                Tok::Word(w) => w,
                t => return Err(self.perr(format!("expected destination name after INTO, found {:?}", t))),
            };
            let delim = self.parse_delim()?;
            dests.push((name, delim));
            // more destinations follow space-separated, or a fresh INTO
            if self.at_word("INTO") {
                self.eat();
                continue;
            }
            // stop at TALLYING, sentence end, or any statement keyword
            match self.peek() {
                Tok::Word(w) if !STMT_KEYWORDS.contains(&w.as_str()) => continue,
                Tok::Dot | Tok::Eof => break,
                _ => break,
            }
        }
        let tally = if self.at_word("TALLYING") {
            self.eat();
            self.eat_word("IN")?;
            Some(self.name_after("TALLYING IN")?)
        } else {
            None
        };
        Ok(Stmt::Unstring { src, default_delim, dests, tally })
    }

    fn stmt_inspect(&mut self) -> Result<Stmt, String> {
        self.eat(); // INSPECT
        let v = self.name_after("INSPECT")?;
        let tally = if self.at_word("TALLYING") {
            self.eat();
            let var = self.name_after("TALLYING")?;
            self.eat_word("FOR")?;
            let mode = self.parse_inspect_mode()?;
            let target = self.parse_inspect_target()?;
            Some(InspectFor { var, mode, target })
        } else {
            None
        };
        let replace = if self.at_word("REPLACING") {
            self.eat();
            let mode = self.parse_inspect_mode()?;
            let from = match self.eat() {
                Tok::StrLit(s) => s,
                t => return Err(self.perr(format!("bad REPLACING target, found {:?}", t))),
            };
            self.eat_word("BY")?;
            let to = match self.eat() {
                Tok::StrLit(s) => s,
                t => return Err(self.perr(format!("bad REPLACING target, found {:?}", t))),
            };
            Some(InspectReplace { mode, from, to })
        } else {
            None
        };
        if tally.is_none() && replace.is_none() {
            return Err(self.perr("INSPECT needs TALLYING and/or REPLACING".into()));
        }
        Ok(Stmt::Inspect { v, tally, replace })
    }
}

