//! PICTURE strings: expand repetitions, classify, count.

use crate::ast::{PicCategory, Picture};

/// Expand `X(3)9(2)` to `XXX99`. Err for malformed repetition counts.
pub fn expand(text: &str) -> Result<String, String> {
    let cs: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c == '(' {
            let close = cs[i..]
                .iter()
                .position(|&x| x == ')')
                .map(|k| i + k)
                .ok_or("unclosed '(' in PICTURE")?;
            let num: String = cs[i + 1..close].iter().collect();
            let n: usize = num
                .trim()
                .parse()
                .map_err(|_| format!("bad repetition count '({})' in PICTURE", num))?;
            if n == 0 {
                return Err("repetition count 0 in PICTURE".into());
            }
            if n > 268_435_456 {
                return Err("repetition count too large in PICTURE".into());
            }
            let prev = out.pop().ok_or("PICTURE starts with a repetition count")?;
            for _ in 0..n {
                out.push(prev);
            }
            i = close + 1;
            continue;
        }
        out.push(c.to_ascii_uppercase());
        i += 1;
    }
    // CR and DB stay two characters
    Ok(out)
}

/// Analyse a PICTURE string. `currency` is the currency symbol in effect.
pub fn analyse(text: &str, currency: char) -> Result<Picture, String> {
    let ex = expand(text)?;
    let cur = currency.to_ascii_uppercase();
    let mut size = 0u32;
    let mut signed = false;
    let (mut n9, mut na, mut nx, mut nn, mut np, mut n1) = (0u32, 0, 0, 0, 0, 0);
    let mut edit_num = false; // Z * + - CR DB . , $ B 0 / E
    let mut edit_simple = false; // B 0 / (also allowed with X and A)
    let mut digits = 0u32;
    let mut scale: i32 = 0;
    let mut seen_v = false;
    let mut seen_point = false;
    let mut after_point = 0i32;
    let mut leading_p = 0i32;
    let mut trailing_p = 0i32;
    let mut float_char: Option<char> = None;
    let mut float_count = 0u32;
    let cs: Vec<char> = ex.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        match c {
            '9' => {
                n9 += 1;
                size += 1;
                digits += 1;
                if seen_v || seen_point {
                    after_point += 1;
                }
                if !seen_v && !seen_point && leading_p == 0 {
                    // P's before digits were leading; P's after count as trailing
                }
            }
            'A' => {
                na += 1;
                size += 1;
            }
            'X' => {
                nx += 1;
                size += 1;
            }
            'N' => {
                nn += 1;
                size += 1;
            }
            '1' => {
                n1 += 1;
                size += 1;
            }
            'S' => {
                if i != 0 {
                    return Err("S must be the first character of a PICTURE".into());
                }
                signed = true;
            }
            'V' => {
                if seen_v || seen_point {
                    return Err("more than one decimal point in PICTURE".into());
                }
                seen_v = true;
            }
            'P' => {
                np += 1;
                digits += 1;
                if n9 == 0 && !edit_num {
                    leading_p += 1;
                } else {
                    trailing_p += 1;
                }
            }
            'B' | '0' | '/' => {
                edit_simple = true;
                size += 1;
            }
            'Z' | '*' => {
                edit_num = true;
                size += 1;
                digits += 1;
                if seen_v || seen_point {
                    after_point += 1;
                }
            }
            '+' | '-' => {
                edit_num = true;
                size += 1;
                if float_char == Some(c) || (float_char.is_none() && cs.get(i + 1) == Some(&c)) {
                    float_char = Some(c);
                    float_count += 1;
                }
            }
            'C' if cs.get(i + 1) == Some(&'R') => {
                edit_num = true;
                size += 2;
                i += 1;
            }
            'D' if cs.get(i + 1) == Some(&'B') => {
                edit_num = true;
                size += 2;
                i += 1;
            }
            '.' | ',' => {
                edit_num = true;
                size += 1;
                if c == '.' {
                    if seen_v || seen_point {
                        return Err("more than one decimal point in PICTURE".into());
                    }
                    seen_point = true;
                }
            }
            'E' => {
                edit_num = true;
                size += 1;
            }
            ch if ch == cur || ch == '$' => {
                edit_num = true;
                size += 1;
                if float_char == Some(ch) || (float_char.is_none() && cs.get(i + 1) == Some(&ch)) {
                    float_char = Some(ch);
                    float_count += 1;
                }
            }
            other => return Err(format!("'{}' is not a PICTURE character", other)),
        }
        i += 1;
    }
    // floating insertion: n symbols give n-1 digit positions
    if float_count > 1 {
        digits += float_count - 1;
        if seen_v || seen_point {
            // the digits after the point were already counted by Z/9 only;
            // floating symbols after the point are rare, ignore
        }
    }
    if np > 0 {
        scale = if leading_p > 0 {
            (np + n9) as i32
        } else {
            after_point - trailing_p
        };
    } else {
        scale += after_point;
    }
    let alpha_like = na + nx;
    let category = if n1 > 0 {
        PicCategory::Boolean
    } else if nn > 0 {
        if edit_simple {
            PicCategory::NationalEdited
        } else {
            PicCategory::National
        }
    } else if alpha_like > 0 {
        if edit_num && !edit_simple {
            return Err("PICTURE mixes A/X with numeric editing".into());
        }
        if edit_simple {
            PicCategory::AlphanumericEdited
        } else if nx == 0 && n9 == 0 {
            PicCategory::Alphabetic
        } else {
            PicCategory::Alphanumeric
        }
    } else if edit_num || edit_simple || seen_point {
        PicCategory::NumericEdited
    } else if n9 > 0 || np > 0 {
        PicCategory::Numeric
    } else {
        return Err("PICTURE has no data characters".into());
    };
    if matches!(category, PicCategory::Alphanumeric | PicCategory::Alphabetic) {
        // 9 with X/A: an alphanumeric picture; digits/scale mean nothing
        digits = 0;
        scale = 0;
    }
    if category == PicCategory::Numeric && digits > 38 {
        return Err(format!("{} digits is more than the 38 COBOL allows", digits));
    }
    Ok(Picture {
        text: text.to_string(),
        expanded: ex,
        category,
        size,
        digits,
        scale,
        signed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric() {
        let p = analyse("S9(5)V99", '$').unwrap();
        assert_eq!(
            (p.category, p.size, p.digits, p.scale, p.signed),
            (PicCategory::Numeric, 7, 7, 2, true)
        );
        let p = analyse("99PPP", '$').unwrap();
        assert_eq!((p.digits, p.scale, p.size), (5, -3, 2));
        let p = analyse("PPP99", '$').unwrap();
        assert_eq!((p.digits, p.scale), (5, 5));
    }

    #[test]
    fn edited() {
        let p = analyse("$$,$$9.99-", '$').unwrap();
        assert_eq!(p.category, PicCategory::NumericEdited);
        assert_eq!(p.size, 10);
        assert_eq!(p.digits, 6);
        assert_eq!(p.scale, 2);
        let p = analyse("ZZ9.99CR", '$').unwrap();
        assert_eq!((p.size, p.digits), (8, 5));
        assert_eq!(analyse("XXBXX", '$').unwrap().category, PicCategory::AlphanumericEdited);
        assert_eq!(analyse("A(5)", '$').unwrap().category, PicCategory::Alphabetic);
        assert_eq!(analyse("X(10)", '$').unwrap().size, 10);
    }

    #[test]
    fn errors() {
        assert!(analyse("9(0)", '$').is_err());
        assert!(analyse("9V9V9", '$').is_err());
        assert!(analyse("9(39)", '$').is_err());
        assert!(analyse("Q", '$').is_err());
    }
}
