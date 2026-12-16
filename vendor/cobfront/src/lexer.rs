//! Text-words. One lexer serves the preprocessor and the parser: COPY and
//! REPLACE work on the same tokens the parser later reads.

use crate::diag::{Diagnostic, Pos};
use crate::source::SourceText;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum TokKind {
    /// A COBOL word (data name, keyword, paragraph name). `up` is uppercase.
    Word,
    /// Numeric literal, sign and decimal point included (`-12.5`, `+1.0E3`).
    Number,
    /// Alphanumeric/national/hex/boolean literal. `text` is as written
    /// (prefix and quotes); `value` is the content with doubled quotes undone.
    Literal,
    /// A PICTURE character-string.
    Pic,
    Period,
    LParen,
    RParen,
    Colon,
    /// `+ - * / ** = < > <= >= <> &`
    Op,
    /// `==`, the pseudo-text delimiter.
    Pseudo,
    /// `EXEC xxx ... END-EXEC`: `up` is the language (SQL, CICS), `value` the body.
    Exec,
    /// The free text after `AUTHOR.`, `REMARKS.` and friends.
    CommentEntry,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub kind: TokKind,
    /// As written.
    pub text: String,
    /// Uppercase text (words, numbers, ops); literal prefix for literals.
    pub up: String,
    /// Literal content (doubled quotes undone); EXEC body; comment-entry text.
    pub value: String,
    pub pos: Pos,
    /// Whitespace (or a line start) came right before this token. Partial-word
    /// replacement (`==:TAG:==`) glues tokens back together by it.
    pub ws: bool,
}

impl Token {
    pub fn is_word(&self, w: &str) -> bool {
        self.kind == TokKind::Word && self.up == w
    }
    pub fn is_op(&self, o: &str) -> bool {
        self.kind == TokKind::Op && self.text == o
    }
    /// Equality for COPY/REPLACE matching: words case-insensitively,
    /// everything else as written.
    pub fn same_text(&self, o: &Token) -> bool {
        if self.kind != o.kind {
            // a PICTURE string and the same text lexed as a word are one text-word
            let wordish = |k: TokKind| matches!(k, TokKind::Word | TokKind::Pic | TokKind::Number);
            return wordish(self.kind) && wordish(o.kind) && self.text.eq_ignore_ascii_case(&o.text);
        }
        match self.kind {
            TokKind::Word | TokKind::Pic | TokKind::Number => self.up == o.up,
            _ => self.text == o.text,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct LexOptions {
    /// `DECIMAL-POINT IS COMMA`: `1,5` is one and a half.
    pub decimal_comma: bool,
    /// Extension: `!=` is a relational operator (`<>`).
    pub bang_equals: bool,
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '-' || c == '_'
}

const LIT_PREFIXES: &[&str] = &["X", "Z", "N", "NX", "B", "BX", "H", "U", "UX", "G", "L"];
const COMMENT_PARAS: &[&str] = &[
    "AUTHOR",
    "INSTALLATION",
    "DATE-WRITTEN",
    "DATE-COMPILED",
    "SECURITY",
    "REMARKS",
];

/// Does a comment-entry end before the line starting at `i`?
fn line_starts_paragraph(cs: &[char], mut i: usize) -> bool {
    while i < cs.len() && cs[i] == ' ' {
        i += 1;
    }
    let st = i;
    while i < cs.len() && is_word_char(cs[i]) {
        i += 1;
    }
    let w: String = cs[st..i].iter().collect::<String>().to_ascii_uppercase();
    if COMMENT_PARAS.contains(&w.as_str()) || w == "PROGRAM-ID" || w == "FUNCTION-ID" || w == "CLASS-ID" {
        return true;
    }
    if ["IDENTIFICATION", "ID", "ENVIRONMENT", "DATA", "PROCEDURE"].contains(&w.as_str()) {
        while i < cs.len() && cs[i] == ' ' {
            i += 1;
        }
        let st2 = i;
        while i < cs.len() && is_word_char(cs[i]) {
            i += 1;
        }
        let w2: String = cs[st2..i].iter().collect::<String>().to_ascii_uppercase();
        return w2 == "DIVISION";
    }
    false
}

pub fn lex(src: &SourceText, opts: &LexOptions, diags: &mut Vec<Diagnostic>) -> Vec<Token> {
    let cs = &src.chars;
    let n = cs.len();
    let mut toks: Vec<Token> = Vec::new();
    let mut i = 0;
    let mut pic_next = false;
    let pos_at = |k: usize| -> Pos {
        if k < src.pos.len() {
            src.pos[k]
        } else {
            src.pos.last().copied().unwrap_or_default()
        }
    };
    let text = |a: usize, b: usize| -> String { cs[a..b].iter().collect() };
    let mk = |kind: TokKind, t: String, value: String, pos: Pos, ws: bool| -> Token {
        let up = match kind {
            TokKind::Literal | TokKind::Exec | TokKind::CommentEntry => String::new(),
            _ => t.to_uppercase(),
        };
        Token {
            kind,
            text: t,
            up,
            value,
            pos,
            ws,
        }
    };

    while i < n {
        let c = cs[i];
        if c == ' ' || c == '\n' || c == '\t' || c == '\r' || c == '\x0c' {
            i += 1;
            continue;
        }
        // a separator comma counts as a space: `T(I,5)` is `T(I 5)`, not one word `I5`
        let ws = i == 0
            || matches!(cs[i - 1], ' ' | '\n' | '\t' | '\r')
            || (cs[i - 1] == ',' || cs[i - 1] == ';') && !pic_next;
        let pos = pos_at(i);

        // separators that mean nothing (outside PICTURE strings and literals)
        if (c == ',' || c == ';') && !pic_next {
            i += 1;
            continue;
        }

        // PICTURE character-string
        if pic_next {
            let mut j = i;
            // a PICTURE string ends at a space (or a pseudo-text delimiter)
            while j < n && !matches!(cs[j], ' ' | '\n' | '\t') && !(cs[j] == '=' && j + 1 < n && cs[j + 1] == '=') {
                j += 1;
            }
            let word = text(i, j).to_ascii_uppercase();
            if word == "IS" {
                toks.push(mk(TokKind::Word, text(i, j), String::new(), pos, ws));
                i = j;
                continue;
            }
            let mut end = j;
            let mut period = false;
            while end > i && matches!(cs[end - 1], '.' | ',' | ';') {
                if cs[end - 1] == '.' {
                    period = true;
                }
                end -= 1;
                if end > i && period {
                    break;
                }
            }
            if end > i {
                toks.push(mk(TokKind::Pic, text(i, end), String::new(), pos, ws));
            }
            if period {
                toks.push(mk(TokKind::Period, ".".into(), String::new(), pos_at(end), false));
            }
            pic_next = false;
            i = j;
            continue;
        }

        // literals, with an optional prefix (X'..', N"..", Z'..')
        let lit_start = |k: usize| k < n && (cs[k] == '"' || cs[k] == '\'');
        let mut prefix_len = 0;
        if c.is_ascii_alphabetic() {
            let mut j = i;
            while j < n && cs[j].is_ascii_alphanumeric() && j - i < 3 {
                j += 1;
            }
            for k in (i + 1..=j).rev() {
                let p = text(i, k).to_ascii_uppercase();
                if LIT_PREFIXES.contains(&p.as_str()) && lit_start(k) {
                    prefix_len = k - i;
                    break;
                }
            }
        }
        if prefix_len > 0 || c == '"' || c == '\'' {
            let q = cs[i + prefix_len];
            let mut j = i + prefix_len + 1;
            let mut val = String::new();
            let mut closed = false;
            while j < n && cs[j] != '\n' {
                if cs[j] == q {
                    if j + 1 < n && cs[j + 1] == q {
                        val.push(q);
                        j += 2;
                        continue;
                    }
                    closed = true;
                    j += 1;
                    break;
                }
                val.push(cs[j]);
                j += 1;
            }
            if !closed {
                diags.push(Diagnostic::error(
                    pos,
                    "cobfront: literal not terminated before the end of the line",
                ));
            }
            let prefix = text(i, i + prefix_len).to_ascii_uppercase();
            let mut t = mk(TokKind::Literal, text(i, j), val, pos, ws);
            t.up = prefix;
            toks.push(t);
            i = j;
            continue;
        }

        // pseudo-text delimiter, operators, punctuation
        match c {
            '=' if i + 1 < n && cs[i + 1] == '=' => {
                toks.push(mk(TokKind::Pseudo, "==".into(), String::new(), pos, ws));
                i += 2;
                continue;
            }
            '(' => {
                toks.push(mk(TokKind::LParen, "(".into(), String::new(), pos, ws));
                i += 1;
                continue;
            }
            ')' => {
                toks.push(mk(TokKind::RParen, ")".into(), String::new(), pos, ws));
                i += 1;
                continue;
            }
            ':' => {
                toks.push(mk(TokKind::Colon, ":".into(), String::new(), pos, ws));
                i += 1;
                continue;
            }
            '&' | '=' => {
                toks.push(mk(TokKind::Op, c.to_string(), String::new(), pos, ws));
                i += 1;
                continue;
            }
            '!' if opts.bang_equals && i + 1 < n && cs[i + 1] == '=' => {
                toks.push(mk(TokKind::Op, "!=".into(), String::new(), pos, ws));
                i += 2;
                continue;
            }
            '<' | '>' => {
                let two = if i + 1 < n { Some(cs[i + 1]) } else { None };
                let t = match (c, two) {
                    ('<', Some('=')) => "<=",
                    ('>', Some('=')) => ">=",
                    ('<', Some('>')) => "<>",
                    _ => {
                        if c == '<' {
                            "<"
                        } else {
                            ">"
                        }
                    }
                };
                toks.push(mk(TokKind::Op, t.into(), String::new(), pos, ws));
                i += t.len();
                continue;
            }
            '*' => {
                if i + 1 < n && cs[i + 1] == '*' {
                    toks.push(mk(TokKind::Op, "**".into(), String::new(), pos, ws));
                    i += 2;
                } else {
                    toks.push(mk(TokKind::Op, "*".into(), String::new(), pos, ws));
                    i += 1;
                }
                continue;
            }
            '/' => {
                toks.push(mk(TokKind::Op, "/".into(), String::new(), pos, ws));
                i += 1;
                continue;
            }
            _ => {}
        }

        // numbers (optionally signed), words
        let dec = if opts.decimal_comma { ',' } else { '.' };
        let digit_at = |k: usize| k < n && cs[k].is_ascii_digit();
        let prev_opens = toks
            .last()
            .map(|t| matches!(t.kind, TokKind::LParen | TokKind::Colon))
            .unwrap_or(true);
        let signed_num = (c == '+' || c == '-')
            && (ws || prev_opens)
            && (digit_at(i + 1) || (i + 2 < n && cs[i + 1] == dec && digit_at(i + 2)));
        let bare_frac = c == dec && digit_at(i + 1) && ws;
        if c == '+' && !signed_num {
            toks.push(mk(TokKind::Op, "+".into(), String::new(), pos, ws));
            i += 1;
            continue;
        }
        // `-` right after a word or tag with no space before it starts a word
        // fragment (`:PFX:-NAME`); anything else unsigned is the operator
        if c == '-' && !signed_num && !(!ws && i + 1 < n && is_word_char(cs[i + 1])) {
            toks.push(mk(TokKind::Op, "-".into(), String::new(), pos, ws));
            i += 1;
            continue;
        }
        if signed_num || bare_frac || c.is_ascii_digit() {
            // try a numeric literal: [sign] digits [dec digits] [E [sign] digits]
            let mut j = i;
            if signed_num {
                j += 1;
            }
            while digit_at(j) {
                j += 1;
            }
            if j < n && cs[j] == dec && digit_at(j + 1) {
                j += 1;
                while digit_at(j) {
                    j += 1;
                }
                if j < n
                    && (cs[j] == 'E' || cs[j] == 'e')
                    && (digit_at(j + 1) || (j + 2 < n && (cs[j + 1] == '+' || cs[j + 1] == '-') && digit_at(j + 2)))
                {
                    j += 2;
                    while digit_at(j) {
                        j += 1;
                    }
                }
            }
            let word_follows = j < n && is_word_char(cs[j]);
            if !word_follows || signed_num || bare_frac {
                toks.push(mk(TokKind::Number, text(i, j), String::new(), pos, ws));
                i = j;
                continue;
            }
            // `100-START`, `1ST-TIME`: a word that starts with digits
        }
        if is_word_char(c) {
            let mut j = i;
            while j < n && is_word_char(cs[j]) {
                j += 1;
            }
            let t = text(i, j);
            let up = t.to_uppercase();
            if up == "EXEC" || up == "EXECUTE" {
                // EXEC SQL ... END-EXEC, kept whole
                let mut k = j;
                while k < n && matches!(cs[k], ' ' | '\n') {
                    k += 1;
                }
                let ls = k;
                while k < n && is_word_char(cs[k]) {
                    k += 1;
                }
                let lang = text(ls, k).to_uppercase();
                let body_start = k;
                let mut q: Option<char> = None;
                let mut end = None;
                let mut m = k;
                while m < n {
                    let ch = cs[m];
                    match q {
                        Some(qc) if ch == qc => q = None,
                        Some(_) => {}
                        None if ch == '"' || ch == '\'' => q = Some(ch),
                        None => {
                            if (ch == 'E' || ch == 'e')
                                && (m == 0 || !is_word_char(cs[m - 1]))
                                && m + 8 <= n
                                && text(m, m + 8).eq_ignore_ascii_case("END-EXEC")
                                && (m + 8 == n || !is_word_char(cs[m + 8]))
                            {
                                end = Some(m);
                                break;
                            }
                        }
                    }
                    m += 1;
                }
                if lang.is_empty() || end.is_none() {
                    diags.push(Diagnostic::error(
                        pos,
                        "cobfront: EXEC without a language or without END-EXEC",
                    ));
                    toks.push(mk(TokKind::Word, t, String::new(), pos, ws));
                    i = j;
                    continue;
                }
                let e = end.unwrap();
                let body = text(body_start, e).split_whitespace().collect::<Vec<_>>().join(" ");
                let mut tok = mk(TokKind::Exec, text(i, e + 8), body, pos, ws);
                tok.up = lang;
                toks.push(tok);
                i = e + 8;
                continue;
            }
            toks.push(mk(TokKind::Word, t, String::new(), pos, ws));
            if up == "PIC" || up == "PICTURE" {
                pic_next = true;
            }
            i = j;
            continue;
        }
        if c == '.' {
            toks.push(mk(TokKind::Period, ".".into(), String::new(), pos, ws));
            i += 1;
            // comment-entry after AUTHOR. / REMARKS. etc.
            let n_t = toks.len();
            if n_t >= 2 && toks[n_t - 2].kind == TokKind::Word && COMMENT_PARAS.contains(&toks[n_t - 2].up.as_str()) {
                let mut j = i;
                let body_start = i;
                loop {
                    while j < n && cs[j] != '\n' {
                        j += 1;
                    }
                    if j >= n || line_starts_paragraph(cs, j + 1) {
                        break;
                    }
                    j += 1;
                }
                let body = text(body_start, j.min(n)).trim().to_string();
                if !body.is_empty() {
                    let p = pos_at(body_start);
                    toks.push(mk(TokKind::CommentEntry, body.clone(), body, p, true));
                }
                i = j;
            }
            continue;
        }
        diags.push(Diagnostic::error(
            pos,
            format!("cobfront: unexpected character '{}'", c),
        ));
        i += 1;
    }
    toks
}

/// Lex a string that isn't from a file (replacement results). Positions are `pos`.
pub fn lex_str(s: &str, pos: Pos) -> Vec<Token> {
    let chars: Vec<char> = s.chars().collect();
    let st = SourceText {
        pos: vec![pos; chars.len()],
        chars,
        directives: vec![],
        formats: vec![],
    };
    let mut d = vec![];
    lex(&st, &LexOptions::default(), &mut d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::{read_source, ReadOptions, SourceFormat};

    fn kinds(s: &str) -> Vec<(TokKind, String)> {
        let mut d = vec![];
        let st = read_source(
            s,
            0,
            &ReadOptions {
                format: Some(SourceFormat::Free),
                ..Default::default()
            },
            &mut d,
        );
        let t = lex(&st, &LexOptions::default(), &mut d);
        assert!(d.is_empty(), "{:?}", d);
        t.into_iter().map(|t| (t.kind, t.text)).collect()
    }

    #[test]
    fn basics() {
        use TokKind::*;
        assert_eq!(
            kinds("05 A-B PIC S9(5)V99 VALUE -12.5. MOVE X'4142' TO B(1:2)."),
            vec![
                (Number, "05".into()),
                (Word, "A-B".into()),
                (Word, "PIC".into()),
                (Pic, "S9(5)V99".into()),
                (Word, "VALUE".into()),
                (Number, "-12.5".into()),
                (Period, ".".into()),
                (Word, "MOVE".into()),
                (Literal, "X'4142'".into()),
                (Word, "TO".into()),
                (Word, "B".into()),
                (LParen, "(".into()),
                (Number, "1".into()),
                (Colon, ":".into()),
                (Number, "2".into()),
                (RParen, ")".into()),
                (Period, ".".into()),
            ]
        );
    }

    #[test]
    fn words_numbers_ops() {
        use TokKind::*;
        assert_eq!(
            kinds("100-START. COMPUTE X = A ** 2 - 1, Y."),
            vec![
                (Word, "100-START".into()),
                (Period, ".".into()),
                (Word, "COMPUTE".into()),
                (Word, "X".into()),
                (Op, "=".into()),
                (Word, "A".into()),
                (Op, "**".into()),
                (Number, "2".into()),
                (Op, "-".into()),
                (Number, "1".into()),
                (Word, "Y".into()),
                (Period, ".".into()),
            ]
        );
    }

    #[test]
    fn pic_with_editing() {
        let k = kinds("05 A PIC $$,$$9.99-. 05 B PICTURE IS X(10).");
        assert_eq!(k[3], (TokKind::Pic, "$$,$$9.99-".into()));
        assert_eq!(k[4], (TokKind::Period, ".".into()));
        assert_eq!(k[9], (TokKind::Pic, "X(10)".into()));
    }

    #[test]
    fn literal_quotes_and_exec() {
        let mut d = vec![];
        let st = read_source(
            "DISPLAY 'IT''S' EXEC SQL SELECT 'END-EXEC' FROM T END-EXEC.",
            0,
            &ReadOptions {
                format: Some(SourceFormat::Free),
                ..Default::default()
            },
            &mut d,
        );
        let t = lex(&st, &LexOptions::default(), &mut d);
        assert_eq!(t[1].value, "IT'S");
        assert_eq!(t[2].kind, TokKind::Exec);
        assert_eq!(t[2].up, "SQL");
        assert_eq!(t[2].value, "SELECT 'END-EXEC' FROM T");
        assert_eq!(t[3].kind, TokKind::Period);
    }

    #[test]
    fn comment_entry() {
        let k = kinds("IDENTIFICATION DIVISION.\nPROGRAM-ID. X.\nAUTHOR. O'BRIEN, 1987.\nDATA DIVISION.");
        assert!(k.contains(&(TokKind::CommentEntry, "O'BRIEN, 1987.".into())));
        assert_eq!(k.last().unwrap().1, ".");
    }
}
