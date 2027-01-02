use crate::ast::{CmpOp, Item, Usage};
use crate::ast::{pow10, rescale};
use crate::bytecode::{Compiled, Cond88Def, Ins, NO_END, NO_STATUS, NUMVAL_PLACES, StrDelim, StrSrc, VarDecl};
use crate::{bytes, emit_bytes, emit_out};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read as _, Write as _};

// ============================== Runtime ==============================

#[derive(Debug, Clone)]
pub enum Value {
    Num(i64), // scaled by 100
    Str(String),
}

/// One shadow-call frame. `Para` is a plain paragraph call (PERFORM);
/// `Unit` is a CALL to another program unit in the same file, carrying the
/// argument bindings (caller slot, callee slot, writeback) so BY REFERENCE
/// arguments copy back into the caller's fields on return.
/// `end` is the paragraph-ending `Ret` that returns from the frame
/// (`Compiled::ends_at`).
enum Frame {
    Para { ret: usize, end: usize },
    Unit { ret: usize, end: usize, binds: Vec<(usize, usize, bool)> },
}

/// Shadow-call depth limit, matching the native backend's fixed 8192-entry
/// callstack. Guards against runaway CALL recursion.
pub const CALL_LIMIT: usize = 8192;

pub struct VM<'a> {
    comp: &'a Compiled,
    stack: Vec<Value>,
    callstack: Vec<Frame>,
    /// Working storage, laid out as `VarDecl::off`/`size` say: every
    /// slot's value lives in its bytes, so group items, tables of records
    /// and REDEFINES see each other's changes.
    mem: Vec<u8>,
    files: HashMap<usize, (File, Vec<u8>)>, // file-table slot -> open handle, bytes read ahead
    /// C functions already looked up, by strs index of their name.
    cfuns: HashMap<usize, usize>,
    pc: usize,
}

/// A number at `dec_digits` decimal places as text: its integer part
/// zero-padded to `int_digits`, a point and its decimal places, a leading
/// `-` when negative.
pub fn format_num(n: i64, dec_digits: i32, int_digits: i32) -> String {
    let neg = n < 0;
    let a = n.unsigned_abs();
    let dec = dec_digits.clamp(0, 19) as u32;
    let p = 10u64.pow(dec);
    let (ip, fp) = (a / p, a % p);
    let mut s = String::new();
    if neg {
        s.push('-');
    }
    let ip_s = ip.to_string();
    if (ip_s.len() as i32) < int_digits && int_digits > 0 {
        s.push_str(&"0".repeat(int_digits as usize - ip_s.len()));
    }
    s.push_str(&ip_s);
    if dec > 0 {
        s.push('.');
        s.push_str(&format!("{:0width$}", fp, width = dec as usize));
    }
    s
}

/// What DISPLAY prints for a field: an alphanumeric item in full (its
/// trailing spaces included), a numeric one zero-padded to its PIC with a
/// leading `+` when the PIC is signed and the value is not negative.
pub fn display_text(v: &Value, d: &VarDecl) -> String {
    match v {
        Value::Str(s) => s.clone(),
        Value::Num(n) => {
            let s = format_num(*n, d.dec_digits, d.int_digits);
            if d.signed && *n >= 0 { format!("+{}", s) } else { s }
        }
    }
}

/// The number written in `s` at `dec` decimal places (truncated):
/// [spaces][sign]digits[.digits][spaces][sign][spaces], the sign leading or
/// trailing ("12.50 -", as NUMVAL takes it). A part that isn't all digits
/// counts as 0.
pub fn parse_number_str(s: &str, dec: i32) -> i64 {
    let s = s.trim();
    let (tneg, s) = match s.strip_suffix('-') {
        Some(r) => (true, r.trim_end()),
        None => (false, s.strip_suffix('+').map(str::trim_end).unwrap_or(s)),
    };
    let (neg, s) = if let Some(rest) = s.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = s.strip_prefix('+') {
        (false, rest)
    } else {
        (false, s)
    };
    let (ip, fp) = match s.split_once('.') {
        Some((a, b)) => (a, b),
        None => (s, ""),
    };
    let digits = |t: &str| t.bytes().all(|c| c.is_ascii_digit());
    let ipn: i64 = if digits(ip) { ip.parse().unwrap_or(0) } else { 0 };
    let dec = dec.max(0) as usize;
    let fpn: i64 = if digits(fp) {
        let f: String = fp.chars().chain(std::iter::repeat('0')).take(dec).collect();
        if f.is_empty() { 0 } else { f.parse().unwrap_or(0) }
    } else {
        0
    };
    let v = ipn.wrapping_mul(10i64.pow(dec as u32)).wrapping_add(fpn);
    if neg || tneg { -v } else { v }
}

/// The next line of a LINE SEQUENTIAL file, without its line feed (or a
/// carriage return before it); `ahead` holds what was read past it. An
/// empty Vec at the end of the file (a line is never empty here: an empty
/// line comes back as one space, which pads the same).
fn read_line(h: &mut File, ahead: &mut Vec<u8>) -> std::io::Result<Vec<u8>> {
    loop {
        if let Some(k) = ahead.iter().position(|&b| b == b'\n') {
            let mut l: Vec<u8> = ahead.drain(..=k).collect();
            l.pop();
            if l.last() == Some(&b'\r') {
                l.pop();
            }
            if l.is_empty() {
                l.push(b' ');
            }
            return Ok(l);
        }
        let mut chunk = [0u8; 65536];
        let n = h.read(&mut chunk)?;
        if n == 0 {
            // a last line with no line feed
            return Ok(std::mem::take(ahead));
        }
        ahead.extend_from_slice(&chunk[..n]);
    }
}

/// The next record of a RECORD VARYING file: its 4-byte length, then
/// that many bytes. None at the end of the file.
fn read_var(h: &mut File) -> std::io::Result<Option<Vec<u8>>> {
    let mut hd = [0u8; 4];
    let mut got = 0;
    while got < 4 {
        let n = h.read(&mut hd[got..])?;
        if n == 0 {
            return Ok(None);
        }
        got += n;
    }
    let n = ((hd[0] as usize) << 8) | hd[1] as usize;
    let mut b = vec![0u8; n];
    let mut got = 0;
    while got < n {
        let k = h.read(&mut b[got..])?;
        if k == 0 {
            break;
        }
        got += k;
    }
    b.truncate(got);
    Ok(Some(b))
}

/// `s` without its trailing spaces, as COBOL compares alphanumerics (the
/// shorter one is padded with spaces). Only spaces: a trailing tab or line
/// feed is data, as in the native backend's rt_trim_len.
pub fn trim_end(s: &str) -> &str {
    s.trim_end_matches(' ')
}

/// Round `a` to a multiple of `m` (a power of ten), half away from zero —
/// COBOL ROUNDED semantics against the receiving field's decimal places.
pub fn round_scaled(a: i64, m: i64) -> i64 {
    let q = a / m; // Rust division truncates toward zero
    let r = a % m;
    let r2 = r.wrapping_mul(2);
    let bumped = if r2 >= m || r2 <= -m {
        if a >= 0 { q + 1 } else { q - 1 }
    } else {
        q
    };
    bumped * m
}

const POW10: [i64; 19] = {
    let mut t = [1i64; 19];
    let mut k = 1;
    while k < 19 {
        t[k] = t[k - 1] * 10;
        k += 1;
    }
    t
};

/// Fit a value at a field's decimal places to its PICTURE, the way a
/// COBOL store does: drop the high-order integer digits it can't hold. The
/// sign is kept.
pub fn fit_num(n: i64, int_digits: i32, dec_digits: i32) -> i64 {
    let nd = int_digits + dec_digits;
    if (0..=18).contains(&nd) {
        let limit = POW10[nd as usize];
        if n.unsigned_abs() >= limit as u64 {
            return n % limit;
        }
    }
    n
}

/// `fit_num` on a numeric value bound for field `d`; strings and
/// alphanumeric fields pass through unchanged.
fn fit_value(v: Value, d: &VarDecl) -> Value {
    match v {
        Value::Num(n) if !d.alnum => Value::Num(fit_num(n, d.int_digits, d.dec_digits)),
        v => v,
    }
}

/// Build the initial variable values for a program: field defaults, then
/// VALUE clauses (converted to each field's type), then REDEFINES
/// propagation — for each overlay pair the later-declared item's VALUE
/// wins and the other slot receives the converted value.
pub fn init_values(comp: &Compiled) -> Vec<Value> {
    let mut vars: Vec<Value> = comp.vars.iter().map(|d| {
        if d.alnum {
            Value::Str(" ".repeat(d.len.max(0) as usize))
        } else {
            Value::Num(0)
        }
    }).collect();
    // apply VALUE clauses in declaration order
    for (i, d) in comp.vars.iter().enumerate() {
        if let Some(init) = &d.init {
            let v = match init {
                Item::Num(n) => Value::Num(n.at(d.dec_digits)),
                Item::Str(s) => Value::Str(s.clone()),
                Item::Var(src) => {
                    match comp.vars.iter().position(|x| x.name == *src) {
                        Some(j) => vars[j].clone(),
                        None => continue,
                    }
                }
                Item::Hex(b) => Value::Str(b.iter().map(|&c| c as char).collect()),
                Item::Sub(..) | Item::RefMod(_) => continue,
            };
            vars[i] = VM::convert(v, d);
        }
    }
    // REDEFINES overlays: sync the pair. Each pair is handled once, at the
    // lower slot; the higher (later-declared) slot's VALUE wins if present.
    for i in 0..vars.len() {
        if let Some(j) = comp.vars[i].link {
            if j < i {
                continue;
            }
            let b_wins = comp.vars[j].init.is_some();
            let (src, dst) = if b_wins { (j, i) } else { (i, j) };
            vars[dst] = VM::convert_from(vars[src].clone(), &comp.vars[src], &comp.vars[dst]);
        }
    }
    // Byte-level REDEFINES groups: the shared storage bytes come from the
    // winning member's VALUE clause (encoded per the numeric member's PIC),
    // and both members' values are re-derived from those bytes — the numeric
    // member holds the strict decode of exactly what the alnum buffer shows.
    for g in 0..comp.byte_groups.len() {
        let grp = &comp.byte_groups[g];
        let raw = group_init_bytes(comp, g);
        let alen = comp.vars[grp.alnum].len.max(0) as usize;
        vars[grp.alnum] = Value::Str(raw.iter().take(alen).map(|&b| b as char).collect());
        vars[grp.num] = Value::Num(bytes::decode(&raw, &grp.spec()));
    }
    vars
}

/// Shared-storage init bytes for byte-group `g`: the winning member's
/// VALUE clause (lower slot if it has one, else the higher), encoded per
/// the numeric member's PIC — zoned or packed — space-padded to the group's
/// buffer length. Both backends derive their initial overlay bytes from
/// this one function so they agree exactly. `Item::Var` init cannot be
/// resolved statically and falls back to the zero encoding.
pub fn group_init_bytes(comp: &Compiled, g: usize) -> Vec<u8> {
    let grp = &comp.byte_groups[g];
    let lower = grp.num.min(grp.alnum);
    let winner = if comp.vars[lower].init.is_some() { lower } else { grp.num.max(grp.alnum) };
    let bytes: Vec<u8> = if winner == grp.num {
        match &comp.vars[grp.num].init {
            Some(Item::Num(v)) => bytes::encode(v.at(grp.spec().dec), &grp.spec()),
            // a string VALUE on a numeric member: the string's characters
            // are the field's bytes — decode strictly, re-encode per the PIC
            Some(Item::Str(s)) => {
                let bs: Vec<u8> = s.chars().map(|c| c as u8).collect();
                bytes::encode(bytes::decode(&bs, &grp.spec()), &grp.spec())
            }
            // a hex VALUE on a numeric member: already true storage bytes
            Some(Item::Hex(b)) => b.clone(),
            _ => bytes::encode(0, &grp.spec()),
        }
    } else {
        match &comp.vars[grp.alnum].init {
            Some(Item::Str(s)) => s.chars().map(|c| c as u8).collect(),
            Some(Item::Hex(b)) => b.clone(),
            _ => Vec::new(),
        }
    };
    let mut out = bytes;
    out.resize(grp.buf_len.max(0) as usize, b' ');
    out
}


// ============================== Storage ==============================

/// Encode a value (at the field's decimal places) into a numeric field's
/// bytes, in its USAGE.
/// Binary items keep the low bytes of the two's complement integer, as
/// a store into a machine word does.
pub fn encode_num(buf: &mut [u8], n: i64, d: &VarDecl) {
    if d.kept {
        let v = fit_num(n, d.int_digits, d.dec_digits);
        match buf.len() {
            1 => buf[0] = v as u8,
            2 => buf.copy_from_slice(&(v as i16).to_le_bytes()),
            4 => buf.copy_from_slice(&(v as i32).to_le_bytes()),
            _ => buf.copy_from_slice(&v.to_le_bytes()),
        }
        return;
    }
    match d.usage {
        Usage::Display | Usage::Packed => {
            let mut spec = d.spec();
            spec.comp3 = d.usage == Usage::Packed;
            // ferrobol keeps a negative value's sign even in an unsigned
            // field (the native backend does too), so it is stored signed
            if n < 0 {
                spec.signed = true;
            }
            let b = bytes::encode(n, &spec);
            let k = b.len().min(buf.len());
            buf[..k].copy_from_slice(&b[..k]);
        }
        Usage::BinBig | Usage::BinNative => {
            let le = n.to_le_bytes();
            let w = buf.len().min(8);
            for k in 0..w {
                let byte = le[k];
                if d.usage == Usage::BinNative {
                    buf[k] = byte;
                } else {
                    buf[w - 1 - k] = byte;
                }
            }
        }
    }
}

/// Decode a numeric field's bytes into its value, at its decimal places.
pub fn decode_num(buf: &[u8], d: &VarDecl) -> i64 {
    if d.kept {
        let v = match *buf {
            [a] => a as i8 as i64,
            [a, b] => i16::from_le_bytes([a, b]) as i64,
            [a, b, c, e] => i32::from_le_bytes([a, b, c, e]) as i64,
            _ => i64::from_le_bytes(buf.try_into().unwrap()),
        };
        return v;
    }
    match d.usage {
        Usage::Display | Usage::Packed => {
            let mut spec = d.spec();
            spec.comp3 = d.usage == Usage::Packed;
            bytes::decode(buf, &spec)
        }
        Usage::BinBig | Usage::BinNative => {
            let w = buf.len().min(8);
            let mut le = [0u8; 8];
            for k in 0..w {
                le[k] = if d.usage == Usage::BinNative { buf[k] } else { buf[w - 1 - k] };
            }
            let mut v = u64::from_le_bytes(le) as i128;
            if d.signed && w > 0 && le[w - 1] & 0x80 != 0 {
                v -= 1i128 << (8 * w);
            }
            v.clamp(i64::MIN as i128, i64::MAX as i128) as i64
        }
    }
}

/// Initial storage: every elementary item at its default (spaces, or
/// zero in its USAGE), then the VALUE clauses in declaration order, so a
/// later VALUE over the same bytes wins. Items under a REDEFINES take no
/// default of their own: their bytes are the redefined item's.
pub fn init_mem(comp: &Compiled) -> Vec<u8> {
    let mut mem = vec![b' '; comp.mem_size];
    for d in &comp.vars {
        if d.group || d.redef {
            continue;
        }
        let buf = &mut mem[d.off..d.off + d.size];
        if d.alnum {
            buf.fill(b' ');
        } else {
            encode_num(buf, 0, d);
        }
    }
    for i in 0..comp.vars.len() {
        let d = &comp.vars[i];
        let Some(init) = &d.init else { continue };
        let v = match init {
            Item::Num(n) => Value::Num(n.at(d.dec_digits)),
            Item::Str(s) => Value::Str(s.clone()),
            Item::Hex(b) => {
                // a hex VALUE is the field's bytes
                let k = b.len().min(d.size);
                mem[d.off..d.off + k].copy_from_slice(&b[..k]);
                continue;
            }
            Item::Var(src) => match comp.vars.iter().position(|x| x.name == *src) {
                Some(j) => {
                    let s = &comp.vars[j];
                    let b = &mem[s.off..s.off + s.size];
                    if s.alnum {
                        Value::Str(b.iter().map(|&c| c as char).collect())
                    } else {
                        Value::Num(decode_num(b, s))
                    }
                }
                None => continue,
            },
            Item::Sub(..) | Item::RefMod(_) => continue,
        };
        let v = VM::convert(v, d);
        let mut tmp = VM::scratch(comp);
        tmp.mem = std::mem::take(&mut mem);
        tmp.put(i, v);
        mem = tmp.mem;
    }
    mem
}

impl<'a> VM<'a> {
    pub fn new(comp: &'a Compiled) -> Self {
        let mem = init_mem(comp);
        VM { comp, stack: Vec::new(), callstack: Vec::new(), mem,
             files: HashMap::new(), cfuns: HashMap::new(), pc: 0 }
    }

    /// A VM with no storage, for writing initial values.
    fn scratch(comp: &'a Compiled) -> Self {
        VM { comp, stack: Vec::new(), callstack: Vec::new(), mem: Vec::new(),
             files: HashMap::new(), cfuns: HashMap::new(), pc: 0 }
    }

    /// The slot a possibly subscripted item names: with `sub` the table
    /// subscript is popped and bounds-checked.
    fn sub_slot(&mut self, base: usize, count: usize, dep: usize, sub: bool)
        -> Result<usize, String> {
        let num = |v: Option<Value>| -> Result<i64, String> {
            match v {
                Some(Value::Num(n)) => Ok(n),
                Some(Value::Str(_)) => Err("a subscript must be numeric".into()),
                None => Err("stack underflow".into()),
            }
        };
        Ok(if sub {
            let s = num(self.stack.pop())?;
            let bound = if dep == usize::MAX {
                count as i64
            } else {
                match self.get(dep) {
                    Value::Num(v) => rescale(v, self.comp.vars[dep].dec_digits, 0),
                    _ => return Err("DEPENDING ON variable must be numeric".into()),
                }
            };
            if s < 1 || s > bound {
                return Err(format!("subscript {} out of range 1..{}", s, bound));
            }
            base + (s - 1) as usize
        } else {
            base
        })
    }

    /// Where the bytes of a reference modification are: (offset, length),
    /// from the operands LoadRef/StoreRef pop.
    fn ref_bytes(&mut self, base: usize, count: usize, dep: usize, sub: bool, has_len: bool)
        -> Result<(usize, usize), String> {
        let num = |v: Option<Value>| -> Result<i64, String> {
            match v {
                Some(Value::Num(n)) => Ok(n),
                Some(Value::Str(_)) => Err("reference modification must be numeric".into()),
                None => Err("stack underflow".into()),
            }
        };
        let len = if has_len { Some(num(self.stack.pop())?) } else { None };
        let start = num(self.stack.pop())?;
        let slot = self.sub_slot(base, count, dep, sub)?;
        let d = &self.comp.vars[slot];
        let size = d.size as i64;
        let len = len.unwrap_or(size - start + 1);
        if start < 1 || len < 1 || start + len - 1 > size {
            return Err(format!(
                "reference modification ({}:{}) out of range of {} ({} bytes)",
                start, len, d.name, size));
        }
        Ok((d.off + (start - 1) as usize, len as usize))
    }

    /// The value of slot `i`, read from its storage bytes.
    /// The integer part of numeric item `i` (a DEPENDING ON count).
    fn whole(&self, i: usize) -> i64 {
        match self.get(i) {
            Value::Num(n) => rescale(n, self.comp.vars[i].dec_digits.max(0), 0),
            Value::Str(s) => parse_number_str(&s, 0),
        }
    }

    fn get(&self, i: usize) -> Value {
        let d = &self.comp.vars[i];
        let b = &self.mem[d.off..d.off + d.size];
        if d.alnum {
            Value::Str(b.iter().map(|&c| c as char).collect())
        } else {
            Value::Num(decode_num(b, d))
        }
    }

    /// Store `v` in slot `i` as a COBOL statement does: converted to the
    /// item's type and cut to its PICTURE.
    fn store(&mut self, i: usize, v: Value) {
        let d = &self.comp.vars[i];
        match v {
            Value::Num(n) if !d.alnum => {
                // encode_num already fits promoted integer slots to their PIC.
                let n = if d.kept { n } else { fit_num(n, d.int_digits, d.dec_digits) };
                encode_num(&mut self.mem[d.off..d.off + d.size], n, d);
            }
            v => self.put(i, fit_value(VM::convert(v, d), d)),
        }
    }

    /// Store `v` in slot `i`'s bytes: text space-padded or cut to the
    /// field, a number in the field's USAGE.
    fn put(&mut self, i: usize, v: Value) {
        let comp = self.comp;
        let d = &comp.vars[i];
        let (off, size) = (d.off, d.size);
        if d.alnum {
            let s = match v {
                Value::Str(s) => s,
                Value::Num(n) => format_num(n, d.dec_digits, d.int_digits),
            };
            let mut k = 0;
            for c in s.chars() {
                if k >= size {
                    break;
                }
                self.mem[off + k] = c as u32 as u8;
                k += 1;
            }
            for b in &mut self.mem[off + k..off + size] {
                *b = b' ';
            }
        } else {
            let n = match v {
                Value::Num(n) => n,
                Value::Str(s) => parse_number_str(&s, d.dec_digits),
            };
            encode_num(&mut self.mem[off..off + size], n, d);
        }
    }

    pub fn convert(v: Value, d: &VarDecl) -> Value {
        if d.alnum {
            let len = d.len.max(0) as usize;
            let s = match v {
                Value::Str(s) => s,
                // byte-group alnum member: numbers store as their true bytes
                // (zoned or packed), not formatted text
                Value::Num(n) if d.bgroup.is_some() => bytes::encode(n, &d.spec())
                    .iter().map(|&b| b as char).collect(),
                Value::Num(n) => format_num(n, d.dec_digits, d.int_digits),
            };
            let mut s = s.chars().take(len).collect::<String>();
            while s.len() < len {
                s.push(' ');
            }
            Value::Str(s)
        } else {
            match v {
                Value::Num(_) => v,
                Value::Str(s) => Value::Num(parse_number_str(&s, d.dec_digits)),
            }
        }
    }

    /// `convert` of a value read from slot `from`: a number keeps its
    /// value at `d`'s decimal places.
    pub fn convert_from(v: Value, from: &VarDecl, d: &VarDecl) -> Value {
        match v {
            Value::Num(n) if !from.alnum && !d.alnum => {
                Value::Num(rescale(n, from.dec_digits, d.dec_digits))
            }
            Value::Num(n) if !from.alnum => {
                VM::convert(Value::Str(format_num(n, from.dec_digits, from.int_digits)), d)
            }
            v => VM::convert(v, d),
        }
    }

    /// The character content of a string source (variables may hold numbers).
    fn src_chars(&self, s: &StrSrc) -> Result<Vec<char>, String> {
        match s {
            StrSrc::Lit(i) => Ok(self.comp.strs[*i].chars().collect()),
            StrSrc::Var(i) => {
                let d = &self.comp.vars[*i];
                let buf = &self.mem[d.off..d.off + d.size];
                // Storage bytes are the VM's Latin-1 characters. Avoid
                // allocating a UTF-8 String just to decode it back to chars.
                if d.alnum {
                    Ok(buf.iter().map(|&b| b as char).collect())
                } else {
                    Ok(format_num(decode_num(buf, d), d.dec_digits, d.int_digits).chars().collect())
                }
            }
        }
    }

    /// Store a copied character sequence without an intermediate UTF-8
    /// string for alphanumeric destinations. Keep numeric conversion on
    /// the existing path. The caller snapshots the source before writing,
    /// including when fields alias through REDEFINES.
    fn put_chars(&mut self, i: usize, chars: &[char], convert: bool) {
        let d = &self.comp.vars[i];
        if d.alnum {
            let buf = &mut self.mem[d.off..d.off + d.size];
            // VM::convert limits to the logical field length first.
            let limit = if convert { d.len.max(0) as usize } else { buf.len() };
            let n = chars.len().min(buf.len()).min(limit);
            for (b, &c) in buf[..n].iter_mut().zip(chars) {
                *b = c as u32 as u8;
            }
            buf[n..].fill(b' ');
        } else {
            let v = Value::Str(chars.iter().collect());
            let v = if convert { VM::convert(v, d) } else { v };
            self.put(i, v);
        }
    }

    /// Store a two-char I/O status code in an FD's STATUS area, if any.
    fn set_status(&mut self, st: usize, code: &str) {
        if st != NO_STATUS {
            self.put(st, Value::Str(code.to_string()));
        }
    }

    fn cond88_flag(&self, d: &Cond88Def) -> Result<bool, String> {
        if d.any {
            return Ok(true);
        }
        let pv = &self.get(d.parent);
        if let Some(si) = d.sval {
            let target = &self.comp.strs[si];
            let got = match pv {
                Value::Str(s) => trim_end(s).to_string(),
                Value::Num(n) => {
                    let vd = &self.comp.vars[d.parent];
                    format_num(*n, vd.dec_digits, vd.int_digits)
                }
            };
            Ok(trim_end(&got) == trim_end(target))
        } else {
            match pv {
                Value::Num(n) => Ok(*n >= d.lo && *n <= d.hi),
                _ => Err("condition name applied to non-numeric field".into()),
            }
        }
    }

    fn vm_strcat(&mut self, parts: &[crate::bytecode::StrPartDesc], dst: usize) -> Result<(), String> {
        let dlen = self.comp.vars[dst].len.max(0) as usize;
        // STRING changes only the characters it writes: the rest of the
        // receiving item keeps what it held
        let d = &self.comp.vars[dst];
        let mut out: Vec<char> = if d.alnum {
            self.mem[d.off..d.off + d.size].iter().map(|&b| b as char)
                .chain(std::iter::repeat(' ')).take(dlen).collect()
        } else {
            vec![' '; dlen]
        };
        let mut w = 0usize;
        for p in parts {
            let mut s = self.src_chars(&p.src)?;
            if p.trim {
                while s.last() == Some(&' ') {
                    s.pop();
                }
            }
            let end = match p.delim {
                None | Some(StrDelim::Size) => s.len(),
                Some(StrDelim::Space) => s.iter().position(|c| *c == ' ').unwrap_or(s.len()),
                Some(StrDelim::Lit(li)) => {
                    let needle: Vec<char> = self.comp.strs[li].chars().collect();
                    find_sub(&s, &needle).unwrap_or(s.len())
                }
            };
            for ch in s.into_iter().take(end) {
                if w >= dlen {
                    break;
                }
                out[w] = ch;
                w += 1;
            }
        }
        self.put_chars(dst, &out, false);
        Ok(())
    }

    fn vm_strsplit(
        &mut self,
        src: &StrSrc,
        default_delim: &StrDelim,
        dests: &[(usize, Option<StrDelim>)],
        tally: Option<usize>,
        all: bool,
    ) -> Result<(), String> {
        let chars = self.src_chars(src)?;
        let n = chars.len();
        let mut off = 0usize;
        let mut count: i64 = 0;
        for (dest, dspec) in dests {
            if off >= n {
                let dlen = self.comp.vars[*dest].len.max(0) as usize;
                self.put(*dest, Value::Str(" ".repeat(dlen)));
                continue;
            }
            let d = dspec.as_ref().unwrap_or(default_delim);
            let (seg, next): (std::ops::Range<usize>, usize) = match d {
                StrDelim::Size => (off..n, n),
                StrDelim::Space => match chars[off..].iter().position(|c| *c == ' ') {
                    Some(i) => (off..off + i, off + i + 1),
                    None => (off..n, n),
                },
                StrDelim::Lit(li) => {
                    let needle: Vec<char> = self.comp.strs[*li].chars().collect();
                    if needle.is_empty() {
                        (off..n, n)
                    } else {
                        match find_sub(&chars[off..], &needle) {
                            Some(i) => (off..off + i, off + i + needle.len()),
                            None => (off..n, n),
                        }
                    }
                }
            };
            self.put_chars(*dest, &chars[seg], true);
            let mut next = next;
            if all && dspec.is_none() {
                // ALL: the delimiter's repeats are part of it
                let needle: Vec<char> = match d {
                    StrDelim::Space => vec![' '],
                    StrDelim::Lit(li) => self.comp.strs[*li].chars().collect(),
                    StrDelim::Size => Vec::new(),
                };
                while !needle.is_empty() && next + needle.len() <= n
                    && chars[next..next + needle.len()] == needle[..] {
                    next += needle.len();
                }
            }
            off = next;
            count += 1;
        }
        if let Some(t) = tally {
            self.put(t, Value::Num(rescale(count, 0, self.comp.vars[t].dec_digits)));
        }
        Ok(())
    }

    fn vm_inspect_count(&mut self, v: usize, tally: usize, mode: u8, target: &StrSrc) -> Result<(), String> {
        let chars = self.src_chars(target)?;
        let hay = self.src_chars(&StrSrc::Var(v))?;
        if chars.is_empty() {
            self.put(tally, Value::Num(0));
            return Ok(());
        }
        let n = hay.len();
        let nl = chars.len();
        let cnt: i64 = match mode {
            0 => {
                // ALL: non-overlapping occurrences across the field
                let mut c = 0;
                let mut i = 0;
                while i + nl <= n {
                    if hay[i..i + nl] == chars[..] {
                        c += 1;
                        i += nl;
                    } else {
                        i += 1;
                    }
                }
                c
            }
            1 => {
                // LEADING: consecutive occurrences from the front
                let mut c = 0;
                let mut i = 0;
                while i + nl <= n && hay[i..i + nl] == chars[..] {
                    c += 1;
                    i += nl;
                }
                c
            }
            _ => {
                // TRAILING: consecutive occurrences anchored at the end
                let mut c = 0;
                let mut e = n;
                while e >= nl && hay[e - nl..e] == chars[..] {
                    c += 1;
                    e -= nl;
                }
                c
            }
        };
        self.put(tally, Value::Num(rescale(cnt, 0, self.comp.vars[tally].dec_digits)));
        Ok(())
    }

    fn vm_inspect_replace(&mut self, v: usize, mode: u8, from: &StrSrc, to: &StrSrc) -> Result<(), String> {
        let f = self.src_chars(from)?;
        let t = self.src_chars(to)?;
        if f.is_empty() {
            return Ok(());
        }
        let hay = self.src_chars(&StrSrc::Var(v))?;
        let n = hay.len();
        let fl = f.len();
        let result: Vec<char> = match mode {
            0 => {
                let mut out = Vec::new();
                let mut i = 0;
                while i < n {
                    if i + fl <= n && hay[i..i + fl] == f[..] {
                        out.extend(t.iter().cloned());
                        i += fl;
                    } else {
                        out.push(hay[i]);
                        i += 1;
                    }
                }
                out
            }
            1 => {
                let mut out = Vec::new();
                let mut i = 0;
                while i + fl <= n && hay[i..i + fl] == f[..] {
                    out.extend(t.iter().cloned());
                    i += fl;
                }
                out.extend(hay[i..].iter().cloned());
                out
            }
            _ => {
                let mut e = n;
                let mut c = 0;
                while e >= fl && hay[e - fl..e] == f[..] {
                    c += 1;
                    e -= fl;
                }
                let mut out = hay[..e].to_vec();
                for _ in 0..c {
                    out.extend(t.iter().cloned());
                }
                out
            }
        };
        self.put_chars(v, &result, true);
        Ok(())
    }

    /// The process exit status the run asks for: RETURN-CODE's value.
    pub fn exit_code(&self) -> i32 {
        match self.comp.return_code.map(|i| self.get(i)).as_ref() {
            Some(Value::Num(n)) => {
                rescale(*n, self.comp.vars[self.comp.return_code.unwrap()].dec_digits, 0) as i32
            }
            _ => 0,
        }
    }

    pub fn run(&mut self) -> Result<(), String> {
        match self.run_inner() {
            Err(e) => {
                // pc was already advanced past the faulting instruction
                let pc = self.pc.saturating_sub(1);
                match self.comp.lines.get(pc).copied() {
                    Some(ln) if ln > 0 => Err(format!("{} (line {})", e, ln)),
                    _ => Err(e),
                }
            }
            Ok(()) => Ok(()),
        }
    }

    fn run_inner(&mut self) -> Result<(), String> {
        let comp = self.comp;
        loop {
            let Some(ins) = comp.ins.get(self.pc) else {
                return Ok(());
            };
            self.pc += 1;
            match *ins {
                Ins::PushNum(n) => self.stack.push(Value::Num(n)),
                Ins::PushStr(i) => self.stack.push(Value::Str(self.comp.strs[i].clone())),
                Ins::LoadVar(i) => self.stack.push(self.get(i)),
                Ins::StoreVar(i) => {
                    let v = self.stack.pop().ok_or("stack underflow")?;
                    self.store(i, v);
                }
                Ins::LoadVarS(base, count, dep) => {
                    let v = self.stack.pop().ok_or("stack underflow")?;
                    let Value::Num(s) = v else {
                        return Err("subscript must be numeric".into())
                    };
                    let sub = s;
                    let bound = if dep == usize::MAX {
                        count as i64
                    } else {
                        let Value::Num(v) = self.get(dep) else {
                            return Err("DEPENDING ON variable must be numeric".into())
                        };
                        rescale(v, self.comp.vars[dep].dec_digits, 0)
                    };
                    if sub < 1 || sub > bound {
                        return Err(format!("subscript {} out of range 1..{}", sub, bound));
                    }
                    self.stack.push(self.get(base + (sub - 1) as usize));
                }
                Ins::StoreVarS(base, count, dep) => {
                    // stack order: [value, index] — index pushed last, so pop it first
                    let sv = self.stack.pop().ok_or("stack underflow")?;
                    let v = self.stack.pop().ok_or("stack underflow")?;
                    let Value::Num(s) = sv else {
                        return Err("subscript must be numeric".into())
                    };
                    let sub = s;
                    let bound = if dep == usize::MAX {
                        count as i64
                    } else {
                        let Value::Num(v) = self.get(dep) else {
                            return Err("DEPENDING ON variable must be numeric".into())
                        };
                        rescale(v, self.comp.vars[dep].dec_digits, 0)
                    };
                    if sub < 1 || sub > bound {
                        return Err(format!("subscript {} out of range 1..{}", sub, bound));
                    }
                    let idx = base + (sub - 1) as usize;
                    self.store(idx, v);
                    // a REDEFINES partner shares these bytes: nothing to sync
                }
                Ins::Add | Ins::Sub | Ins::Mul | Ins::Div => {
                    let b = self.stack.pop().ok_or("stack underflow")?;
                    let a = self.stack.pop().ok_or("stack underflow")?;
                    let (Value::Num(a), Value::Num(b)) = (a, b) else {
                        return Err("type mismatch in arithmetic".into());
                    };
                    let r = match ins {
                        Ins::Add => a.wrapping_add(b),
                        Ins::Sub => a.wrapping_sub(b),
                        Ins::Mul => a.wrapping_mul(b),
                        _ => {
                            if b == 0 {
                                return Err("division by zero".into());
                            }
                            a.wrapping_div(b)
                        }
                    };
                    self.stack.push(Value::Num(r));
                }
                Ins::Cmp(op) => {
                    let b = self.stack.pop().ok_or("stack underflow")?;
                    let a = self.stack.pop().ok_or("stack underflow")?;
                    let r = match (&a, &b) {
                        (Value::Num(x), Value::Num(y)) => cmp_num(*x, *y, op),
                        (Value::Str(x), Value::Str(y)) => cmp_padded(x, y, op, self.comp.collate.as_deref()),
                        _ => return Err("type mismatch in comparison".into()),
                    };
                    self.stack.push(Value::Num(if r { 1 } else { 0 }));
                }
                Ins::Jmp(t) => self.pc = t,
                Ins::JmpT(t) => {
                    let v = self.stack.pop().ok_or("stack underflow")?;
                    if matches!(v, Value::Num(n) if n != 0) {
                        self.pc = t;
                    }
                }
                Ins::JmpF(t) => {
                    let v = self.stack.pop().ok_or("stack underflow")?;
                    if matches!(v, Value::Num(n) if n == 0) {
                        self.pc = t;
                    }
                }
                Ins::LAnd | Ins::LOr => {
                    let is_and = matches!(ins, Ins::LAnd);
                    let b = self.stack.pop().ok_or("stack underflow")?;
                    let a = self.stack.pop().ok_or("stack underflow")?;
                    let av = matches!(a, Value::Num(n) if n != 0);
                    let bv = matches!(b, Value::Num(n) if n != 0);
                    let r = if is_and { av && bv } else { av || bv };
                    self.stack.push(Value::Num(if r { 1 } else { 0 }));
                }
                Ins::FnTrimLen => {
                    let v = self.stack.pop().ok_or("stack underflow")?;
                    match v {
                        Value::Str(s) => {
                            let n = s.trim_end_matches(' ').chars().count();
                            self.stack.push(Value::Num(n as i64))
                        }
                        Value::Num(_) => {
                            return Err("LENGTH requires an alphanumeric argument".into())
                        }
                    }
                }
                Ins::StrFn { v, f } => {
                    let len = self.comp.vars[v].len.max(0) as usize;
                    let cur = match &self.get(v) {
                        Value::Str(x) => x.clone(),
                        Value::Num(_) => return Err("type mismatch in function".into()),
                    };
                    let out: String = match f {
                        0 => {
                            let t: String = cur.trim_start_matches(' ').to_string();
                            let n = t.chars().count();
                            t + &" ".repeat(len.saturating_sub(n))
                        }
                        1 => cur.chars().map(|c| c.to_ascii_uppercase()).collect(),
                        _ => cur.chars().map(|c| c.to_ascii_lowercase()).collect(),
                    };
                    self.put(v, Value::Str(out));
                }
                Ins::DisplayTrim(i) => {
                    let d = &self.comp.vars[i];
                    let t = display_text(&self.get(i), d);
                    emit_out(t.trim_end_matches(' '));
                }
                Ins::FnLen => {
                    let v = self.stack.pop().ok_or("stack underflow")?;
                    match v {
                        Value::Str(s) => {
                            self.stack.push(Value::Num(s.chars().count() as i64))
                        }
                        Value::Num(_) => {
                            return Err("LENGTH requires an alphanumeric argument".into())
                        }
                    }
                }
                Ins::Numval => {
                    let v = self.stack.pop().ok_or("stack underflow")?;
                    match v {
                        Value::Str(s) => {
                            self.stack.push(Value::Num(parse_number_str(&s, NUMVAL_PLACES)))
                        }
                        Value::Num(n) => self.stack.push(Value::Num(n)),
                    }
                }
                Ins::FnInt => {
                    let v = self.stack.pop().ok_or("stack underflow")?;
                    match v {
                        // (the code generator no longer emits it: Scale)
                        Value::Num(a) => self.stack.push(Value::Num(a)),
                        Value::Str(_) => {
                            return Err("INTEGER requires a numeric argument".into())
                        }
                    }
                }
                Ins::FnMax | Ins::FnMin => {
                    let b = self.stack.pop().ok_or("stack underflow")?;
                    let a = self.stack.pop().ok_or("stack underflow")?;
                    let (Value::Num(a), Value::Num(b)) = (a, b) else {
                        return Err("type mismatch in function".into());
                    };
                    let r = if matches!(ins, Ins::FnMax) { a.max(b) } else { a.min(b) };
                    self.stack.push(Value::Num(r));
                }
                Ins::Call(t) => {
                    if self.callstack.len() >= CALL_LIMIT {
                        return Err("call stack overflow".into());
                    }
                    self.callstack.push(Frame::Para { ret: self.pc, end: comp.ends_at[self.pc - 1] });
                    self.pc = t;
                }
                Ins::CallUnit { target, ref binds } => {
                    if self.callstack.len() >= CALL_LIMIT {
                        return Err("call stack overflow".into());
                    }
                    // copy-in: caller field -> callee LINKAGE field, with
                    // the callee's declaration driving any conversion
                    for b in binds {
                        let v = self.get(b.src);
                        self.put(b.dst, VM::convert_from(v, &self.comp.vars[b.src], &self.comp.vars[b.dst]));
                    }
                    let fb: Vec<(usize, usize, bool)> = binds
                        .iter().map(|b| (b.src, b.dst, b.writeback)).collect();
                    self.callstack.push(Frame::Unit {
                        ret: self.pc, end: comp.ends_at[self.pc - 1], binds: fb,
                    });
                    self.pc = target;
                }
                Ins::Ret => {
                    // a paragraph's end returns only from the PERFORM or
                    // CALL that ends there; others fall through (GO TO)
                    let here = self.pc - 1;
                    let top_end = match self.callstack.last() {
                        Some(Frame::Para { end, .. } | Frame::Unit { end, .. }) => *end,
                        None => NO_END,
                    };
                    if comp.is_end[here] && top_end != here {
                        continue;
                    }
                    match self.callstack.pop() {
                        Some(Frame::Para { ret, .. }) => self.pc = ret,
                        Some(Frame::Unit { ret, binds, .. }) => {
                            // BY REFERENCE args copy back into the caller
                            for &(caller, callee, wb) in &binds {
                                if wb {
                                    let v = self.get(callee);
                                    self.put(caller, VM::convert_from(v, &self.comp.vars[callee], &self.comp.vars[caller]));
                                }
                            }
                            self.pc = ret;
                        }
                        None => {} // fall through to next paragraph / end
                    }
                }
                Ins::DisplayVar(i) => {
                    let d = &self.comp.vars[i];
                    emit_out(&display_text(&self.get(i), d));
                }
                Ins::DisplayVarS(base, count, dep) => {
                    let iv = self.stack.pop().ok_or("stack underflow")?;
                    let Value::Num(s) = iv else {
                        return Err("subscript must be numeric".into())
                    };
                    let sub = s;
                    let bound = if dep == usize::MAX {
                        count as i64
                    } else {
                        let Value::Num(v) = self.get(dep) else {
                            return Err("DEPENDING ON variable must be numeric".into())
                        };
                        rescale(v, self.comp.vars[dep].dec_digits, 0)
                    };
                    if sub < 1 || sub > bound {
                        return Err(format!("subscript {} out of range 1..{}", sub, bound));
                    }
                    let idx = base + (sub - 1) as usize;
                    let d = &self.comp.vars[idx];
                    emit_out(&display_text(&self.get(idx), d));
                }
                Ins::DisplayStr(i) => match self.comp.hexstrs.get(&i) {
                    Some(raw) => emit_bytes(raw),
                    None => emit_out(&self.comp.strs[i]),
                },
                // a whole number (the code generator shows literals as text)
                Ins::DisplayNum(n) => emit_out(&n.to_string()),
                Ins::Scale(k) => match self.stack.pop() {
                    Some(Value::Num(n)) => {
                        let r = if k >= 0 { n.wrapping_mul(pow10(k)) } else { rescale(n, -k, 0) };
                        self.stack.push(Value::Num(r));
                    }
                    Some(Value::Str(_)) => return Err("type mismatch in arithmetic".into()),
                    None => return Err("stack underflow".into()),
                },
                Ins::Cond88(i) => {
                    let f = self.cond88_flag(&self.comp.cond88[i])?;
                    self.stack.push(Value::Num(if f { 1 } else { 0 }));
                }
                Ins::StrCat { ref parts, dst } => self.vm_strcat(parts, dst)?,
                Ins::StrSplit { ref src, ref default_delim, ref dests, tally, all } => {
                    self.vm_strsplit(src, default_delim, dests, tally, all)?
                }
                Ins::InspectCount { v, tally, mode, ref target } => {
                    self.vm_inspect_count(v, tally, mode, target)?
                }
                Ins::InspectReplace { v, mode, ref from, ref to } => {
                    self.vm_inspect_replace(v, mode, from, to)?
                }
                Ins::Newline => emit_out("\n"),
                Ins::OpenFile { name, fidx, mode, st } => {
                    let fname = self.comp.strs[name].clone();
                    let r = if mode == 0 {
                        OpenOptions::new().read(true).open(&fname)
                    } else if mode == 2 {
                        OpenOptions::new().append(true).create(true).open(&fname)
                    } else {
                        OpenOptions::new().write(true).create(true).truncate(true).open(&fname)
                    };
                    match r {
                        Ok(h) => {
                            self.files.insert(fidx, (h, Vec::new()));
                            self.set_status(st, "00");
                        }
                        Err(e) => {
                            if st != NO_STATUS {
                                // FILE STATUS requested: report "35" (not found)
                                // and keep going instead of printing.
                                self.set_status(st, "35");
                            } else {
                                eprintln!("{}: {}", fname, e);
                            }
                        }
                    }
                }
                Ins::WriteRec { fidx, rec, len, st } => {
                    let rd = &self.comp.vars[rec];
                    let raw = self.mem[rd.off..rd.off + rd.size].to_vec();
                    let line = self.comp.line_files.get(fidx).copied().unwrap_or(false);
                    let var = match self.comp.var_files.get(fidx).copied().flatten() {
                        Some(d) => Some(self.whole(d)),
                        None => None,
                    };
                    if let Some((h, _)) = self.files.get_mut(&fidx) {
                        let mut buf = raw;
                        buf.resize(len, b' ');
                        buf.truncate(len);
                        if line {
                            // a line: the record without its trailing spaces
                            while buf.last() == Some(&b' ') {
                                buf.pop();
                            }
                            buf.push(b'\n');
                        } else if let Some(n) = var {
                            // as long as its DEPENDING ON item says, after
                            // its length
                            let n = n.clamp(0, len.min(65535) as i64) as usize;
                            buf.truncate(n);
                            let mut b = vec![(n >> 8) as u8, n as u8, 0, 0];
                            b.extend_from_slice(&buf);
                            buf = b;
                        }
                        match h.write_all(&buf) {
                            Ok(()) => self.set_status(st, "00"),
                            Err(e) => {
                                if st != NO_STATUS { self.set_status(st, "30"); }
                                else { eprintln!("write error: {}", e); }
                            }
                        }
                    } else if st != NO_STATUS {
                        self.set_status(st, "35");
                    } else {
                        eprintln!("write to unopened file slot {}", fidx);
                    }
                }
                Ins::ReadRec { fidx, rec, len, st } => {
                    let mut ok = false;
                    let line = self.comp.line_files.get(fidx).copied().unwrap_or(false);
                    if let Some((h, ahead)) = self.files.get_mut(&fidx) {
                        let mut buf = vec![0u8; len];
                        let var = self.comp.var_files.get(fidx).copied().flatten();
                        let mut var_len = 0;
                        let got = if line {
                            read_line(h, ahead).map(|l| {
                                let n = l.len().min(len);
                                buf[..n].copy_from_slice(&l[..n]);
                                n
                            })
                        } else if var.is_some() {
                            read_var(h).map(|r| match r {
                                None => 0,
                                Some(l) => {
                                    var_len = l.len();
                                    let n = l.len().min(len);
                                    buf[..n].copy_from_slice(&l[..n]);
                                    n.max(1)
                                }
                            })
                        } else {
                            h.read(&mut buf)
                        };
                        match got {
                            Ok(0) => { self.set_status(st, "10"); } // end of file
                            Ok(n) => {
                                let n = if var.is_some() { var_len.min(len) } else { n };
                                buf.truncate(n);
                                buf.resize(len, b' ');
                                self.put(rec, Value::Str(String::from_utf8_lossy(&buf).into_owned()));
                                if let Some(d) = var {
                                    let dd = &self.comp.vars[d];
                                    let v = rescale(var_len as i64, 0, dd.dec_digits.max(0));
                                    self.put(d, fit_value(Value::Num(v), dd));
                                }
                                ok = true;
                                self.set_status(st, "00");
                            }
                            Err(e) => {
                                if st != NO_STATUS { self.set_status(st, "30"); }
                                else { eprintln!("read error: {}", e); }
                            }
                        }
                    } else if st != NO_STATUS {
                        self.set_status(st, "35");
                    }
                    self.stack.push(Value::Num(if ok { 1 } else { 0 }));
                }
                Ins::CloseFile { fidx } => { self.files.remove(&fidx); }
                Ins::Round(m) => {
                    let v = self.stack.pop().ok_or("stack underflow")?;
                    match v {
                        Value::Num(a) => self.stack.push(Value::Num(round_scaled(a, m))),
                        Value::Str(_) => {
                            return Err("ROUNDED requires a numeric value".into())
                        }
                    }
                }
                // REDEFINES partners share storage bytes in the VM, so a
                // store is already visible through both names
                Ins::AliasCopy { .. } | Ins::ByteSync { .. } => {}
                Ins::LoadRef { base, count, dep, sub, len } => {
                    let (off, n) = self.ref_bytes(base, count, dep, sub, len)?;
                    let t: String = self.mem[off..off + n].iter().map(|&c| c as char).collect();
                    self.stack.push(Value::Str(t));
                }
                Ins::StoreRef { base, count, dep, sub, len } => {
                    let (off, n) = self.ref_bytes(base, count, dep, sub, len)?;
                    let v = self.stack.pop().ok_or("stack underflow")?;
                    let t = match v {
                        Value::Str(t) => t,
                        Value::Num(x) => format_num(x, 0, 0),
                    };
                    let mut k = 0;
                    for c in t.chars().take(n) {
                        self.mem[off + k] = c as u32 as u8;
                        k += 1;
                    }
                    for b in &mut self.mem[off + k..off + n] {
                        *b = b' ';
                    }
                }
                Ins::PushAddr { base, count, dep, sub, refmod, len } => {
                    let off = if refmod {
                        self.ref_bytes(base, count, dep, sub, len)?.0
                    } else {
                        let slot = self.sub_slot(base, count, dep, sub)?;
                        self.comp.vars[slot].off
                    };
                    let addr = self.mem.as_mut_ptr() as usize + off;
                    self.stack.push(Value::Num(addr as i64));
                }
                Ins::CCall { name, nargs, refs: _, wide } => {
                    let mut a = [0i64; 8];
                    for k in (0..nargs).rev() {
                        a[k] = match self.stack.pop() {
                            Some(Value::Num(n)) => {
                                n
                            }
                            Some(Value::Str(_)) => {
                                return Err(format!(
                                    "CALL '{}': argument {} must be numeric",
                                    self.comp.strs[name], k + 1));
                            }
                            None => return Err("stack underflow".into()),
                        };
                    }
                    let f = match self.cfuns.get(&name) {
                        Some(&f) => f,
                        None => {
                            let f = cfun::lookup(&self.comp.strs[name])?;
                            self.cfuns.insert(name, f);
                            f
                        }
                    };
                    // a fork() must not copy half-written output
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        use std::io::Write;
                        let _ = std::io::stdout().flush();
                    }
                    let r = unsafe { cfun::call(f, nargs, &a) };
                    let r = if wide { r } else { r as i32 as i64 };
                    self.stack.push(Value::Num(r));
                }
                Ins::DisplayPop => {
                    let v = self.stack.pop().ok_or("stack underflow")?;
                    match v {
                        Value::Str(t) => {
                            let b: Vec<u8> = t.chars().map(|c| c as u32 as u8).collect();
                            if b.is_ascii() {
                                emit_out(&t);
                            } else {
                                emit_bytes(&b);
                            }
                        }
                        Value::Num(x) => emit_out(&format_num(x, 0, 0)),
                    }
                }
                Ins::Halt => return Ok(()),
                Ins::Raise(i) => return Err(self.comp.strs[i].clone()),
            }
        }
    }
}

pub fn cmp_num(a: i64, b: i64, op: CmpOp) -> bool {
    match op {
        CmpOp::Eq => a == b,
        CmpOp::Ne => a != b,
        CmpOp::Lt => a < b,
        CmpOp::Le => a <= b,
        CmpOp::Gt => a > b,
        CmpOp::Ge => a >= b,
    }
}

/// Compare two alphanumerics as COBOL does: the shorter is taken as
/// padded with spaces, and characters compare by their byte values, or by
/// their weights in a PROGRAM COLLATING SEQUENCE.
pub fn cmp_padded(a: &str, b: &str, op: CmpOp, collate: Option<&[u8]>) -> bool {
    use std::cmp::Ordering;
    let mut x = a.chars();
    let mut y = b.chars();
    let ord = loop {
        match (x.next(), y.next()) {
            (None, None) => break Ordering::Equal,
            (p, q) => {
                let (p, q) = (p.unwrap_or(' '), q.unwrap_or(' '));
                if p != q {
                    break match collate {
                        Some(w) if (p as u32) < 256 && (q as u32) < 256 =>
                            w[p as usize].cmp(&w[q as usize]),
                        _ => p.cmp(&q),
                    };
                }
            }
        }
    };
    match op {
        CmpOp::Eq => ord == Ordering::Equal,
        CmpOp::Ne => ord != Ordering::Equal,
        CmpOp::Lt => ord == Ordering::Less,
        CmpOp::Le => ord != Ordering::Greater,
        CmpOp::Gt => ord == Ordering::Greater,
        CmpOp::Ge => ord != Ordering::Less,
    }
}

pub fn cmp_str(a: &str, b: &str, op: CmpOp) -> bool {
    match op {
        CmpOp::Eq => a == b,
        CmpOp::Ne => a != b,
        CmpOp::Lt => a < b,
        CmpOp::Le => a <= b,
        CmpOp::Gt => a > b,
        CmpOp::Ge => a >= b,
    }
}


/// Index of the first occurrence of `needle` in `hay`, or None.
fn find_sub(hay: &[char], needle: &[char]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    for i in 0..=(hay.len() - needle.len()) {
        if hay[i..i + needle.len()] == *needle {
            return Some(i);
        }
    }
    None
}


/// Calls of C functions: look a symbol up in the running process, and call
/// it with 64-bit integer arguments, as the SysV x86-64 ABI passes them.
mod cfun {
    #[cfg(unix)]
    pub fn lookup(name: &str) -> Result<usize, String> {
        use std::ffi::CString;
        unsafe extern "C" {
            fn dlsym(handle: *mut u8, symbol: *const std::os::raw::c_char) -> *mut u8;
        }
        let c = CString::new(name).map_err(|_| format!("CALL '{}': bad name", name))?;
        // RTLD_DEFAULT: search the program and the libraries it loaded
        let p = unsafe { dlsym(std::ptr::null_mut(), c.as_ptr()) };
        if p.is_null() {
            Err(format!("CALL '{}': no such program in this file, and no C function of that name", name))
        } else {
            Ok(p as usize)
        }
    }

    #[cfg(not(unix))]
    pub fn lookup(name: &str) -> Result<usize, String> {
        Err(format!(
            "CALL '{}': no such program in this file (calls of C functions work on Linux only)",
            name
        ))
    }

    /// # Safety
    /// `f` must be a C function taking `nargs` integer or pointer
    /// arguments, and every pointer among `a` must be valid for it.
    pub unsafe fn call(f: usize, nargs: usize, a: &[i64; 8]) -> i64 {
        type F0 = extern "C" fn() -> i64;
        type F1 = extern "C" fn(i64) -> i64;
        type F2 = extern "C" fn(i64, i64) -> i64;
        type F3 = extern "C" fn(i64, i64, i64) -> i64;
        type F4 = extern "C" fn(i64, i64, i64, i64) -> i64;
        type F5 = extern "C" fn(i64, i64, i64, i64, i64) -> i64;
        type F6 = extern "C" fn(i64, i64, i64, i64, i64, i64) -> i64;
        type F7 = extern "C" fn(i64, i64, i64, i64, i64, i64, i64) -> i64;
        type F8 = extern "C" fn(i64, i64, i64, i64, i64, i64, i64, i64) -> i64;
        let p = f as *const ();
        unsafe {
            match nargs {
                0 => std::mem::transmute::<*const (), F0>(p)(),
                1 => std::mem::transmute::<*const (), F1>(p)(a[0]),
                2 => std::mem::transmute::<*const (), F2>(p)(a[0], a[1]),
                3 => std::mem::transmute::<*const (), F3>(p)(a[0], a[1], a[2]),
                4 => std::mem::transmute::<*const (), F4>(p)(a[0], a[1], a[2], a[3]),
                5 => std::mem::transmute::<*const (), F5>(p)(a[0], a[1], a[2], a[3], a[4]),
                6 => std::mem::transmute::<*const (), F6>(p)(a[0], a[1], a[2], a[3], a[4], a[5]),
                7 => std::mem::transmute::<*const (), F7>(p)(a[0], a[1], a[2], a[3], a[4], a[5], a[6]),
                _ => std::mem::transmute::<*const (), F8>(p)(a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7]),
            }
        }
    }
}
