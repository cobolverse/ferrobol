// ============================== Lexer ==============================

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Word(String), // identifiers/keywords, upper-cased
    Num(i64),     // integer literal
    Dec(i64),     // decimal literal, already scaled by 100 (fixed point)
    StrLit(String),
    /// Hex literal `X'0123AB'` — the raw bytes between the quotes.
    /// Parsed at lex time so the AST sees the true storage bytes.
    Hex(Vec<u8>),
    Op(String), // + - * / = <> > < >= <=
    LParen,
    RParen,
    Comma,
    Dot,
    Eof,
}

fn is_digit(c: u8) -> bool {
    c.is_ascii_digit()
}
fn is_alnum_word(c: u8) -> bool {
    c.is_ascii_alphabetic() || c.is_ascii_digit() || c == b'-'
}

pub struct Lexer<'a> {
    src: &'a [u8],
    pos: usize,
    line: u32,
}

impl<'a> Lexer<'a> {
    pub fn new(src: &'a str) -> Self {
        Lexer { src: src.as_bytes(), pos: 0, line: 1 }
    }

    /// Tokenize. Returns one token plus the 1-based source line it starts
    /// on; the two vectors are parallel (last entry is `Tok::Eof`).
    pub fn run(mut self) -> Result<(Vec<Tok>, Vec<u32>), String> {
        let mut toks = Vec::new();
        let mut lines = Vec::new();
        loop {
            self.skip_ignorable();
            if self.pos >= self.src.len() {
                toks.push(Tok::Eof);
                lines.push(self.line);
                return Ok((toks, lines));
            }
            let c = self.src[self.pos];
            let before = toks.len();
            match c {
                b'"' | b'\'' => { toks.push(self.lex_string()?); }
                b';' => {
                    while self.pos < self.src.len() && self.src[self.pos] != b'\n' {
                        self.pos += 1;
                    }
                }
                b'0'..=b'9' => toks.push(self.lex_number()),
                b'a'..=b'z' | b'A'..=b'Z' => {
                    let w = self.lex_word();
                    // X'...' / X"..." hex literal: the X is immediately
                    // followed by a quote, distinguishing it from the PIC
                    // field type X(5) or a plain identifier.
                    if w == "X" && matches!(self.peek(0), Some(b'\'') | Some(b'"')) {
                        toks.push(self.lex_hex()?);
                    } else {
                        toks.push(Tok::Word(w));
                    }
                }
                b'(' => { self.pos += 1; toks.push(Tok::LParen); }
                b')' => { self.pos += 1; toks.push(Tok::RParen); }
                b',' => { self.pos += 1; toks.push(Tok::Comma); }
                b'.' => { self.pos += 1; toks.push(Tok::Dot); }
                b'+' | b'-' | b'*' | b'/' => {
                    self.pos += 1;
                    toks.push(Tok::Op((c as char).to_string()));
                }
                b'=' => { self.pos += 1; toks.push(Tok::Op("=".into())); }
                b'>' => {
                    if self.peek(1) == Some(b'=') { self.pos += 2; toks.push(Tok::Op(">=".into())); }
                    else { self.pos += 1; toks.push(Tok::Op(">".into())); }
                }
                b'<' => {
                    if self.peek(1) == Some(b'=') { self.pos += 2; toks.push(Tok::Op("<=".into())); }
                    else if self.peek(1) == Some(b'>') { self.pos += 2; toks.push(Tok::Op("<>".into())); }
                    else { self.pos += 1; toks.push(Tok::Op("<".into())); }
                }
                _ => {
                    return Err(format!("line {}: unexpected character {:?}", self.line, c as char))
                }
            }
            if toks.len() > before {
                lines.push(self.line);
            }
        }
    }

    fn peek(&self, off: usize) -> Option<u8> {
        self.src.get(self.pos + off).copied()
    }

    /// Index just after the last newline before pos (start of current line region),
    /// used to decide whether '*' begins a comment line.
    fn line_scan_from(&self) -> usize {
        match self.src[..self.pos].iter().rposition(|&c| c == b'\n') {
            Some(p) => p + 1,
            None => 0,
        }
    }

    fn skip_ignorable(&mut self) {
        loop {
            while self.pos < self.src.len() && (self.src[self.pos] as char).is_whitespace() {
                if self.src[self.pos] == b'\n' {
                    self.line += 1;
                }
                self.pos += 1;
            }
            // '*' is a comment only if everything before it on this line is
            // whitespace (classic COBOL comment-line convention)
            if self.pos < self.src.len() && self.src[self.pos] == b'*' {
                let only_ws_before = self.src[self.line_scan_from()..self.pos]
                    .iter()
                    .all(|&c| (c as char).is_whitespace());
                if only_ws_before {
                    while self.pos < self.src.len() && self.src[self.pos] != b'\n' {
                        self.pos += 1;
                    }
                    continue;
                }
            }
            break;
        }
    }

    /// Hex literal body: quoted digits, optional spaces between nibbles.
    /// Errors on an unterminated literal, an odd number of digits, or any
    /// non-hex character — all with line numbers.
    fn lex_hex(&mut self) -> Result<Tok, String> {
        let quote = self.src[self.pos];
        self.pos += 1;
        let start = self.pos;
        while self.pos < self.src.len() && self.src[self.pos] != quote {
            self.pos += 1;
        }
        if self.pos >= self.src.len() {
            return Err(format!("line {}: unterminated hex literal", self.line));
        }
        let raw = &self.src[start..self.pos];
        self.pos += 1; // closing quote
        let mut bytes = Vec::new();
        let mut hi: Option<u8> = None;
        for &c in raw {
            if c == b' ' || c == b'\t' {
                continue; // spaces inside hex literals are insignificant
            }
            let d = match c {
                b'0'..=b'9' => c - b'0',
                b'a'..=b'f' => c - b'a' + 10,
                b'A'..=b'F' => c - b'A' + 10,
                _ => return Err(format!(
                    "line {}: invalid hex digit {:?} in hex literal", self.line, c as char)),
            };
            match hi {
                None => hi = Some(d),
                Some(h) => { bytes.push(h * 16 + d); hi = None; }
            }
        }
        if hi.is_some() {
            return Err(format!(
                "line {}: hex literal has an odd number of digits", self.line));
        }
        Ok(Tok::Hex(bytes))
    }

    fn lex_string(&mut self) -> Result<Tok, String> {
        let quote = self.src[self.pos];
        self.pos += 1;
        let start = self.pos;
        while self.pos < self.src.len() && self.src[self.pos] != quote {
            self.pos += 1;
        }
        if self.pos >= self.src.len() {
            return Err(format!("line {}: unterminated string literal", self.line));
        }
        let s = String::from_utf8_lossy(&self.src[start..self.pos]).to_string();
        self.pos += 1;
        // doubled quote = escaped quote
        if self.peek(0) == Some(quote) {
            self.pos += 1;
            let _ = start;
            return self.lex_string();
        }
        Ok(Tok::StrLit(s))
    }

    fn lex_number(&mut self) -> Tok {
        let start = self.pos;
        while self.pos < self.src.len() && is_digit(self.src[self.pos]) {
            self.pos += 1;
        }
        // decimal literal: digits '.' digits
        if self.peek(0) == Some(b'.') && self.peek(1).map_or(false, is_digit) {
            self.pos += 1;
            while self.pos < self.src.len() && is_digit(self.src[self.pos]) {
                self.pos += 1;
            }
        }
        let text = std::str::from_utf8(&self.src[start..self.pos]).unwrap();
        if text.contains('.') {
            // scaled by 100 fixed point
            let (ip, fp) = text.split_once('.').unwrap();
            let ipn: i64 = ip.parse().unwrap_or(0);
            // fraction: take up to 2 digits, right-pad with zeros ("5" -> "50")
            let fp_pad = if fp.len() >= 2 { fp[..2].to_string() } else { format!("{}0", fp) };
            let fpn: i64 = fp_pad.parse().unwrap_or(0);
            Tok::Dec(ipn * 100 + fpn)
        } else {
            match text.parse::<i64>() {
                Ok(n) => Tok::Num(n),
                Err(_) => Tok::Word(text.to_string()), // huge literal: treat as word
            }
        }
    }

    fn lex_word(&mut self) -> String {
        let start = self.pos;
        while self.pos < self.src.len() && is_alnum_word(self.src[self.pos]) {
            self.pos += 1;
        }
        String::from_utf8_lossy(&self.src[start..self.pos]).to_uppercase()
    }
}

