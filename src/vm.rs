use crate::ast::{CmpOp, Item};
use crate::bytecode::{Compiled, Cond88Def, Ins, NO_STATUS, StrDelim, StrSrc, VarDecl};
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
enum Frame {
    Para(usize),
    Unit { ret: usize, binds: Vec<(usize, usize, bool)> },
}

/// Shadow-call depth limit, matching the native backend's fixed 8192-entry
/// callstack. Guards against runaway CALL recursion.
pub const CALL_LIMIT: usize = 8192;

pub struct VM<'a> {
    comp: &'a Compiled,
    stack: Vec<Value>,
    callstack: Vec<Frame>,
    vars: Vec<Value>,
    files: HashMap<usize, File>, // file-table slot -> open handle
    pc: usize,
}

pub fn format_num(scaled: i64, dec_digits: i32, int_digits: i32) -> String {
    let neg = scaled < 0;
    let a = scaled.abs();
    let ip = a / 100;
    let fp = a % 100;
    let mut s = String::new();
    if neg {
        s.push('-');
    }
    let ip_s = ip.to_string();
    if (ip_s.len() as i32) < int_digits && int_digits > 0 {
        s.push_str(&"0".repeat(int_digits as usize - ip_s.len()));
    }
    s.push_str(&ip_s);
    if dec_digits > 0 {
        s.push('.');
        // fp holds two fraction digits; show exactly the field's places
        let f = if dec_digits <= 2 {
            fp / 10i64.pow((2 - dec_digits) as u32)
        } else {
            fp * 10i64.pow((dec_digits - 2).min(16) as u32)
        };
        let fp_s = format!("{:0width$}", f, width = dec_digits as usize);
        s.push_str(&fp_s);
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

pub fn parse_number_str(s: &str) -> i64 {
    // parse a decimal string into scaled-by-100 fixed point
    let s = s.trim();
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
    let ipn: i64 = ip.parse().unwrap_or(0);
    let fpn: i64 = if fp.len() >= 2 {
        fp[..2].parse().unwrap_or(0)
    } else if fp.len() == 1 {
        fp.parse().unwrap_or(0) * 10
    } else {
        0
    };
    let v = ipn * 100 + fpn;
    if neg { -v } else { v }
}

pub fn trim_end(s: &str) -> &str {
    s.trim_end()
}

/// Round `a` (scaled by 100) to a multiple of `m` (10 or 100), half away
/// from zero — COBOL ROUNDED semantics against the receiving field's
/// decimal places.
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

/// Fit a scaled-by-100 value to a numeric field's PICTURE, the way a
/// COBOL store does without ROUNDED: drop the decimal places the field
/// doesn't have (truncating toward zero) and the high-order integer
/// digits it can't hold. The sign is kept. Fields too wide for i64 to
/// hold their modulus (more than 16 integer digits) keep every digit.
pub fn fit_num(n: i64, int_digits: i32, dec_digits: i32) -> i64 {
    let mut n = n;
    if (0..2).contains(&dec_digits) {
        let step = 10i64.pow((2 - dec_digits) as u32);
        n = n / step * step;
    }
    if (0..=16).contains(&int_digits) {
        n %= 10i64.pow((int_digits + 2) as u32);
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
                // Item::Num is already scaled by 100
                Item::Num(n) => Value::Num(*n),
                Item::Str(s) => Value::Str(s.clone()),
                Item::Var(src) => {
                    match comp.vars.iter().position(|x| x.name == *src) {
                        Some(j) => vars[j].clone(),
                        None => continue,
                    }
                }
                Item::Hex(b) => Value::Str(b.iter().map(|&c| c as char).collect()),
                Item::Sub(..) => continue,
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
            vars[dst] = VM::convert(vars[src].clone(), &comp.vars[dst]);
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
            Some(Item::Num(v)) => bytes::encode(*v, &grp.spec()),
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

impl<'a> VM<'a> {
    pub fn new(comp: &'a Compiled) -> Self {
        let vars = init_values(comp);
        VM { comp, stack: Vec::new(), callstack: Vec::new(), vars,
             files: HashMap::new(), pc: 0 }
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
                Value::Str(s) => Value::Num(parse_number_str(&s)),
            }
        }
    }

    /// The character content of a string source (variables may hold numbers).
    fn src_chars(&self, s: &StrSrc) -> Result<Vec<char>, String> {
        match s {
            StrSrc::Lit(i) => Ok(self.comp.strs[*i].chars().collect()),
            StrSrc::Var(i) => {
                let d = &self.comp.vars[*i];
                match &self.vars[*i] {
                    Value::Str(x) => Ok(x.chars().collect()),
                    Value::Num(n) => Ok(format_num(*n, d.dec_digits, d.int_digits).chars().collect()),
                }
            }
        }
    }

    /// Store a two-char I/O status code in an FD's STATUS area, if any.
    fn set_status(&mut self, st: usize, code: &str) {
        if st != NO_STATUS {
            self.vars[st] = Value::Str(code.to_string());
        }
    }

    fn cond88_flag(&self, d: &Cond88Def) -> Result<bool, String> {
        if d.any {
            return Ok(true);
        }
        let pv = &self.vars[d.parent];
        if let Some(si) = d.sval {
            let target = &self.comp.strs[si];
            let got = match pv {
                Value::Str(s) => s.trim_end().to_string(),
                Value::Num(n) => {
                    let vd = &self.comp.vars[d.parent];
                    format_num(*n, vd.dec_digits, vd.int_digits)
                }
            };
            Ok(got.trim_end() == target.trim_end())
        } else {
            match pv {
                Value::Num(n) => Ok(*n >= d.lo && *n <= d.hi),
                _ => Err("condition name applied to non-numeric field".into()),
            }
        }
    }

    fn vm_strcat(&mut self, parts: &[crate::bytecode::StrPartDesc], dst: usize) -> Result<(), String> {
        let dlen = self.comp.vars[dst].len.max(0) as usize;
        let mut out: Vec<char> = vec![' '; dlen];
        let mut w = 0usize;
        for p in parts {
            let mut s = self.src_chars(&p.src)?;
            if p.trim {
                while s.last() == Some(&' ') {
                    s.pop();
                }
            }
            let chunk: Vec<char> = match p.delim {
                None | Some(StrDelim::Size) => s,
                Some(StrDelim::Space) => match s.iter().position(|c| *c == ' ') {
                    Some(i) => s[..i].to_vec(),
                    None => s,
                },
                Some(StrDelim::Lit(li)) => {
                    let needle: Vec<char> = self.comp.strs[li].chars().collect();
                    match find_sub(&s, &needle) {
                        Some(i) => s[..i].to_vec(),
                        None => s,
                    }
                }
            };
            for ch in chunk {
                if w >= dlen {
                    break;
                }
                out[w] = ch;
                w += 1;
            }
        }
        self.vars[dst] = Value::Str(out.into_iter().collect());
        Ok(())
    }

    fn vm_strsplit(
        &mut self,
        src: &StrSrc,
        default_delim: &StrDelim,
        dests: &[(usize, Option<StrDelim>)],
        tally: Option<usize>,
    ) -> Result<(), String> {
        let chars = self.src_chars(src)?;
        let n = chars.len();
        let mut off = 0usize;
        let mut count: i64 = 0;
        for (dest, dspec) in dests {
            if off >= n {
                let dlen = self.comp.vars[*dest].len.max(0) as usize;
                self.vars[*dest] = Value::Str(" ".repeat(dlen));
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
            let s: String = chars[seg].iter().collect();
            self.vars[*dest] = VM::convert(Value::Str(s), &self.comp.vars[*dest]);
            off = next;
            count += 1;
        }
        if let Some(t) = tally {
            self.vars[t] = Value::Num(count * 100);
        }
        Ok(())
    }

    fn vm_inspect_count(&mut self, v: usize, tally: usize, mode: u8, target: &StrSrc) -> Result<(), String> {
        let chars = self.src_chars(target)?;
        let hay = self.src_chars(&StrSrc::Var(v))?;
        if chars.is_empty() {
            self.vars[tally] = Value::Num(0);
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
        self.vars[tally] = Value::Num(cnt * 100);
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
        self.vars[v] = VM::convert(Value::Str(result.into_iter().collect()), &self.comp.vars[v]);
        Ok(())
    }

    /// The process exit status the run asks for: RETURN-CODE's value.
    pub fn exit_code(&self) -> i32 {
        match self.comp.return_code.map(|i| &self.vars[i]) {
            Some(Value::Num(n)) => (n / 100) as i32,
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
        loop {
            if self.pc >= self.comp.ins.len() {
                return Ok(());
            }
            let ins = self.comp.ins[self.pc].clone();
            self.pc += 1;
            match ins {
                Ins::PushNum(n) => self.stack.push(Value::Num(n)),
                Ins::PushStr(i) => self.stack.push(Value::Str(self.comp.strs[i].clone())),
                Ins::LoadVar(i) => self.stack.push(self.vars[i].clone()),
                Ins::StoreVar(i) => {
                    let v = self.stack.pop().ok_or("stack underflow")?;
                    let d = &self.comp.vars[i];
                    self.vars[i] = fit_value(VM::convert(v, d), d);
                }
                Ins::LoadVarS(base, count, dep) => {
                    let v = self.stack.pop().ok_or("stack underflow")?;
                    let Value::Num(s) = v else {
                        return Err("subscript must be numeric".into())
                    };
                    let sub = s / 100;
                    let bound = if dep == usize::MAX {
                        count as i64
                    } else {
                        let Value::Num(v) = &self.vars[dep] else {
                            return Err("DEPENDING ON variable must be numeric".into())
                        };
                        *v / 100
                    };
                    if sub < 1 || sub > bound {
                        return Err(format!("subscript {} out of range 1..{}", sub, bound));
                    }
                    self.stack.push(self.vars[base + (sub - 1) as usize].clone());
                }
                Ins::StoreVarS(base, count, dep) => {
                    // stack order: [value, index] — index pushed last, so pop it first
                    let sv = self.stack.pop().ok_or("stack underflow")?;
                    let v = self.stack.pop().ok_or("stack underflow")?;
                    let Value::Num(s) = sv else {
                        return Err("subscript must be numeric".into())
                    };
                    let sub = s / 100;
                    let bound = if dep == usize::MAX {
                        count as i64
                    } else {
                        let Value::Num(v) = &self.vars[dep] else {
                            return Err("DEPENDING ON variable must be numeric".into())
                        };
                        *v / 100
                    };
                    if sub < 1 || sub > bound {
                        return Err(format!("subscript {} out of range 1..{}", sub, bound));
                    }
                    let idx = base + (sub - 1) as usize;
                    let d = &self.comp.vars[idx];
                    self.vars[idx] = fit_value(VM::convert(v, d), d);
                    // per-element REDEFINES sync: the partner element
                    // mirrors the stored value in its own type. For a
                    // byte-group member the alnum side holds the true
                    // storage bytes (zoned/packed), so encode/decode;
                    // otherwise convert like the named-store alias path.
                    if let Some(lk) = self.comp.vars[idx].link {
                        let sd = self.comp.vars[idx].clone();
                        let pd = self.comp.vars[lk].clone();
                        let src = self.vars[idx].clone();
                        if let Some(g) = sd.bgroup.or(pd.bgroup) {
                            if pd.alnum {
                                if let Value::Num(n) = &src {
                                    let mut s: String = bytes::encode(*n, &sd.spec())
                                        .iter().map(|&b| b as char).collect();
                                    let w = pd.len.max(0) as usize;
                                    s.truncate(w);
                                    while s.chars().count() < w { s.push(' '); }
                                    self.vars[lk] = Value::Str(s);
                                }
                            } else if let Value::Str(s) = &src {
                                let bs: Vec<u8> = s.chars().map(|c| c as u8).collect();
                                self.vars[lk] = Value::Num(bytes::decode(&bs, &pd.spec()));
                            }
                        } else {
                            self.vars[lk] = VM::convert(src, &pd);
                        }
                    }
                }
                Ins::Add | Ins::Sub | Ins::Mul | Ins::Div => {
                    let b = self.stack.pop().ok_or("stack underflow")?;
                    let a = self.stack.pop().ok_or("stack underflow")?;
                    let (Value::Num(a), Value::Num(b)) = (a, b) else {
                        return Err("type mismatch in arithmetic".into());
                    };
                    let r = match ins {
                        Ins::Add => a + b,
                        Ins::Sub => a - b,
                        // both scaled by 100: product is scaled by 10000, rescale
                        Ins::Mul => (a * b) / 100,
                        _ => {
                            if b == 0 {
                                return Err("division by zero".into());
                            }
                            // both scaled by 100: result scaled by 100
                            (a * 100) / b
                        }
                    };
                    self.stack.push(Value::Num(r));
                }
                Ins::Cmp(op) => {
                    let b = self.stack.pop().ok_or("stack underflow")?;
                    let a = self.stack.pop().ok_or("stack underflow")?;
                    let r = match (&a, &b) {
                        (Value::Num(x), Value::Num(y)) => cmp_num(*x, *y, op),
                        (Value::Str(x), Value::Str(y)) => cmp_str(trim_end(x), trim_end(y), op),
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
                            self.stack.push(Value::Num(n as i64 * 100))
                        }
                        Value::Num(_) => {
                            return Err("LENGTH requires an alphanumeric argument".into())
                        }
                    }
                }
                Ins::StrFn { v, f } => {
                    let len = self.comp.vars[v].len.max(0) as usize;
                    let cur = match &self.vars[v] {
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
                    self.vars[v] = Value::Str(out);
                }
                Ins::DisplayTrim(i) => {
                    let d = &self.comp.vars[i];
                    let t = display_text(&self.vars[i], d);
                    emit_out(t.trim_end_matches(' '));
                }
                Ins::FnLen => {
                    let v = self.stack.pop().ok_or("stack underflow")?;
                    match v {
                        Value::Str(s) => {
                            // LENGTH is a numeric result: scale ×100
                            self.stack.push(Value::Num(s.chars().count() as i64 * 100))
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
                            self.stack.push(Value::Num(parse_number_str(&s)))
                        }
                        Value::Num(n) => self.stack.push(Value::Num(n)),
                    }
                }
                Ins::FnInt => {
                    let v = self.stack.pop().ok_or("stack underflow")?;
                    match v {
                        // truncate toward zero, keep fixed-point scale
                        Value::Num(a) => self.stack.push(Value::Num((a / 100) * 100)),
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
                    self.callstack.push(Frame::Para(self.pc));
                    self.pc = t;
                }
                Ins::CallUnit { target, binds } => {
                    if self.callstack.len() >= CALL_LIMIT {
                        return Err("call stack overflow".into());
                    }
                    // copy-in: caller field -> callee LINKAGE field, with
                    // the callee's declaration driving any conversion
                    for b in &binds {
                        let v = self.vars[b.src].clone();
                        self.vars[b.dst] = VM::convert(v, &self.comp.vars[b.dst]);
                    }
                    let fb: Vec<(usize, usize, bool)> = binds
                        .iter().map(|b| (b.src, b.dst, b.writeback)).collect();
                    self.callstack.push(Frame::Unit { ret: self.pc, binds: fb });
                    self.pc = target;
                }
                Ins::Ret => {
                    match self.callstack.pop() {
                        Some(Frame::Para(r)) => self.pc = r,
                        Some(Frame::Unit { ret, binds }) => {
                            // BY REFERENCE args copy back into the caller
                            for &(caller, callee, wb) in &binds {
                                if wb {
                                    let v = self.vars[callee].clone();
                                    self.vars[caller] =
                                        VM::convert(v, &self.comp.vars[caller]);
                                }
                            }
                            self.pc = ret;
                        }
                        None => {} // fall through to next paragraph / end
                    }
                }
                Ins::DisplayVar(i) => {
                    let d = &self.comp.vars[i];
                    emit_out(&display_text(&self.vars[i], d));
                }
                Ins::DisplayVarS(base, count, dep) => {
                    let iv = self.stack.pop().ok_or("stack underflow")?;
                    let Value::Num(s) = iv else {
                        return Err("subscript must be numeric".into())
                    };
                    let sub = s / 100;
                    let bound = if dep == usize::MAX {
                        count as i64
                    } else {
                        let Value::Num(v) = &self.vars[dep] else {
                            return Err("DEPENDING ON variable must be numeric".into())
                        };
                        *v / 100
                    };
                    if sub < 1 || sub > bound {
                        return Err(format!("subscript {} out of range 1..{}", sub, bound));
                    }
                    let idx = base + (sub - 1) as usize;
                    let d = &self.comp.vars[idx];
                    emit_out(&display_text(&self.vars[idx], d));
                }
                Ins::DisplayStr(i) => match self.comp.hexstrs.get(&i) {
                    Some(raw) => emit_bytes(raw),
                    None => emit_out(&self.comp.strs[i]),
                },
                Ins::DisplayNum(n) => {
                    // n is scaled by 100; print cleanly
                    if n % 100 == 0 {
                        emit_out(&(n / 100).to_string());
                    } else {
                        emit_out(&format!("{}.{:02}", n / 100, (n % 100).abs()));
                    }
                }
                Ins::Cond88(i) => {
                    let f = self.cond88_flag(&self.comp.cond88[i])?;
                    self.stack.push(Value::Num(if f { 1 } else { 0 }));
                }
                Ins::StrCat { parts, dst } => self.vm_strcat(&parts, dst)?,
                Ins::StrSplit { src, default_delim, dests, tally } => {
                    self.vm_strsplit(&src, &default_delim, &dests, tally)?
                }
                Ins::InspectCount { v, tally, mode, target } => {
                    self.vm_inspect_count(v, tally, mode, &target)?
                }
                Ins::InspectReplace { v, mode, from, to } => {
                    self.vm_inspect_replace(v, mode, &from, &to)?
                }
                Ins::Newline => emit_out("\n"),
                Ins::OpenFile { name, fidx, mode, st } => {
                    let fname = self.comp.strs[name].clone();
                    let r = if mode == 0 {
                        OpenOptions::new().read(true).open(&fname)
                    } else {
                        OpenOptions::new().write(true).create(true).truncate(true).open(&fname)
                    };
                    match r {
                        Ok(h) => {
                            self.files.insert(fidx, h);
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
                    if let Some(h) = self.files.get_mut(&fidx) {
                        let mut buf = match &self.vars[rec] {
                            Value::Str(s) => s.as_bytes().to_vec(),
                            Value::Num(n) => format_num(*n, 0, 0).into_bytes(),
                        };
                        buf.resize(len, b' ');
                        buf.truncate(len);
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
                    if let Some(h) = self.files.get_mut(&fidx) {
                        let mut buf = vec![0u8; len];
                        match h.read(&mut buf) {
                            Ok(0) => { self.set_status(st, "10"); } // end of file
                            Ok(n) => {
                                buf.truncate(n);
                                buf.resize(len, b' ');
                                self.vars[rec] =
                                    Value::Str(String::from_utf8_lossy(&buf).into_owned());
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
                Ins::AliasCopy { src, dst } => {
                    let v = self.vars[src].clone();
                    self.vars[dst] = VM::convert(v, &self.comp.vars[dst]);
                }
                Ins::ByteSync { g, stored } => {
                    let grp = self.comp.byte_groups[g].clone();
                    if stored == grp.num {
                        // numeric member written: re-encode its value into the
                        // shared buffer, preserving any trailing bytes
                        let n = match self.vars[grp.num].clone() {
                            Value::Num(x) => x, _ => 0
                        };
                        let raw = bytes::encode(n, &grp.spec());
                        let mut chars: Vec<char> = match &self.vars[grp.alnum] {
                            Value::Str(s) => s.chars().collect(),
                            _ => Vec::new(),
                        };
                        for (k, b) in raw.iter().enumerate() {
                            if k < chars.len() {
                                chars[k] = *b as char;
                            }
                        }
                        self.vars[grp.alnum] = Value::Str(chars.into_iter().collect());
                    } else {
                        // alnum member written: strict-decode the buffer bytes
                        let bs: Vec<u8> = match &self.vars[grp.alnum] {
                            Value::Str(s) => s.chars().map(|c| c as u8).collect(),
                            _ => Vec::new(),
                        };
                        self.vars[grp.num] = Value::Num(bytes::decode(&bs, &grp.spec()));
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
