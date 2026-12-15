// ============================== Byte-level encodings ==============================
//
// True storage encodings for REDEFINES byte groups: zoned decimal (ASCII
// digits with negative overpunch) and packed decimal (COMP-3 nibbles).
// These pure functions are the reference semantics: the VM calls them
// directly, and native.rs mirrors them in Cranelift IR (rt_pack / rt_unpack).
// Any change here MUST be mirrored there — the reference-output suite
// cross-checks the two backends byte for byte.

/// Encodings of a numeric WORKING-STORAGE item for byte-level REDEFINES
/// groups. `ndigits` = integer + decimal digits from the PIC clause.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NumSpec {
    pub ndigits: i32,
    pub dec: i32,
    pub signed: bool,
    pub comp3: bool,
}

impl NumSpec {
    /// Number of storage bytes the numeric form occupies.
    pub fn num_bytes(&self) -> i32 {
        if self.comp3 {
            // ceil((ndigits + 1) / 2): digits plus a sign nibble
            (self.ndigits.clamp(0, 18) + 2) / 2
        } else {
            self.ndigits.clamp(0, 18)
        }
    }
}

/// 10^i for 0 <= i <= 18; digit positions beyond that read as 0.
fn pow10(i: i64) -> i64 {
    match i {
        0..=18 => 10i64.pow(i as u32),
        _ => 1, // caller treats p >= 19 via digit_at's own guard
    }
}

/// Decimal digit at position `p` (0 = least significant) of `d`.
fn digit_at(d: i64, p: i64) -> i64 {
    if p < 0 || p >= 19 {
        0
    } else {
        (d / 10i64.pow(p as u32)) % 10
    }
}

/// abs(scaled), clamped to non-negative (wrapping edge on i64::MIN).
fn abs_scaled(scaled: i64) -> i64 {
    if scaled < 0 {
        scaled.checked_neg().unwrap_or(i64::MAX)
    } else {
        scaled
    }
}

/// The stored digit integer: abs(scaled) rescaled by the decimal point and
/// truncated to the low-order `nd` digits (overflowing high-order digits
/// are dropped, matching how fixed-width fields behave).
fn trunc_digits(scaled: i64, nd: i32, dec: i32) -> i64 {
    let a = abs_scaled(scaled);
    let shift = (2 - dec).max(0); // the VM's numeric form is scaled by 100
    let v = a / pow10(shift as i64);
    v % pow10(nd.clamp(0, 18) as i64)
}

/// Encode a scaled (x100) value into `ndigits` zoned decimal bytes.
///
/// Negative values (only when the PIC carried `S`) use the ASCII
/// overpunch convention on the LAST byte: digit 0 -> '{' (0x7B),
/// digits 1-9 -> 'A'-'I' (0x41-0x49). Unsigned PICs store the absolute
/// value as plain '0'-'9' (the sign is dropped).
pub fn encode_zoned(scaled: i64, spec: &NumSpec) -> Vec<u8> {
    let nd = spec.ndigits.clamp(0, 18) as usize;
    let d = trunc_digits(scaled, spec.ndigits, spec.dec);
    let neg = spec.signed && scaled < 0;
    let mut out = vec![0u8; nd];
    for i in 0..nd {
        let digit = digit_at(d, (nd - 1 - i) as i64);
        out[i] = if neg && i == nd - 1 {
            if digit == 0 { b'{' } else { b'A' + digit as u8 - 1 }
        } else {
            b'0' + digit as u8
        }
    }
    out
}

/// Decode zoned decimal bytes back to a scaled (x100) value.
///
/// STRICT: every one of the `ndigits` bytes must be '0'-'9', except the
/// last byte which may carry a negative overpunch ('{' or 'A'-'I').
/// Anything else (garbage, embedded spaces, non-ASCII) makes the whole
/// field decode to 0 — the same strictness as the historical
/// parse_number_str behavior for numeric stores.
pub fn decode_zoned(bytes: &[u8], spec: &NumSpec) -> i64 {
    let nd = spec.ndigits.clamp(0, 18) as usize;
    let mut d: i64 = 0;
    let mut neg = false;
    for i in 0..nd {
        let b = match bytes.get(i) {
            Some(&b) => b,
            None => return 0, // short field: garbage
        };
        let digit = if b.is_ascii_digit() {
            (b - b'0') as i64
        } else if i == nd - 1 {
            match b {
                b'{' => { neg = true; 0 }
                b'A'..=b'I' => { neg = true; (b - b'A' + 1) as i64 }
                _ => return 0,
            }
        } else {
            return 0;
        };
        d = d.saturating_mul(10).saturating_add(digit);
    }
    let v = d.saturating_mul(pow10((2 - spec.dec).max(0) as i64));
    if neg { -v } else { v }
}

/// Encode a scaled (x100) value into packed-decimal (COMP-3) bytes.
///
/// Nibble stream, most significant first: optional leading 0 nibble when
/// (ndigits + 1) is odd, then the `ndigits` digits, then the sign nibble
/// ('C' positive/unsigned, 'D' negative and PIC had S). Bytes are
/// big-endian nibble pairs; trailing high-order bits are zero-padded.
pub fn encode_comp3(scaled: i64, spec: &NumSpec) -> Vec<u8> {
    let nd = spec.ndigits.clamp(0, 18) as usize;
    let d = trunc_digits(scaled, spec.ndigits, spec.dec);
    let sign = if spec.signed && scaled < 0 { 0xD } else { 0xC };
    let stream_len = ((nd + 1) + 1) / 2 * 2; // even nibble count >= nd+1
    let bytes_n = stream_len / 2;
    let mut out = vec![0u8; bytes_n];
    for s in 0..stream_len {
        let nib = if s == stream_len - 1 {
            sign
        } else {
            // digit position counted from the right, skipping the pad nibble
            digit_at(d, (stream_len - 2 - s) as i64)
        };
        let byte_i = s / 2;
        if s % 2 == 0 {
            out[byte_i] = (nib as u8) << 4;
        } else {
            out[byte_i] |= nib as u8;
        }
    }
    out
}

/// Decode packed-decimal (COMP-3) bytes back to a scaled (x100) value.
/// The final nibble is the sign ('D' -> negative); leading pad nibbles
/// contribute nothing.
pub fn decode_comp3(bytes: &[u8], spec: &NumSpec) -> i64 {
    let nd = spec.ndigits.clamp(0, 18) as usize;
    let stream_len = ((nd + 1) + 1) / 2 * 2;
    let mut d: i64 = 0;
    for s in 0..stream_len - 1 {
        let byte = match bytes.get(s / 2) {
            Some(&b) => b,
            None => return 0,
        };
        let nib = if s % 2 == 0 { byte >> 4 } else { byte & 0xF };
        d = d.saturating_mul(10).saturating_add(nib as i64);
    }
    let neg = match bytes.get(stream_len / 2 - 1) {
        Some(&b) => (b & 0xF) == 0xD,
        None => false,
    };
    let v = d.saturating_mul(pow10((2 - spec.dec).max(0) as i64));
    if neg { -v } else { v }
}

/// Dispatch on the spec's encoding.
pub fn encode(scaled: i64, spec: &NumSpec) -> Vec<u8> {
    if spec.comp3 { encode_comp3(scaled, spec) } else { encode_zoned(scaled, spec) }
}

pub fn decode(bytes: &[u8], spec: &NumSpec) -> i64 {
    if spec.comp3 { decode_comp3(bytes, spec) } else { decode_zoned(bytes, spec) }
}

/// Latin-1 convention used throughout Ferrobol: the character with code
/// point 0xNN *is* byte NN (chars >= 0x80 would UTF-8-encode on display,
/// which is why byte-level output goes through hexstrs instead).
pub fn chars_to_bytes(s: &str) -> Vec<u8> {
    s.chars().map(|c| c as u8).collect()
}

pub fn bytes_to_chars(b: &[u8]) -> String {
    b.iter().map(|&x| x as char).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn z(nd: i32, dec: i32, signed: bool) -> NumSpec {
        NumSpec { ndigits: nd, dec, signed, comp3: false }
    }
    fn p(nd: i32, dec: i32, signed: bool) -> NumSpec {
        NumSpec { ndigits: nd, dec, signed, comp3: true }
    }

    #[test]
    fn zoned_basic_and_overpunch() {
        // values are SCALED by 100 throughout: 1250 = 12.50, -12300 = -123.00
        assert_eq!(encode_zoned(1250, &z(5, 2, false)), b"01250");
        assert_eq!(encode_zoned(-12300, &z(3, 0, true)), b"12C"); // 'C' = digit 3 negative
        assert_eq!(encode_zoned(0, &z(3, 0, true)), b"000");
        assert_eq!(encode_zoned(-100, &z(3, 0, true)), b"00A");   // -1.00 -> overpunch 'A'
        assert_eq!(encode_zoned(-10000, &z(3, 0, true)), b"10{");  // digit 0 -> '{'
        assert_eq!(encode_zoned(-4567, &z(4, 2, false)), b"4567"); // unsigned drops sign
        // round trips
        for (v, nd, dec, sg) in [
            (1250i64, 5, 2, false), (-12300, 3, 0, true), (-100, 3, 0, true),
            (-10000, 3, 0, true), (9900, 4, 0, true), (-9900, 4, 0, true),
            (0, 6, 2, true),
        ] {
            let s = z(nd, dec, sg);
            assert_eq!(decode_zoned(&encode_zoned(v, &s), &s), v, "rt {}", v);
        }
    }

    #[test]
    fn zoned_strict_garbage() {
        assert_eq!(decode_zoned(b"ZZ  ", &z(3, 0, true)), 0);
        assert_eq!(decode_zoned(b"1Z3", &z(3, 0, true)), 0); // overpunch mid-field is garbage
        assert_eq!(decode_zoned(b"12 ", &z(3, 0, true)), 0); // space mid-field is garbage
        // overpunch only on the last byte
        assert_eq!(decode_zoned(b"12C", &z(3, 0, true)), -12300);
        assert_eq!(decode_zoned(b"12{", &z(3, 0, true)), -12000); // '{' = digit 0, negative
        assert_eq!(decode_zoned(b"12 ", &z(4, 0, true)), 0);
    }

    #[test]
    fn packed_basic() {
        // S9(4) 1234 (scaled 123400) -> 0x01 0x23 0x4C
        assert_eq!(encode_comp3(123400, &p(4, 0, true)), vec![0x01, 0x23, 0x4C]);
        // S9(4) -567 -> 0x00 0x56 0x7D
        assert_eq!(encode_comp3(-56700, &p(4, 0, true)), vec![0x00, 0x56, 0x7D]);
        // S9(2) -7 -> odd nibble count gets a leading 0 pad: 0x00 0x7D
        assert_eq!(encode_comp3(-700, &p(2, 0, true)), vec![0x00, 0x7D]);
        // S9(3) 123 -> nd+1 = 4 nibbles, even, no pad: 1,2,3,C -> 0x12 0x3C
        assert_eq!(encode_comp3(12300, &p(3, 0, true)), vec![0x12, 0x3C]);
        // unsigned: sign nibble always C even for negative values
        assert_eq!(encode_comp3(-123400, &p(4, 0, false)), vec![0x01, 0x23, 0x4C]);
    }

    #[test]
    fn packed_round_trips() {
        for (v, nd, dec, sg) in [
            (123400i64, 4, 0, true), (-56700, 4, 0, true), (-700, 2, 0, true),
            (12300, 3, 0, true), (0, 4, 0, true), (9900, 4, 0, true),
            (-9900, 4, 0, true), (100i64, 1, 0, true), (-100, 1, 0, true),
            (1250, 5, 2, true), (-1234, 6, 3, true),
        ] {
            let s = p(nd, dec, sg);
            assert_eq!(decode_comp3(&encode_comp3(v, &s), &s), v, "rt {}", v);
        }
    }

    #[test]
    fn overflow_truncates_to_field() {
        // S9(3) can hold 3 digits; 12345 stores as 345 (high digits dropped)
        assert_eq!(encode_zoned(1234500, &z(3, 0, true)), b"345");
        let s = z(3, 0, true);
        assert_eq!(decode_zoned(&encode_zoned(1234500, &s), &s), 34500);
    }
}
