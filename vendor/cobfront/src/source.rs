//! Reference format: turns the lines of a source file into one stream of
//! program text, with a position for every character.
//!
//! Fixed format: columns 1-6 are the sequence area (ignored), column 7 the
//! indicator (`*` `/` comment, `D` debugging line, `-` continuation, `$` a
//! Micro Focus directive), columns 8-72 the program text, and 73 on are
//! ignored. Variable format is fixed format without the column-72 limit.
//! Free format is the whole line. `*>` starts a comment anywhere outside a
//! literal, in every format.
//!
//! Continuation lines are resolved here: a continued literal keeps the
//! previous line's text up to column 72 (trailing spaces included, which is
//! what every compiler does and what everybody forgets), and a continued word
//! is glued to the previous line's last word.

use crate::diag::{Diagnostic, Pos};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum SourceFormat {
    Fixed,
    Free,
    Variable,
}

/// A compiler directive line: `>>SOURCE FORMAT FREE`, `$SET ...`, `>>TURN ...`.
/// Recorded for tools that care (a Micro Focus migration linter does).
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Directive {
    pub text: String,
    pub pos: Pos,
}

#[derive(Debug, Clone, Copy)]
pub struct ReadOptions {
    /// `None` guesses from the text (see [`detect_format`]).
    pub format: Option<SourceFormat>,
    /// Treat `D` lines (and `>>D`) as code: `WITH DEBUGGING MODE`.
    pub debugging_lines: bool,
    pub tab_width: usize,
    /// Extensions (see [`crate::ext::Extensions`]): `*` comment lines in any column.
    pub star_comment_any_column: bool,
    /// Extension: a guessed fixed format is read without the column-72 limit.
    pub no_column_72: bool,
    /// Extension: `--` comments.
    pub dash_comments: bool,
}

impl Default for ReadOptions {
    fn default() -> Self {
        ReadOptions {
            format: None,
            debugging_lines: false,
            tab_width: 8,
            star_comment_any_column: false,
            no_column_72: false,
            dash_comments: false,
        }
    }
}

/// Program text with one position per character. Logical lines are
/// separated by `'\n'`.
#[derive(Debug, Clone, Default)]
pub struct SourceText {
    pub chars: Vec<char>,
    pub pos: Vec<Pos>,
    pub directives: Vec<Directive>,
    /// The format from each line on: (line, format). The first entry is line 0.
    pub formats: Vec<(u32, SourceFormat)>,
}

impl SourceText {
    fn push(&mut self, c: char, p: Pos) {
        self.chars.push(c);
        self.pos.push(p);
    }
}

/// Source files are usually ASCII, sometimes Latin-1 or CP1252 (and the
/// bytes in literals matter), occasionally UTF-8. Valid UTF-8 is taken as
/// such; anything else is read one byte per character.
pub fn decode(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    }
}

fn expand_tabs(line: &str, width: usize) -> Vec<char> {
    let mut out = Vec::with_capacity(line.len());
    for c in line.chars() {
        if c == '\t' {
            let w = width.max(1);
            let n = w - (out.len() % w);
            out.extend(std::iter::repeat_n(' ', n));
        } else {
            out.push(c);
        }
    }
    out
}

const INDICATORS: &[char] = &[' ', '*', '/', '-', 'D', 'd', '$'];

/// Guess the format: fixed, unless some non-comment line has something in
/// column 7 that is not an indicator (free-format code starting in column 1,
/// such as `IDENTIFICATION DIVISION.`, has a letter there).
pub fn detect_format(text: &str) -> SourceFormat {
    let mut seen = 0;
    for raw in text.lines() {
        let line = expand_tabs(raw.trim_end_matches('\r'), 8);
        let trimmed: String = line.iter().collect::<String>().trim_start().to_string();
        if trimmed.is_empty() {
            continue;
        }
        let up = trimmed.to_ascii_uppercase();
        if up.starts_with(">>SOURCE") || up.starts_with(">> SOURCE") {
            // the file says so itself; the reader will switch when it gets there
            let free = up.contains("FREE");
            let first_code = seen == 0;
            if first_code {
                return if free { SourceFormat::Free } else { SourceFormat::Fixed };
            }
        }
        if trimmed.starts_with("*>") || trimmed.starts_with(">>") {
            continue;
        }
        seen += 1;
        if line.len() >= 7 && !INDICATORS.contains(&line[6]) {
            return SourceFormat::Free;
        }
        // code before column 8 with a blank indicator still fits fixed format
        if seen > 200 {
            break;
        }
    }
    SourceFormat::Fixed
}

/// Where a `*>` comment starts in `s`, given the quote state at its start.
fn comment_start(s: &[char], mut q: Option<char>) -> Option<usize> {
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        match q {
            Some(qc) => {
                if c == qc {
                    q = None;
                }
            }
            None => {
                if c == '"' || c == '\'' {
                    q = Some(c);
                } else if c == '*' && i + 1 < s.len() && s[i + 1] == '>' {
                    return Some(i);
                }
            }
        }
        i += 1;
    }
    None
}

/// Extension: where a `--` comment starts (at the line start or after a
/// space, outside literals).
fn dash_comment_start(s: &[char]) -> Option<usize> {
    let mut q: Option<char> = None;
    for i in 0..s.len() {
        let c = s[i];
        match q {
            Some(qc) if c == qc => q = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => q = Some(c),
            None => {
                if c == '-' && s.get(i + 1) == Some(&'-') && (i == 0 || s[i - 1] == ' ') {
                    return Some(i);
                }
            }
        }
    }
    None
}

/// The quote state after scanning `s` from state `q`.
fn quote_state(s: &[char], mut q: Option<char>) -> Option<char> {
    for &c in s {
        match q {
            Some(qc) if c == qc => q = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => q = Some(c),
            None => {}
        }
    }
    q
}

/// What a directive does to the reader.
enum DirectiveEffect {
    None,
    Format(SourceFormat),
    DebugLine(usize), // >>D: code starts at this offset in the directive text
}

fn directive_effect(text: &str) -> Result<DirectiveEffect, String> {
    let up = text.to_ascii_uppercase();
    if up.starts_with('$') {
        // Micro Focus: $SET SOURCEFORMAT"FREE" / SOURCEFORMAT(FIXED) / SOURCEFORMAT "VARIABLE"
        if let Some(k) = up.find("SOURCEFORMAT") {
            let rest = &up[k + "SOURCEFORMAT".len()..];
            let val: String = rest
                .trim_start_matches([' ', '"', '\'', '('])
                .chars()
                .take_while(|c| c.is_ascii_alphabetic())
                .collect();
            return Ok(match val.as_str() {
                "FREE" => DirectiveEffect::Format(SourceFormat::Free),
                "FIXED" => DirectiveEffect::Format(SourceFormat::Fixed),
                "VARIABLE" => DirectiveEffect::Format(SourceFormat::Variable),
                _ => DirectiveEffect::None,
            });
        }
        return Ok(DirectiveEffect::None);
    }
    let body = up.trim_start_matches(">>").trim_start();
    let mut words = body.split_whitespace();
    let first = words.next().unwrap_or("");
    match first {
        "SOURCE" => {
            for w in words {
                match w.trim_end_matches('.') {
                    "FREE" => return Ok(DirectiveEffect::Format(SourceFormat::Free)),
                    "FIXED" => return Ok(DirectiveEffect::Format(SourceFormat::Fixed)),
                    "VARIABLE" => return Ok(DirectiveEffect::Format(SourceFormat::Variable)),
                    _ => {}
                }
            }
            Err("cobfront: >>SOURCE without FREE, FIXED or VARIABLE".into())
        }
        "D" => {
            let off = text.to_ascii_uppercase().find('D').unwrap_or(2) + 1;
            Ok(DirectiveEffect::DebugLine(off))
        }
        "IF" | "ELIF" | "ELSE" | "END-IF" | "DEFINE" | "EVALUATE" | "WHEN" | "END-EVALUATE" | "SET" => {
            if first == "SET" && !body.contains("CONSTANT") {
                return Ok(DirectiveEffect::None);
            }
            Err(format!(
                "cobfront: conditional compilation (>>{}) is not supported yet (ROADMAP: directives); \
                 preprocess with cobc -E first",
                first
            ))
        }
        _ => Ok(DirectiveEffect::None),
    }
}

/// Read one source file into program text.
pub fn read_source(text: &str, file: u32, opts: &ReadOptions, diags: &mut Vec<Diagnostic>) -> SourceText {
    let mut fmt = opts.format.unwrap_or_else(|| match detect_format(text) {
        SourceFormat::Fixed if opts.no_column_72 => SourceFormat::Variable,
        f => f,
    });
    let mut out = SourceText::default();
    out.formats.push((0, fmt));
    // continuation state: quote open at the end of the last code line, and
    // where that line's text area ended
    let mut open_q: Option<char> = None;
    let mut have_code = false;
    let mut last_end_col: u32 = 7;
    let mut last_line: u32 = 0;
    let mut last_fmt = fmt;

    for (ln0, raw) in text.split('\n').enumerate() {
        let ln = ln0 as u32 + 1;
        let raw = raw.trim_end_matches('\r');
        let line = expand_tabs(raw, opts.tab_width);
        let p = |col: usize| Pos {
            file,
            line: ln,
            col: col as u32 + 1,
        };

        let first_nb = line.iter().position(|c| *c != ' ');
        let Some(fi) = first_nb else { continue };
        if opts.star_comment_any_column
            && line[fi] == '*'
            && line.get(fi + 1) != Some(&'>')
            && (fmt == SourceFormat::Free || fi >= 7)
        {
            continue;
        }

        // directives
        let is_dir = match fmt {
            SourceFormat::Free => (line[fi] == '>' && line.get(fi + 1) == Some(&'>')) || (line[fi] == '$' && fi == 0),
            _ => {
                (fi >= 6 && line[fi] == '>' && line.get(fi + 1) == Some(&'>'))
                    || (line.len() > 6 && line[6] == '$' && fi >= 6)
            }
        };
        if is_dir {
            let start = fi;
            let mut dtext: Vec<char> = line[start..].to_vec();
            if let Some(c) = comment_start(&dtext, None) {
                dtext.truncate(c);
            }
            let dstr: String = dtext.iter().collect::<String>().trim_end().to_string();
            out.directives.push(Directive {
                text: dstr.clone(),
                pos: p(start),
            });
            match directive_effect(&dstr) {
                Ok(DirectiveEffect::Format(f)) => {
                    fmt = f;
                    out.formats.push((ln, f));
                }
                Ok(DirectiveEffect::None) => {}
                Ok(DirectiveEffect::DebugLine(off)) => {
                    if opts.debugging_lines {
                        let code: Vec<char> = dtext[off.min(dtext.len())..].to_vec();
                        if !out.chars.is_empty() {
                            out.push('\n', p(start));
                        }
                        for (k, c) in code.iter().enumerate() {
                            out.push(*c, p(start + off + k));
                        }
                        open_q = quote_state(&code, None);
                        have_code = true;
                        last_line = ln;
                        last_end_col = (start + dtext.len()) as u32;
                        last_fmt = fmt;
                    }
                }
                Err(m) => diags.push(Diagnostic::error(p(start), m)),
            }
            continue;
        }

        // the text area of this line, and whether it continues the last one
        let (area_start, area, cont) = match fmt {
            SourceFormat::Free => {
                if line[fi] == '*' && line.get(fi + 1) == Some(&'>') {
                    continue;
                }
                (0usize, line.clone(), false)
            }
            SourceFormat::Fixed | SourceFormat::Variable => {
                if line.len() <= 6 {
                    continue; // sequence number only
                }
                let ind = line[6];
                let end = if fmt == SourceFormat::Fixed {
                    line.len().min(72)
                } else {
                    line.len()
                };
                let area: Vec<char> = if end > 7 { line[7..end].to_vec() } else { Vec::new() };
                match ind {
                    ' ' => (7, area, false),
                    '*' | '/' => continue,
                    'D' | 'd' => {
                        if opts.debugging_lines {
                            (7, area, false)
                        } else {
                            continue;
                        }
                    }
                    '-' => (7, area, true),
                    other => {
                        diags.push(Diagnostic::error(
                            p(6),
                            format!(
                                "cobfront: invalid indicator '{}' in column 7; is this free-format source? \
                                 (use --free or >>SOURCE FORMAT FREE)",
                                other
                            ),
                        ));
                        (7, area, false)
                    }
                }
            }
        };

        if !cont {
            // drop a floating comment, then append as a new logical line
            let mut area = area;
            if let Some(c) = comment_start(&area, None) {
                area.truncate(c);
            }
            if opts.dash_comments {
                if let Some(c) = dash_comment_start(&area) {
                    area.truncate(c);
                }
            }
            if area.iter().all(|c| *c == ' ') {
                continue;
            }
            if !out.chars.is_empty() {
                out.push('\n', p(area_start));
            }
            for (k, c) in area.iter().enumerate() {
                out.push(*c, p(area_start + k));
            }
            // trailing spaces of a line ending in an open literal belong to it
            open_q = quote_state(&area, None);
            have_code = true;
            last_line = ln;
            last_end_col = (area_start + area.len()) as u32;
            last_fmt = fmt;
            continue;
        }

        // continuation line
        let Some(nb) = area.iter().position(|c| *c != ' ') else {
            continue;
        };
        if !have_code {
            diags.push(Diagnostic::error(
                p(6),
                "cobfront: continuation line with nothing to continue",
            ));
            continue;
        }
        match open_q {
            Some(q) => {
                // pad the previous line's literal out to column 72 (also
                // when `no_column_72` lets lines run past it: a short line
                // still ends at 72, as in cobc)
                if last_fmt == SourceFormat::Fixed || (last_fmt == SourceFormat::Variable && opts.no_column_72) {
                    let mut col = last_end_col;
                    while col < 72 {
                        out.push(
                            ' ',
                            Pos {
                                file,
                                line: last_line,
                                col: col + 1,
                            },
                        );
                        col += 1;
                    }
                }
                let c0 = area[nb];
                if c0 != '"' && c0 != '\'' {
                    diags.push(Diagnostic::error(
                        p(7 + nb),
                        "cobfront: a continued literal must resume with a quote on the continuation line",
                    ));
                }
                let rest: Vec<char> = if c0 == '"' || c0 == '\'' {
                    area[nb + 1..].to_vec()
                } else {
                    area[nb..].to_vec()
                };
                let mut rest = rest;
                // the comment can only start after the literal closes
                let q_after_lit = {
                    let mut st = Some(q);
                    let mut cut = None;
                    let mut i = 0;
                    while i < rest.len() {
                        let c = rest[i];
                        match st {
                            Some(qc) if c == qc => st = None,
                            Some(_) => {}
                            None => {
                                if c == '"' || c == '\'' {
                                    st = Some(c)
                                } else if c == '*' && rest.get(i + 1) == Some(&'>') {
                                    cut = Some(i);
                                    break;
                                }
                            }
                        }
                        i += 1;
                    }
                    if let Some(c) = cut {
                        rest.truncate(c);
                    }
                    st
                };
                let base = 7 + nb + 1;
                for (k, c) in rest.iter().enumerate() {
                    out.push(*c, p(base + k));
                }
                open_q = q_after_lit;
                last_end_col = (base + rest.len()) as u32;
            }
            None => {
                // a continued word: glue to the end of the previous line
                while matches!(out.chars.last(), Some(' ')) {
                    out.chars.pop();
                    out.pos.pop();
                }
                let mut rest: Vec<char> = area[nb..].to_vec();
                if let Some(c) = comment_start(&rest, None) {
                    rest.truncate(c);
                }
                for (k, c) in rest.iter().enumerate() {
                    out.push(*c, p(7 + nb + k));
                }
                open_q = quote_state(&rest, None);
                last_end_col = (7 + nb + rest.len()) as u32;
            }
        }
        last_line = ln;
        last_fmt = fmt;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(s: &str, f: SourceFormat) -> String {
        let mut d = vec![];
        let st = read_source(
            s,
            0,
            &ReadOptions {
                format: Some(f),
                ..Default::default()
            },
            &mut d,
        );
        assert!(d.is_empty(), "{:?}", d);
        st.chars.iter().collect()
    }

    #[test]
    fn fixed_areas_and_comments() {
        let src = "000100 IDENTIFICATION DIVISION.                                         SEQ00001\n\
                   000200*COMMENT\n\
                   000300 PROGRAM-ID. X. *> floating\n";
        assert_eq!(
            read(src, SourceFormat::Fixed),
            "IDENTIFICATION DIVISION.                                         \nPROGRAM-ID. X. "
        );
    }

    #[test]
    fn literal_continuation_pads_to_72() {
        let src = "           DISPLAY \"AB\n      -    \"CD\"\n";
        let t = read(src, SourceFormat::Fixed);
        assert_eq!(t, format!("    DISPLAY \"AB{}CD\"", " ".repeat(72 - 22)));
    }

    #[test]
    fn literal_continuation_pads_to_72_without_column_72_limit() {
        let src = "           DISPLAY \"AB\n      -    \"CD\"\n";
        let opts = ReadOptions {
            no_column_72: true,
            ..Default::default()
        };
        let mut d = vec![];
        let t: String = read_source(src, 0, &opts, &mut d).chars.iter().collect();
        assert_eq!(t, format!("    DISPLAY \"AB{}CD\"", " ".repeat(72 - 22)));
    }

    #[test]
    fn word_continuation() {
        let src = "           DISP\n      -    LAY 'X'\n";
        assert_eq!(read(src, SourceFormat::Fixed), "    DISPLAY 'X'");
    }

    #[test]
    fn detects_free() {
        assert_eq!(
            detect_format("IDENTIFICATION DIVISION.\nPROGRAM-ID. X.\n"),
            SourceFormat::Free
        );
        assert_eq!(detect_format("       IDENTIFICATION DIVISION.\n"), SourceFormat::Fixed);
    }

    #[test]
    fn source_directive_switches() {
        let src = "       >>SOURCE FORMAT FREE\nDISPLAY 'X' *> c\n";
        let mut d = vec![];
        let st = read_source(
            src,
            0,
            &ReadOptions {
                format: Some(SourceFormat::Fixed),
                ..Default::default()
            },
            &mut d,
        );
        assert_eq!(st.chars.iter().collect::<String>(), "DISPLAY 'X' ");
        assert_eq!(st.directives.len(), 1);
    }
}
