//! WebAssembly back end: compiles a program to one small, self-contained
//! `.wasm` module (no VM and no compiler inside it).
//!
//! The module is a WASI preview 1 command: it exports `memory` and
//! `_start`, and imports only the `wasi_snapshot_preview1` functions it
//! uses (`fd_write` for DISPLAY, `path_open` and friends for files,
//! `proc_exit`). Any WASI runtime runs it; in a browser,
//! `docs/cobol-wasm.js` supplies them. A `CALL` that no program unit
//! answers imports the function of that name from `env`, so COBOL can call
//! JavaScript (or C) with 32-bit integers and addresses.
//!
//! How it works, in the order of this file:
//! - `flow.rs` turns the bytecode into functions. Every `PERFORM`ed
//!   paragraph and `CALL`ed unit becomes one WebAssembly function, and its
//!   jumps become structured control flow.
//! - Straight-line code: the bytecode's value stack exists only at compile
//!   time, as code that computes each value (`Val`), so an expression turns
//!   into one WebAssembly expression.
//! - Storage is the VM's (`VarDecl::off`/`size`). A number nothing else
//!   can see the bytes of lives in a WebAssembly global instead.
//! - `rt.wat` has the run-time routines; only the used ones are linked in.
//!
//! The VM is the reference: a program's output must match it byte for byte.

mod asm;
mod flow;

use std::collections::{HashMap, HashSet};

use crate::ast::{CmpOp, Usage};
use crate::bytecode::{Compiled, Ins, NO_STATUS, StrDelim, StrSrc, VarDecl};
use crate::vm;
use asm::{Code, Func, Module, Pool, Runtime, Sig, Ty, op};

type Res<T> = Result<T, String>;

const IOV: usize = 0; // 24 bytes: iovec (8), WASI results (8), spare
const NUM: usize = 24; // the buffer numbers are formatted in
const OUT_CAP: usize = 2048;
const PAGE: usize = 65536;
/// The largest value `i64` arithmetic on scaled numbers can hold.
const MAX: i128 = i64::MAX as i128;

/// Compile a program to a WebAssembly module.
pub fn build(comp: &Compiled) -> Res<Vec<u8>> {
    Gen::new(comp).module()
}

// ============================== values ==============================

/// A value on the bytecode's stack: the code that computes it.
#[derive(Clone)]
enum Val {
    Num(Num),
    /// A truth value, as an i32 that is 0 or 1.
    Bool(Code),
    /// The address of an item, for a CALL ... BY REFERENCE: an i32.
    Addr(Code),
    /// Text: the code leaves its address, then its length unless that is
    /// known here.
    Str { code: Code, len: Option<usize> },
}

/// A number, as an i64: an integer at the decimal places the code
/// generator knows it has.
#[derive(Clone)]
struct Num {
    code: Code,
    /// No absolute value is above this (`MAX`: not known).
    mag: i128,
    /// The value, when it is known here.
    known: Option<i64>,
}

impl Num {
    fn new(code: Code, mag: i128) -> Num {
        Num { code, mag: mag.min(MAX), known: None }
    }

    fn constant(v: i64) -> Num {
        let mut code = Code::new();
        code.i64c(v);
        Num { code, mag: (v as i128).abs().min(MAX), known: Some(v) }
    }

    /// Code leaving the number.
    fn val(&self) -> Code {
        self.code.clone()
    }

    /// `self` times 10^k (k > 0), or divided by 10^-k toward zero.
    fn scale(&self, k: i32) -> Num {
        if k == 0 {
            return self.clone();
        }
        if let Some(v) = self.known {
            return Num::constant(crate::ast::rescale(v, k.min(0).abs(), k.max(0)));
        }
        let mut c = self.code.clone();
        if k > 0 {
            c.i64c(pow10(k.min(18)) as i64).op(op::I64_MUL);
            Num::new(c, self.mag.saturating_mul(pow10(k.min(18))))
        } else if -k > 18 {
            Num::constant(0)
        } else {
            c.i64c(pow10(-k) as i64).op(op::I64_DIV_S);
            Num::new(c, self.mag / pow10(-k))
        }
    }
}

/// Where an item is: code for the part of its address that is computed
/// (none: a fixed address), plus a constant.
#[derive(Clone)]
struct Addr {
    code: Code,
    off: usize,
}

impl Addr {
    fn fixed(off: usize) -> Addr {
        Addr { code: Code::new(), off }
    }
    /// Code leaving the whole address.
    fn whole(&self) -> Code {
        let mut c = self.code.clone();
        if c.is_empty() {
            c.i32c(self.off as i64);
        } else if self.off != 0 {
            c.i32c(self.off as i64).op(op::I32_ADD);
        }
        c
    }
    /// Code leaving what a load or store takes besides its offset.
    fn base(&self) -> Code {
        let mut c = self.code.clone();
        if c.is_empty() {
            c.i32c(0);
        }
        c
    }
}

/// Where a slot's value is kept.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    Memory,
    /// A WebAssembly global holding the number as its field does: an
    /// integer counting units of the field's last decimal place.
    Global(usize),
}

// ============================== the generator ==============================

/// What the module's memory and functions need, gathered while compiling.
struct Gen<'a> {
    comp: &'a Compiled,
    place: Vec<Place>,
    /// Storage starts here; slot `i` is at `store + vars[i].off`.
    store: usize,
    /// Bytes per number buffer (three of them, from `NUM`).
    num_size: usize,
    /// File descriptors, 4 bytes for each file of the program.
    files: usize,
    /// A buffer for text being built.
    scratch: usize,
    scratch_size: usize,
    out: usize,
    /// Literals start here.
    pool_at: usize,
    pool: Pool,
    globals: Vec<(Ty, i64)>,
    named_globals: HashMap<String, usize>,
    c_calls: Vec<(String, Sig)>,
    /// Some PERFORM or CALL can reach itself: count the active calls.
    recursive: bool,
    /// The program writes output, so its end must flush the buffer.
    shows: bool,
    /// The program can set RETURN-CODE.
    sets_rc: bool,
}

impl asm::Env for Gen<'_> {
    fn constant(&mut self, name: &str) -> i64 {
        let text: &[u8] = match name {
            "IOV" => return IOV as i64,
            // the PROGRAM COLLATING SEQUENCE's weights ($compare_w only)
            "COLL" => {
                let w = self.comp.collate.clone().unwrap_or_else(|| (0..=255u8).collect());
                return self.literal(&w) as i64;
            }
            "NUM" => return NUM as i64,
            "OUT" => return self.out as i64,
            "CAP" => return OUT_CAP as i64,
            "ERRTXT" => b"runtime error: ",
            "LINETXT" => b" (line ",
            "CLOSETXT" => b")",
            "NLTXT" => b"\n",
            "DEEPTXT" => b"call stack overflow",
            "SUBTXT" => b"subscript ",
            "RANGETXT" => b" out of range 1..",
            "REFTXT" => b"reference modification (",
            "COLONTXT" => b":",
            "REFOFTXT" => b") out of range of ",
            "OPENTXT" => b" (",
            "BYTESTXT" => b" bytes)",
            _ => panic!("rt.wat: no constant ${}", name),
        };
        self.literal(text) as i64
    }

    fn global(&mut self, name: &str) -> usize {
        if let Some(&g) = self.named_globals.get(name) {
            return g;
        }
        self.globals.push((Ty::I32, 0));
        self.named_globals.insert(name.to_string(), self.globals.len() - 1);
        self.globals.len() - 1
    }
}

fn wasi_sig(name: &str) -> Option<Sig> {
    use Ty::*;
    let (params, results) = match name {
        "fd_write" | "fd_read" => (vec![I32, I32, I32, I32], vec![I32]),
        "fd_close" => (vec![I32], vec![I32]),
        "path_open" => (vec![I32, I32, I32, I32, I32, I64, I64, I32, I32], vec![I32]),
        "proc_exit" => (vec![I32], vec![]),
        _ => return None,
    };
    Some(Sig { params, results })
}

fn align8(n: usize) -> usize {
    n.div_ceil(8) * 8
}

fn pow10(n: i32) -> i128 {
    10i128.pow(n.clamp(0, 36) as u32)
}

/// Digits of a field's stored integer.
fn stored_digits(d: &VarDecl) -> i32 {
    (d.int_digits + d.dec_digits).clamp(0, 18)
}

/// No integer stored in the field is above this.
fn stored_max(d: &VarDecl) -> i128 {
    match d.usage {
        Usage::Display => pow10(stored_digits(d)) - 1,
        Usage::Packed => 2 * pow10(2 * d.size as i32 - 1),
        Usage::BinBig | Usage::BinNative if d.size >= 8 => MAX,
        Usage::BinBig | Usage::BinNative => 1i128 << (8 * d.size),
    }
}

impl<'a> Gen<'a> {
    fn new(comp: &'a Compiled) -> Gen<'a> {
        let widest = comp.vars.iter().filter(|d| !d.alnum)
            .map(|d| d.int_digits.max(0) + d.dec_digits.max(0)).max().unwrap_or(0);
        let num_size = align8(widest as usize + 24);
        let files = NUM + 3 * num_size;
        let mut nfiles = 0;
        let mut scratch_size = 0;
        let size = |i: usize| comp.vars[i].size.max(num_size);
        for ins in &comp.ins {
            let need = match ins {
                Ins::OpenFile { fidx, .. } | Ins::CloseFile { fidx } => {
                    nfiles = nfiles.max(fidx + 1);
                    0
                }
                Ins::WriteRec { fidx, len, .. } | Ins::ReadRec { fidx, len, .. } => {
                    nfiles = nfiles.max(fidx + 1);
                    *len
                }
                Ins::StrCat { dst, .. } => comp.vars[*dst].size,
                Ins::StrSplit { src: StrSrc::Var(v), .. } => size(*v),
                Ins::InspectReplace { v, .. } => size(*v),
                _ => 0,
            };
            scratch_size = scratch_size.max(need);
        }
        let scratch = align8(files + 4 * nfiles);
        let out = align8(scratch + scratch_size);
        let store = out + OUT_CAP;
        Gen {
            comp,
            place: vec![Place::Memory; comp.vars.len()],
            store,
            num_size,
            files,
            scratch,
            scratch_size,
            out,
            pool_at: store + comp.mem_size,
            pool: Pool::default(),
            globals: Vec::new(),
            named_globals: HashMap::new(),
            c_calls: Vec::new(),
            recursive: false,
            shows: comp.ins.iter().any(|i| matches!(i, Ins::DisplayVar(_) | Ins::DisplayVarS(..) | Ins::DisplayTrim(_)
                | Ins::DisplayStr(_) | Ins::DisplayNum(_) | Ins::DisplayPop | Ins::Newline)),
            sets_rc: false,
        }
    }

    /// The address of literal `b`.
    fn literal(&mut self, b: &[u8]) -> usize {
        self.pool_at + self.pool.add(b)
    }

    /// The bytes of string constant `i`: a hex literal's are its own, any
    /// other's are its UTF-8, as the native back end has it.
    fn str_bytes(&self, i: usize) -> Vec<u8> {
        self.comp.hexstrs.get(&i).cloned().unwrap_or_else(|| self.comp.strs[i].as_bytes().to_vec())
    }

    /// Number buffer `k`.
    fn num_buf(&self, k: usize) -> usize {
        NUM + k * self.num_size
    }

    /// Which slots the program uses, and through their bytes or only as
    /// whole numbers.
    fn used_slots(&self) -> (HashSet<usize>, HashSet<usize>) {
        let mut used = HashSet::new();
        let mut raw = HashSet::new();
        let table = |base: usize, count: usize, dep: usize,
                         used: &mut HashSet<usize>, raw: &mut HashSet<usize>| {
            for i in base..base + count.max(1) {
                raw.insert(i);
            }
            if dep != usize::MAX {
                used.insert(dep);
            }
        };
        for ins in &self.comp.ins {
            match ins {
                Ins::LoadVar(i) | Ins::StoreVar(i) | Ins::DisplayVar(i) | Ins::DisplayTrim(i)
                | Ins::StrFn { v: i, .. } => {
                    used.insert(*i);
                }
                Ins::LoadVarS(b, c, d) | Ins::StoreVarS(b, c, d) | Ins::DisplayVarS(b, c, d) => {
                    table(*b, *c, *d, &mut used, &mut raw);
                }
                Ins::LoadRef { base, count, dep, .. } | Ins::StoreRef { base, count, dep, .. }
                | Ins::PushAddr { base, count, dep, .. } => {
                    table(*base, *count, *dep, &mut used, &mut raw);
                }
                Ins::Cond88(i) => {
                    used.insert(self.comp.cond88[*i].parent);
                }
                Ins::StrCat { parts, dst } => {
                    used.insert(*dst);
                    used.extend(parts.iter().filter_map(|p| src_slot(&p.src)));
                }
                Ins::StrSplit { src, dests, tally, .. } => {
                    used.extend(src_slot(src));
                    used.extend(dests.iter().map(|d| d.0));
                    used.extend(tally);
                }
                Ins::InspectCount { v, tally, target, .. } => {
                    used.extend([*v, *tally]);
                    used.extend(src_slot(target));
                }
                Ins::InspectReplace { v, from, to, .. } => {
                    used.insert(*v);
                    used.extend(src_slot(from));
                    used.extend(src_slot(to));
                }
                Ins::OpenFile { st, .. } => {
                    if *st != NO_STATUS {
                        used.insert(*st);
                    }
                }
                Ins::WriteRec { rec, st, .. } | Ins::ReadRec { rec, st, .. } => {
                    raw.insert(*rec);
                    if *st != NO_STATUS {
                        used.insert(*st);
                    }
                }
                Ins::CallUnit { binds, .. } => {
                    for b in binds {
                        used.extend([b.src, b.dst]);
                    }
                }
                _ => {}
            }
        }
        (used, raw)
    }

    /// Give every number whose bytes nothing else can see a global, and
    /// return the storage bytes the program can still see.
    fn place_slots(&mut self) -> Vec<bool> {
        let (used, raw) = self.used_slots();
        self.sets_rc = self.comp.return_code.is_some_and(|i| used.contains(&i) || raw.contains(&i));
        let vars = &self.comp.vars;
        let mut views = vec![0u8; self.comp.mem_size];
        let mut all: Vec<usize> = used.union(&raw).copied().collect();
        all.sort_unstable();
        for &i in &all {
            for b in &mut views[vars[i].off..vars[i].off + vars[i].size] {
                *b = b.saturating_add(1);
            }
        }
        let init = vm::init_mem(self.comp);
        let mut live: Vec<bool> = views.iter().map(|&n| n > 0).collect();
        for &i in &all {
            let d = &vars[i];
            let bytes = d.off..d.off + d.size;
            // a word must hold every value the PICTURE lets through
            let fits = match d.usage {
                Usage::Display | Usage::Packed => true,
                _ => d.signed && d.dec_digits <= 2
                    && pow10(d.int_digits + d.dec_digits) <= 1i128 << (8 * d.size - 1),
            };
            if d.alnum || d.group || raw.contains(&i) || !fits || !(0..=16).contains(&d.int_digits)
                || d.int_digits + d.dec_digits.max(0) > 18
                || views[bytes.clone()].iter().any(|&n| n != 1) {
                continue;
            }
            let v = vm::decode_num(&init[bytes.clone()], d);
            self.globals.push((Ty::I64, v));
            self.place[i] = Place::Global(self.globals.len() - 1);
            live[bytes].fill(false);
        }
        live
    }

    fn module(mut self) -> Res<Vec<u8>> {
        let live = self.place_slots();
        let ends = flow::Ends {
            is_end: &self.comp.is_end,
            ends_at: &self.comp.ends_at,
        };
        let plan = flow::plan(&self.comp.ins, &ends)?;
        self.recursive = plan.recursive;
        let mut funcs = Vec::new();
        for f in &plan.funcs {
            funcs.push(FnGen::new(&mut self).func(f)?);
        }

        // link in the run-time routines the code calls, and what they call
        let rt = Runtime::new();
        let mut have: HashSet<String> = funcs.iter().map(|f| f.name.clone()).collect();
        let mut wasi: Vec<&'static str> = Vec::new();
        let mut k = 0;
        while k < funcs.len() {
            let mut names: Vec<String> = Module::callees(&funcs[k]).map(|s| s.to_string()).collect();
            names.dedup();
            for n in names {
                if !have.insert(n.clone()) || n.starts_with("env.") {
                    continue;
                }
                if rt.has(&n) {
                    funcs.push(rt.assemble(&n, &mut self));
                } else {
                    let known = ["fd_write", "fd_read", "fd_close", "path_open", "proc_exit"];
                    wasi.push(known.iter().find(|w| **w == n)
                        .ok_or_else(|| format!("internal: no routine ${}", n))?);
                }
            }
            k += 1;
        }
        let mut imports: Vec<(String, String, Sig)> = wasi.iter()
            .map(|w| ("wasi_snapshot_preview1".to_string(), w.to_string(), wasi_sig(w).unwrap()))
            .collect();
        imports.extend(self.c_calls.iter().map(|(n, s)| ("env".to_string(), n.clone(), s.clone())));

        // initial memory: storage the program can see, then the literals
        let init = vm::init_mem(self.comp);
        let mut image: Vec<u8> = init.iter().zip(&live).map(|(&b, &l)| if l { b } else { 0 }).collect();
        image.extend_from_slice(&self.pool.bytes);
        let (data, fills) = segments(&image, self.store);
        if !fills.is_empty() {
            let mut c = Code::new();
            for (at, b, n) in fills {
                c.i32c(at as i64).i32c(b as i64).i32c(n as i64).fill();
            }
            let main = &mut funcs[0];
            c.add(&main.code);
            main.code = c;
        }
        let pages = (self.store + image.len()).div_ceil(PAGE).max(1);
        if pages > PAGE {
            return Err("the program's storage is over WebAssembly's 4 GiB".into());
        }
        Ok(Module { imports, funcs, globals: self.globals, pages, data, start: "main".into() }.encode())
    }
}

fn src_slot(s: &StrSrc) -> Option<usize> {
    match s {
        StrSrc::Var(i) => Some(*i),
        StrSrc::Lit(_) => None,
    }
}

/// Bytes at an address.
type Segment = (usize, Vec<u8>);

/// Split a memory image into data segments and, for long runs of one byte,
/// fills (address, byte, count) the program does when it starts. Memory
/// starts as zeros, so runs of those cost nothing.
fn segments(image: &[u8], base: usize) -> (Vec<Segment>, Vec<(usize, u8, usize)>) {
    let mut data: Vec<Segment> = Vec::new();
    let mut fills = Vec::new();
    let mut open = false;
    let mut i = 0;
    while i < image.len() {
        let b = image[i];
        let n = image[i..].iter().take_while(|&&x| x == b).count();
        if n >= if b == 0 { 8 } else { 24 } {
            if b != 0 {
                fills.push((base + i, b, n));
            }
            open = false;
        } else {
            if !open {
                data.push((base + i, Vec::new()));
                open = true;
            }
            data.last_mut().unwrap().1.extend_from_slice(&image[i..i + n]);
        }
        i += n;
    }
    for (_, d) in &mut data {
        while d.last() == Some(&0) {
            d.pop();
        }
    }
    data.retain(|(_, d)| !d.is_empty());
    (data, fills)
}

// ============================== one function ==============================

/// The shape of a value kept in locals from one block to the next.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Shape {
    Num,
    Bool,
    Str,
}

struct FnGen<'g, 'a> {
    g: &'g mut Gen<'a>,
    locals: Vec<Ty>,
    /// Locals free to use again, by type.
    free: Vec<(Ty, usize)>,
    /// Locals taken since the value stack was last empty.
    taken: Vec<(Ty, usize)>,
    /// Locals holding the value stack between blocks: (depth, shape).
    carry: HashMap<(usize, u8), usize>,
    code: Code,
    stack: Vec<Val>,
    /// Constant DISPLAY output not written yet.
    text: Vec<u8>,
    line: u32,
}

impl<'g, 'a> FnGen<'g, 'a> {
    fn new(g: &'g mut Gen<'a>) -> Self {
        FnGen { g, locals: Vec::new(), free: Vec::new(), taken: Vec::new(), carry: HashMap::new(),
                code: Code::new(), stack: Vec::new(), text: Vec::new(), line: 0 }
    }

    fn func(mut self, f: &flow::Fun) -> Res<Func> {
        let is_main = f.entry.is_none();
        let mut entry: Vec<Option<Vec<Shape>>> = vec![None; f.blocks.len()];
        entry[0] = Some(Vec::new());
        let mut bodies: Vec<flow::Body> = vec![flow::Body::default(); f.blocks.len()];
        for &b in &f.order {
            let blk = &f.blocks[b];
            let shapes = entry[b].clone().ok_or("internal: a block no path reaches")?;
            self.resume(&shapes);
            for part in &blk.parts {
                match part {
                    flow::Part::Ins(pc) => self.ins(*pc, is_main)?,
                    flow::Part::Perform(pc) => {
                        self.end_text();
                        self.code.call(&flow::name(*pc));
                    }
                    flow::Part::Stop => {
                        self.end_text();
                        match self.return_code() {
                            Some(c) => self.code.add(&c),
                            None => self.code.i32c(0),
                        };
                        self.code.call("exit").op(op::UNREACHABLE);
                    }
                }
            }
            self.end_text();
            let cond = match &blk.end {
                flow::End::If(..) => {
                    let v = self.pop()?;
                    Some(self.truth(v))
                }
                _ => None,
            };
            let shapes = self.suspend()?;
            for s in blk.end.succs() {
                match &entry[s] {
                    None => entry[s] = Some(shapes.clone()),
                    Some(e) if *e == shapes => {}
                    Some(_) => return Err("internal: paths join with different values".into()),
                }
            }
            bodies[b] = flow::Body { code: std::mem::take(&mut self.code), cond };
        }
        let mut code = flow::structure(f, bodies, |t| {
            self.locals.push(t);
            self.locals.len() - 1
        });
        if is_main {
            // however the run ends: write the output, report RETURN-CODE
            let mut c = Code::new();
            c.open(op::BLOCK).add(&code).op(op::END);
            if self.g.shows {
                c.i32c(1).call("flush");
            }
            if let Some(rc) = self.return_code() {
                let t = self.local(Ty::I32);
                c.add(&rc).op_u(op::LOCAL_TEE, t).open(op::IF)
                    .op_u(op::LOCAL_GET, t).call("proc_exit").op(op::END);
            }
            code = c;
        }
        Ok(Func {
            name: f.entry.map(flow::name).unwrap_or_else(|| "main".into()),
            sig: Sig { params: vec![], results: vec![] },
            locals: self.locals,
            code,
        })
    }

    /// Code for the exit status, if the program can set one.
    fn return_code(&mut self) -> Option<Code> {
        let rc = self.g.comp.return_code?;
        if !self.g.sets_rc {
            return None;
        }
        let rd = self.g.comp.vars[rc].dec_digits.max(0);
        let mut c = self.load_num(rc).scale(-rd).code;
        c.op(op::I32_WRAP_I64);
        Some(c)
    }

    // ---- locals and the value stack ----

    /// A local that is free until the value stack is next empty.
    fn local(&mut self, t: Ty) -> usize {
        let i = match self.free.iter().position(|(u, _)| *u == t) {
            Some(k) => self.free.swap_remove(k).1,
            None => {
                self.locals.push(t);
                self.locals.len() - 1
            }
        };
        self.taken.push((t, i));
        i
    }

    fn carried(&mut self, depth: usize, part: u8, t: Ty) -> usize {
        if let Some(&i) = self.carry.get(&(depth, part)) {
            return i;
        }
        self.locals.push(t);
        self.carry.insert((depth, part), self.locals.len() - 1);
        self.locals.len() - 1
    }

    /// Put the value stack into locals at the end of a block; `resume`
    /// takes it out at the start of the next one.
    fn suspend(&mut self) -> Res<Vec<Shape>> {
        let vals = std::mem::take(&mut self.stack);
        let mut shapes = Vec::new();
        for (d, v) in vals.into_iter().enumerate() {
            match v {
                Val::Num(n) => {
                    let l = self.carried(d, 0, Ty::I64);
                    self.code.add(&n.val()).op_u(op::LOCAL_SET, l);
                    shapes.push(Shape::Num);
                }
                Val::Bool(c) => {
                    let l = self.carried(d, 1, Ty::I32);
                    self.code.add(&c).op_u(op::LOCAL_SET, l);
                    shapes.push(Shape::Bool);
                }
                Val::Str { code, len } => {
                    let (p, l) = (self.carried(d, 2, Ty::I32), self.carried(d, 3, Ty::I32));
                    self.code.add(&with_len(&code, len)).op_u(op::LOCAL_SET, l).op_u(op::LOCAL_SET, p);
                    shapes.push(Shape::Str);
                }
                Val::Addr(_) => return Err("internal: an address outlives its CALL".into()),
            }
        }
        let taken = std::mem::take(&mut self.taken);
        self.free.extend(taken);
        Ok(shapes)
    }

    fn resume(&mut self, shapes: &[Shape]) {
        for (d, s) in shapes.iter().enumerate() {
            let mut c = Code::new();
            let v = match s {
                Shape::Num => {
                    c.op_u(op::LOCAL_GET, self.carry[&(d, 0)]);
                    Val::Num(Num::new(c, MAX))
                }
                Shape::Bool => {
                    c.op_u(op::LOCAL_GET, self.carry[&(d, 1)]);
                    Val::Bool(c)
                }
                Shape::Str => {
                    c.op_u(op::LOCAL_GET, self.carry[&(d, 2)]).op_u(op::LOCAL_GET, self.carry[&(d, 3)]);
                    Val::Str { code: c, len: None }
                }
            };
            self.stack.push(v);
        }
    }

    fn pop(&mut self) -> Res<Val> {
        self.stack.pop().ok_or_else(|| "internal: stack underflow".to_string())
    }

    /// A value as a number. A truth value counts as 0 or 1.
    fn num(&mut self, v: Val, what: &str) -> Num {
        match v {
            Val::Num(n) => n,
            Val::Bool(mut c) => {
                c.op(op::I64_EXTEND_I32_U);
                Num::new(c, 1)
            }
            Val::Addr(mut c) => {
                c.op(op::I64_EXTEND_I32_U);
                Num::new(c, MAX)
            }
            Val::Str { .. } => {
                let mut c = self.raise(what);
                c.op(op::UNREACHABLE);
                Num::new(c, MAX)
            }
        }
    }

    fn pop_num(&mut self, what: &str) -> Res<Num> {
        let v = self.pop()?;
        Ok(self.num(v, what))
    }

    /// Code leaving an i32 that is 0 if and only if the value is 0.
    fn truth(&mut self, v: Val) -> Code {
        match v {
            Val::Bool(c) | Val::Addr(c) => c,
            Val::Num(n) => {
                let mut c = Code::new();
                match n.known {
                    Some(k) => c.i32c((k != 0) as i64),
                    None => c.add(&n.code).i64c(0).op(op::I64_NE),
                };
                c
            }
            Val::Str { .. } => {
                let mut c = Code::new();
                c.i32c(0);
                c
            }
        }
    }

    /// Code that ends the run with an error.
    fn raise(&mut self, msg: &str) -> Code {
        let mut c = Code::new();
        let p = self.g.literal(msg.as_bytes());
        c.i32c(p as i64).i32c(msg.len() as i64).i32c(self.line as i64).call("raise");
        c
    }

    // ---- items ----

    fn slot_addr(&self, i: usize) -> Addr {
        Addr::fixed(self.g.store + self.g.comp.vars[i].off)
    }

    /// Where the element a popped subscript selects is, bounds-checked.
    /// With a subscript known here this is the element's own slot.
    fn element(&mut self, base: usize, count: usize, dep: usize) -> Res<(usize, Addr)> {
        let idx = self.pop_num("subscript must be numeric")?;
        let comp = self.g.comp;
        let vars = &comp.vars;
        if let (Some(k), true) = (idx.known, dep == usize::MAX) {
            if k >= 1 && k <= count as i64 {
                let slot = base + (k - 1) as usize;
                return Ok((slot, self.slot_addr(slot)));
            }
        }
        let off = |k: usize| vars[base + k].off;
        let stride = if count > 1 { off(1) as i64 - off(0) as i64 } else { 0 };
        let even = (0..count).all(|k| off(k) as i64 == off(0) as i64 + k as i64 * stride);
        let offs: Vec<u8> = (0..count).flat_map(|k| (off(k) as u32).to_le_bytes()).collect();
        let mut c = idx.code;
        if dep == usize::MAX {
            c.i64c(count as i64);
        } else {
            let dd = vars[dep].dec_digits.max(0);
            c.add(&self.load_num(dep).scale(-dd).code);
        }
        c.i32c(self.line as i64).call("sub");
        let at = if even {
            if stride != 1 {
                c.i32c(stride).op(op::I32_MUL);
            }
            self.g.store + self.g.comp.vars[base].off
        } else {
            // elements that aren't evenly spaced (a table in a table of
            // records) have their offsets listed
            let t = self.g.literal(&offs);
            c.i32c(2).op(op::I32_SHL).mem(op::I32_LOAD, t);
            self.g.store
        };
        Ok((base, Addr { code: c, off: at }))
    }

    fn element_or_slot(&mut self, base: usize, count: usize, dep: usize, sub: bool) -> Res<(usize, Addr)> {
        if sub { self.element(base, count, dep) } else { Ok((base, self.slot_addr(base))) }
    }

    fn load_num(&self, i: usize) -> Num {
        match self.g.place[i] {
            Place::Memory => self.load_num_at(i, &self.slot_addr(i)),
            Place::Global(g) => {
                let mut c = Code::new();
                c.op_u(op::GLOBAL_GET, g);
                let d = &self.g.comp.vars[i];
                from_stored(c, d, pow10(stored_digits(d)) - 1)
            }
        }
    }

    /// The value of numeric slot `i` (or of an element like it) at `a`.
    fn load_num_at(&self, i: usize, a: &Addr) -> Num {
        let d = &self.g.comp.vars[i];
        let mut c;
        match d.usage {
            Usage::Display => {
                c = a.whole();
                c.i32c(stored_digits(d) as i64).call("zoned_get");
            }
            Usage::Packed => {
                c = a.whole();
                c.i32c(d.size as i64).call("packed_get");
            }
            Usage::BinNative | Usage::BinBig if d.size == 1 || d.usage == Usage::BinNative => {
                c = a.base();
                let b = match (d.size, d.signed) {
                    (1, true) => op::I64_LOAD8_S,
                    (1, false) => op::I64_LOAD8_U,
                    (2, true) => op::I64_LOAD16_S,
                    (2, false) => op::I64_LOAD16_U,
                    (4, true) => op::I64_LOAD32_S,
                    (4, false) => op::I64_LOAD32_U,
                    _ => op::I64_LOAD,
                };
                c.mem(b, a.off);
            }
            _ => {
                c = a.whole();
                c.i32c(d.size as i64).call("big_get");
                if !d.signed && d.size < 8 {
                    c.i64c((1i64 << (8 * d.size)) - 1).op(op::I64_AND);
                }
            }
        }
        from_stored(c, d, stored_max(d))
    }

    /// Slot `i` as a value.
    fn load(&self, i: usize) -> Val {
        if self.g.comp.vars[i].alnum {
            self.load_at(i, &self.slot_addr(i))
        } else {
            Val::Num(self.load_num(i))
        }
    }

    fn load_at(&self, i: usize, a: &Addr) -> Val {
        let d = &self.g.comp.vars[i];
        if d.alnum {
            Val::Str { code: a.whole(), len: Some(d.size) }
        } else {
            Val::Num(self.load_num_at(i, a))
        }
    }

    /// Store `v` in slot `i`. `fit`: cut a number to the PICTURE, as a
    /// COBOL store does; the field's bytes cut it to their size anyway.
    fn store(&mut self, i: usize, v: Val, fit: bool) {
        if self.g.place[i] == Place::Memory {
            let a = self.slot_addr(i);
            self.store_at(i, &a, v, fit);
            return;
        }
        let Place::Global(g) = self.g.place[i] else { return };
        let n = self.to_num(v, self.g.comp.vars[i].dec_digits);
        let c = to_stored(&n, &self.g.comp.vars[i], true);
        self.code.add(&c).op_u(op::GLOBAL_SET, g);
    }

    /// Copy item `from` to `to` for a CALL, as vm::convert_from does: a
    /// number keeps its value at the other field's decimal places, or
    /// goes to text as its own field shows it.
    fn bind(&mut self, from: usize, to: usize) {
        let (f, t) = (&self.g.comp.vars[from], &self.g.comp.vars[to]);
        let v = match self.load(from) {
            Val::Num(n) if !t.alnum => Val::Num(n.scale(t.dec_digits.max(0) - f.dec_digits.max(0))),
            Val::Num(n) => self.format(&n, f.int_digits, f.dec_digits, 0),
            v => v,
        };
        self.store(to, v, false);
    }

    /// `v` for a numeric field of `dec` decimal places: text is read as a
    /// number at those places.
    fn to_num(&mut self, v: Val, dec: i32) -> Num {
        match v {
            Val::Str { code, len } => {
                let mut c = with_len(&code, len);
                c.i32c(dec.clamp(0, 18) as i64).call("parse");
                Num::new(c, MAX)
            }
            v => self.num(v, ""),
        }
    }

    fn store_at(&mut self, i: usize, a: &Addr, v: Val, fit: bool) {
        let comp = self.g.comp;
        let d = &comp.vars[i];
        if d.alnum {
            let v = match v {
                Val::Str { .. } => v,
                v => {
                    let n = self.num(v, "");
                    self.format(&n, d.int_digits, d.dec_digits, 0)
                }
            };
            self.put_text(v, a.whole(), Some(d.size));
            return;
        }
        let n = self.to_num(v, d.dec_digits);
        let val = to_stored(&n, d, fit || matches!(d.usage, Usage::Display | Usage::Packed));
        let routine = match d.usage {
            Usage::Display => "zoned_put",
            Usage::Packed => "packed_put",
            Usage::BinBig if d.size > 1 => "big_put",
            _ => {
                let b = match d.size {
                    1 => op::I64_STORE8,
                    2 => op::I64_STORE16,
                    4 => op::I64_STORE32,
                    _ => op::I64_STORE,
                };
                if a.code.is_empty() {
                    self.code.add(&a.base()).add(&val).mem(b, a.off);
                } else {
                    // the value first: it is what fails first
                    let t = self.local(Ty::I64);
                    self.code.add(&val).op_u(op::LOCAL_SET, t);
                    self.code.add(&a.base()).op_u(op::LOCAL_GET, t).mem(b, a.off);
                }
                return;
            }
        };
        let size = if d.usage == Usage::Display { stored_digits(d) as usize } else { d.size };
        self.code.add(&val).add(&a.whole()).i32c(size as i64).call(routine);
    }

    /// Copy text to `dst`, cut or padded to `cap` bytes; without a `cap`,
    /// `dst` leaves the length too.
    fn put_text(&mut self, v: Val, dst: Code, cap: Option<usize>) {
        let Val::Str { code, len } = v else { return };
        if len == Some(1) && cap == Some(1) {
            if dst.is_const() {
                self.code.add(&dst).add(&code).mem(op::I32_LOAD8_U, 0).mem(op::I32_STORE8, 0);
            } else {
                let t = self.local(Ty::I32);
                self.code.add(&code).mem(op::I32_LOAD8_U, 0).op_u(op::LOCAL_SET, t);
                self.code.add(&dst).op_u(op::LOCAL_GET, t).mem(op::I32_STORE8, 0);
            }
            return;
        }
        self.code.add(&with_len(&code, len)).add(&with_len(&dst, cap)).call("put");
    }

    /// `n` written out in number buffer `buf`, as a field of `int` digits
    /// and `dec` decimal places shows it.
    fn format(&self, n: &Num, int: i32, dec: i32, buf: usize) -> Val {
        let at = self.g.num_buf(buf) as i64;
        let mut c = Code::new();
        c.i32c(at).add(&n.val()).i32c(int as i64).i32c(dec.max(0) as i64).i32c(0).i32c(at).call("format");
        Val::Str { code: c, len: None }
    }

    /// The text of a STRING, UNSTRING or INSPECT operand (a number's is
    /// written out in number buffer `buf`), leaving address and length.
    fn source(&mut self, s: &StrSrc, buf: usize) -> Code {
        let v = match s {
            StrSrc::Lit(i) => self.str_const(*i),
            StrSrc::Var(i) => match self.load(*i) {
                Val::Num(n) => {
                    let d = &self.g.comp.vars[*i];
                    self.format(&n, d.int_digits, d.dec_digits, buf)
                }
                v => v,
            },
        };
        let Val::Str { code, len } = v else { unreachable!() };
        with_len(&code, len)
    }

    fn str_const(&mut self, i: usize) -> Val {
        let b = self.g.str_bytes(i);
        let mut c = Code::new();
        c.i32c(self.g.literal(&b) as i64);
        Val::Str { code: c, len: Some(b.len()) }
    }

    /// Address and length of a delimiter, or None for SIZE.
    fn delimiter(&mut self, d: &StrDelim) -> Option<Code> {
        let b = match d {
            StrDelim::Size => return None,
            StrDelim::Space => b" ".to_vec(),
            StrDelim::Lit(i) => self.g.str_bytes(*i),
        };
        let mut c = Code::new();
        c.i32c(self.g.literal(&b) as i64).i32c(b.len() as i64);
        Some(c)
    }

    // ---- DISPLAY ----

    fn show_text(&mut self, b: &[u8]) {
        self.text.extend_from_slice(b);
    }

    fn end_text(&mut self) {
        if self.text.is_empty() {
            return;
        }
        let b = std::mem::take(&mut self.text);
        let p = self.g.literal(&b);
        self.code.i32c(p as i64).i32c(b.len() as i64).call("out");
    }

    fn show(&mut self, v: Val, d: Option<usize>) {
        self.end_text();
        match v {
            Val::Str { code, len } => {
                self.code.add(&with_len(&code, len)).call("out");
            }
            v => {
                let n = self.num(v, "");
                let (int, dec, plus) = match d {
                    Some(i) => {
                        let d = &self.g.comp.vars[i];
                        (d.int_digits, d.dec_digits.max(0), d.signed)
                    }
                    None => (0, 0, false),
                };
                self.code.add(&n.val()).i32c(int as i64).i32c(dec as i64).i32c(plus as i64).call("show");
            }
        }
    }

    // ---- instructions ----

    fn ins(&mut self, pc: usize, is_main: bool) -> Res<()> {
        let comp = self.g.comp;
        let ins = &comp.ins[pc];
        self.line = self.g.comp.lines.get(pc).copied().unwrap_or(0);
        if !matches!(ins, Ins::DisplayStr(_) | Ins::DisplayNum(_) | Ins::Newline) && self.stack.is_empty()
            && !matches!(ins, Ins::PushNum(_) | Ins::PushStr(_) | Ins::LoadVar(_) | Ins::LoadVarS(..)) {
            self.end_text();
        }
        match ins {
            Ins::Scale(k) => {
                let n = self.pop_num("type mismatch in arithmetic")?;
                self.stack.push(Val::Num(n.scale(*k)));
            }
            Ins::PushNum(n) => self.stack.push(Val::Num(Num::constant(*n))),
            Ins::PushStr(i) => {
                let v = self.str_const(*i);
                self.stack.push(v);
            }
            Ins::LoadVar(i) => self.stack.push(self.load(*i)),
            Ins::StoreVar(i) => {
                let v = self.pop()?;
                self.end_text();
                self.store(*i, v, true);
            }
            Ins::LoadVarS(b, c, d) => {
                let (slot, a) = self.element(*b, *c, *d)?;
                self.stack.push(self.load_at(slot, &a));
            }
            Ins::StoreVarS(b, c, d) => {
                let (slot, a) = self.element(*b, *c, *d)?;
                let v = self.pop()?;
                self.end_text();
                self.store_at(slot, &a, v, true);
            }
            Ins::Add | Ins::Sub | Ins::Mul | Ins::Div => {
                let b = self.pop_num("type mismatch in arithmetic")?;
                let a = self.pop_num("type mismatch in arithmetic")?;
                let r = match ins {
                    Ins::Add => add_sub(&a, &b, op::I64_ADD),
                    Ins::Sub => add_sub(&a, &b, op::I64_SUB),
                    Ins::Mul => mul(&a, &b),
                    _ => self.div(&a, &b),
                };
                self.stack.push(Val::Num(r));
            }
            Ins::Cmp(o) => {
                let b = self.pop()?;
                let a = self.pop()?;
                let c = self.compare(a, b, *o);
                self.stack.push(Val::Bool(c));
            }
            Ins::LAnd | Ins::LOr => {
                let b = self.pop()?;
                let a = self.pop()?;
                let mut c = self.truth(a);
                c.add(&self.truth(b)).op(if matches!(ins, Ins::LAnd) { op::I32_AND } else { op::I32_OR });
                self.stack.push(Val::Bool(c));
            }
            Ins::FnLen => {
                let v = match self.pop()? {
                    Val::Str { len: Some(n), .. } => Num::constant(n as i64),
                    Val::Str { mut code, len: None } => {
                        let t = self.local(Ty::I32);
                        code.op_u(op::LOCAL_SET, t).op(op::DROP).op_u(op::LOCAL_GET, t).op(op::I64_EXTEND_I32_U);
                        Num::new(code, 1 << 32)
                    }
                    _ => {
                        let mut c = self.raise("LENGTH requires an alphanumeric argument");
                        c.op(op::UNREACHABLE);
                        Num::new(c, MAX)
                    }
                };
                self.stack.push(Val::Num(v));
            }
            Ins::FnTrimLen => {
                let v = match self.pop()? {
                    Val::Str { code, len } => {
                        let mut c = with_len(&code, len);
                        c.call("rtrim").op(op::I64_EXTEND_I32_U);
                        Num::new(c, 1 << 32)
                    }
                    _ => {
                        let mut c = self.raise("LENGTH requires an alphanumeric argument");
                        c.op(op::UNREACHABLE);
                        Num::new(c, MAX)
                    }
                };
                self.stack.push(Val::Num(v));
            }
            Ins::StrFn { v, f } => {
                let p = self.slot_addr(*v).whole();
                self.code.add(&p).i32c(self.g.comp.vars[*v].size as i64);
                match f {
                    0 => self.code.call("ljust"),
                    // the first of the letters to change
                    1 => self.code.i32c(b'a' as i64).call("recase"),
                    _ => self.code.i32c(b'A' as i64).call("recase"),
                };
            }
            Ins::Numval => {
                let v = self.pop()?;
                let n = self.to_num(v, crate::bytecode::NUMVAL_PLACES);
                self.stack.push(Val::Num(n));
            }
            Ins::FnInt => {
                let n = self.pop_num("INTEGER requires a numeric argument")?;
                // (the code generator no longer emits it: Scale)
                self.stack.push(Val::Num(n));
            }
            Ins::FnMax | Ins::FnMin => {
                let b = self.pop_num("type mismatch in function")?;
                let a = self.pop_num("type mismatch in function")?;
                let mut c = a.val();
                c.add(&b.val()).call(if matches!(ins, Ins::FnMax) { "max" } else { "min" });
                self.stack.push(Val::Num(Num::new(c, a.mag.max(b.mag))));
            }
            Ins::Round(m) => {
                let n = self.pop_num("ROUNDED requires a numeric value")?;
                let mut c = n.val();
                c.i64c(*m).call("round");
                let r = Num::new(c, n.mag + *m as i128);
                self.stack.push(Val::Num(r));
            }
            Ins::Call(t) => {
                self.enter();
                self.code.call(&flow::name(*t));
                self.leave();
            }
            Ins::CallUnit { target, binds } => {
                self.enter();
                for b in binds {
                    self.bind(b.src, b.dst);
                }
                self.code.call(&flow::name(*target));
                for b in binds.iter().filter(|b| b.writeback) {
                    self.bind(b.dst, b.src);
                }
                self.leave();
            }
            Ins::DisplayVar(i) => {
                let v = self.load(*i);
                self.show(v, Some(*i));
            }
            Ins::DisplayTrim(i) => {
                let c = self.source(&StrSrc::Var(*i), 0);
                let c = self.trimmed(c);
                self.end_text();
                self.code.add(&c).call("out");
            }
            Ins::DisplayVarS(b, c, d) => {
                let (slot, a) = self.element(*b, *c, *d)?;
                let v = self.load_at(slot, &a);
                self.show(v, Some(slot));
            }
            Ins::DisplayStr(i) => {
                let b = self.g.str_bytes(*i);
                self.show_text(&b);
            }
            Ins::DisplayNum(n) => {
                let t = n.to_string();
                self.show_text(t.as_bytes());
            }
            Ins::Newline => self.show_text(b"\n"),
            Ins::DisplayPop => {
                let v = self.pop()?;
                self.show(v, None);
            }
            Ins::Halt => {
                // in main the end of the block leaves the function
                if !is_main {
                    match self.return_code() {
                        Some(c) => self.code.add(&c),
                        None => self.code.i32c(0),
                    };
                    self.code.call("exit").op(op::UNREACHABLE);
                }
            }
            Ins::Raise(i) => {
                let m = self.g.comp.strs[*i].clone();
                self.stack.clear();
                let c = self.raise(&m);
                self.code.add(&c).op(op::UNREACHABLE);
            }
            Ins::Cond88(i) => {
                let c = self.cond88(*i);
                self.stack.push(Val::Bool(c));
            }
            Ins::StrCat { parts, dst } => self.string(parts, *dst),
            Ins::StrSplit { src, default_delim, dests, tally, all } => {
                self.unstring(src, default_delim, dests, *tally, *all)
            }
            Ins::InspectCount { v, tally, mode, target } => {
                let mut c = self.source(&StrSrc::Var(*v), 0);
                c.add(&self.source(target, 1)).i32c(*mode as i64).call("tally").op(op::I64_EXTEND_I32_U);
                let td = self.g.comp.vars[*tally].dec_digits.max(0);
                self.store(*tally, Val::Num(Num::new(c, 1 << 32).scale(td)), false);
            }
            Ins::InspectReplace { v, mode, from, to } => {
                if let StrSrc::Lit(i) = from
                    && self.g.str_bytes(*i).is_empty() {
                    return Ok(());
                }
                let at = self.g.scratch as i64;
                let mut c = Code::new();
                c.i32c(at).add(&self.source(&StrSrc::Var(*v), 0)).add(&self.source(from, 1))
                    .add(&self.source(to, 2)).i32c(*mode as i64).i32c(at)
                    .i32c(self.g.scratch_size as i64).call("replace");
                self.store(*v, Val::Str { code: c, len: None }, false);
            }
            Ins::OpenFile { name, fidx, mode, st } => {
                let b = self.g.str_bytes(*name);
                let mut c = Code::new();
                c.i32c(self.g.literal(&b) as i64).i32c(b.len() as i64).i32c(*mode as i64)
                    .i32c(self.file(*fidx)).call("open");
                if *st != NO_STATUS {
                    // 0 (failed) is status 35, 1 is 00
                    c.op(op::I32_EQZ).i32c(1).op(op::I32_SHL);
                    self.status(*st, c);
                } else {
                    let msg = format!("{}: cannot open the file\n", self.g.comp.strs[*name]);
                    self.warn_if(c.op(op::I32_EQZ), &msg);
                }
            }
            Ins::WriteRec { fidx, rec, len, st } => {
                let size = self.g.comp.vars[*rec].size;
                let mut p = self.slot_addr(*rec).whole();
                if size < *len {
                    let v = Val::Str { code: p, len: Some(size) };
                    p = Code::new();
                    p.i32c(self.g.scratch as i64);
                    self.put_text(v, p.clone(), Some(*len));
                }
                let mut c = Code::new();
                let line = self.g.comp.line_files.get(*fidx).copied().unwrap_or(false);
                c.i32c(self.file(*fidx)).add(&p).i32c(*len as i64);
                if let Some(dep) = self.g.comp.var_files.get(*fidx).copied().flatten() {
                    let dd = self.g.comp.vars[dep].dec_digits.max(0);
                    c.add(&self.load_num(dep).scale(-dd).code).call("write_var");
                } else {
                    c.call(if line { "write_line" } else { "write" });
                }
                if *st != NO_STATUS {
                    self.status(*st, c);
                } else {
                    self.warn_if(&c, &format!("cannot write to file slot {}\n", fidx));
                }
            }
            Ins::ReadRec { fidx, rec, len, st } => {
                let at = self.g.scratch as i64;
                let t = self.local(Ty::I32);
                let mut c = Code::new();
                let line = self.g.comp.line_files.get(*fidx).copied().unwrap_or(false);
                let var = self.g.comp.var_files.get(*fidx).copied().flatten();
                c.i32c(self.file(*fidx)).i32c(at).i32c(*len as i64)
                    .call(if var.is_some() { "read_var" } else if line { "read_line" } else { "read" })
                    .op_u(op::LOCAL_SET, t);
                self.code.add(&c);
                if *st != NO_STATUS {
                    let mut c = Code::new();
                    c.op_u(op::LOCAL_GET, t);
                    self.status(*st, c);
                }
                self.code.op_u(op::LOCAL_GET, t).op(op::I32_EQZ).open(op::IF);
                let mut p = Code::new();
                p.i32c(at);
                self.store(*rec, Val::Str { code: p, len: Some(*len) }, false);
                if let Some(dep) = var {
                    // the DEPENDING ON item gets the record's length
                    let dd = self.g.comp.vars[dep].dec_digits.max(0);
                    let mut n = Code::new();
                    n.i32c(IOV as i64).mem(op::I32_LOAD, 16).op(op::I64_EXTEND_I32_U);
                    self.store(dep, Val::Num(Num::new(n, 65535).scale(dd)), true);
                }
                self.code.op(op::END);
                let mut ok = Code::new();
                ok.op_u(op::LOCAL_GET, t).op(op::I32_EQZ);
                self.stack.push(Val::Bool(ok));
            }
            Ins::CloseFile { fidx } => {
                let f = self.file(*fidx);
                self.code.i32c(f).call("close");
            }
            // REDEFINES partners share their bytes
            Ins::AliasCopy { .. } | Ins::ByteSync { .. } => {}
            Ins::LoadRef { base, count, dep, sub, len } => {
                let (code, len) = self.slice(*base, *count, *dep, *sub, *len)?;
                self.stack.push(Val::Str { code, len });
            }
            Ins::StoreRef { base, count, dep, sub, len } => {
                let (dst, cap) = self.slice(*base, *count, *dep, *sub, *len)?;
                let v = match self.pop()? {
                    v @ Val::Str { .. } => v,
                    v => {
                        let n = self.num(v, "");
                        self.format(&n, 0, 0, 0)
                    }
                };
                self.end_text();
                self.put_text(v, dst, cap);
            }
            Ins::PushAddr { base, count, dep, sub, refmod, len } => {
                let c = if *refmod {
                    let (mut code, len) = self.slice(*base, *count, *dep, *sub, *len)?;
                    if len.is_none() {
                        code.op(op::DROP);
                    }
                    code
                } else {
                    self.element_or_slot(*base, *count, *dep, *sub)?.1.whole()
                };
                self.stack.push(Val::Addr(c));
            }
            Ins::CCall { name, nargs, wide, .. } => self.c_call(*name, *nargs, *wide)?,
            Ins::Jmp(_) | Ins::JmpT(_) | Ins::JmpF(_) | Ins::Ret => {
                return Err("internal: a jump inside a block".into());
            }
        }
        if self.stack.is_empty() {
            let taken = std::mem::take(&mut self.taken);
            self.free.extend(taken);
        }
        Ok(())
    }

    /// Count a PERFORM or CALL in a program that recurses.
    fn enter(&mut self) {
        if self.g.recursive {
            self.code.i32c(self.line as i64).call("enter");
        }
    }

    fn leave(&mut self) {
        use asm::Env;
        if self.g.recursive {
            let d = self.g.global("depth");
            self.code.op_u(op::GLOBAL_GET, d).i32c(1).op(op::I32_SUB).op_u(op::GLOBAL_SET, d);
        }
    }

    fn div(&mut self, a: &Num, b: &Num) -> Num {
        // the code generator has scaled the dividend
        let mut q = a.val();
        q.add(&b.val());
        let mut check = Code::new();
        if b.known.is_none_or(|k| k == 0) {
            let t = self.local(Ty::I64);
            check.op_u(op::LOCAL_TEE, t).op(op::I64_EQZ).open(op::IF);
            check.add(&self.raise("division by zero")).op(op::END).op_u(op::LOCAL_GET, t);
        }
        q.add(&check).op(op::I64_DIV_S);
        Num::new(q, a.mag)
    }

    fn compare(&mut self, a: Val, b: Val, o: CmpOp) -> Code {
        let zero = |v: &Val| matches!(v, Val::Num(n) if n.known == Some(0));
        match (a, b) {
            (Val::Str { code: x, len: m }, Val::Str { code: y, len: n }) => {
                let mut c = Code::new();
                // with a collating sequence, bytes compare by their weights
                let coll = self.g.comp.collate.clone().map(|w| self.g.literal(&w));
                if m == Some(1) && n == Some(1) {
                    c.add(&x).mem(op::I32_LOAD8_U, 0);
                    if let Some(t) = coll { c.mem(op::I32_LOAD8_U, t); }
                    c.add(&y).mem(op::I32_LOAD8_U, 0);
                    if let Some(t) = coll { c.mem(op::I32_LOAD8_U, t); }
                } else {
                    c.add(&with_len(&x, m)).add(&with_len(&y, n))
                        .call(if coll.is_some() { "compare_w" } else { "compare" });
                    if o == CmpOp::Eq {
                        c.op(op::I32_EQZ);
                        return c;
                    }
                    c.i32c(0);
                }
                c.op(match o {
                    CmpOp::Eq => op::I32_EQ,
                    CmpOp::Ne => op::I32_NE,
                    CmpOp::Lt => op::I32_LT_S,
                    CmpOp::Le => op::I32_LE_S,
                    CmpOp::Gt => op::I32_GT_S,
                    CmpOp::Ge => op::I32_GE_S,
                });
                c
            }
            (a @ Val::Str { .. }, _) | (a, Val::Str { .. }) => {
                let _ = a;
                let mut c = self.raise("type mismatch in comparison");
                c.op(op::UNREACHABLE);
                c
            }
            // NOT of a truth value
            (Val::Bool(mut c), b) if o == CmpOp::Eq && zero(&b) => {
                c.op(op::I32_EQZ);
                c
            }
            (a, b) => {
                let (a, b) = (self.num(a, ""), self.num(b, ""));
                if b.known == Some(0) && o == CmpOp::Eq {
                    let mut c = a.code;
                    c.op(op::I64_EQZ);
                    return c;
                }
                let mut c = a.val();
                c.add(&b.val()).op(match o {
                    CmpOp::Eq => op::I64_EQ,
                    CmpOp::Ne => op::I64_NE,
                    CmpOp::Lt => op::I64_LT_S,
                    CmpOp::Le => op::I64_LE_S,
                    CmpOp::Gt => op::I64_GT_S,
                    CmpOp::Ge => op::I64_GE_S,
                });
                c
            }
        }
    }

    fn cond88(&mut self, i: usize) -> Code {
        let comp = self.g.comp;
        let d = &comp.cond88[i];
        let mut c = Code::new();
        if d.any {
            c.i32c(1);
            return c;
        }
        if let Some(s) = d.sval {
            let a = self.source(&StrSrc::Var(d.parent), 0);
            let b = self.source(&StrSrc::Lit(s), 1);
            c.add(&a).add(&b).call("compare").op(op::I32_EQZ);
            return c;
        }
        if self.g.comp.vars[d.parent].alnum {
            let mut c = self.raise("condition name applied to non-numeric field");
            c.op(op::UNREACHABLE);
            return c;
        }
        let v = Val::Num(self.load_num(d.parent));
        let (lo, hi) = (Val::Num(Num::constant(d.lo)), Val::Num(Num::constant(d.hi)));
        if d.lo == d.hi {
            return self.compare(v, lo, CmpOp::Eq);
        }
        let mut c = self.compare(v.clone(), lo, CmpOp::Ge);
        c.add(&self.compare(v, hi, CmpOp::Le)).op(op::I32_AND);
        c
    }

    /// STRING: build the result in the scratch buffer (a source may be the
    /// receiving item), then store it.
    /// A text's address and length, its trailing spaces left out.
    fn trimmed(&mut self, mut c: Code) -> Code {
        let (a, l) = (self.local(Ty::I32), self.local(Ty::I32));
        c.op_u(op::LOCAL_SET, l).op_u(op::LOCAL_TEE, a);
        c.op_u(op::LOCAL_GET, a).op_u(op::LOCAL_GET, l).call("rtrim");
        c
    }

    fn string(&mut self, parts: &[crate::bytecode::StrPartDesc], dst: usize) {
        let (at, cap) = (self.g.scratch as i64, self.g.comp.vars[dst].size as i64);
        // offset so far, on the WebAssembly stack
        let mut c = Code::new();
        c.i32c(at).i32c(0);
        for p in parts {
            let mut src = self.source(&p.src, 0);
            if p.trim {
                src = self.trimmed(src);
            }
            c.add(&src);
            if let Some(d) = p.delim.as_ref().and_then(|d| self.delimiter(d)) {
                let (a, l) = (self.local(Ty::I32), self.local(Ty::I32));
                c.op_u(op::LOCAL_SET, l).op_u(op::LOCAL_TEE, a);
                c.op_u(op::LOCAL_GET, a).op_u(op::LOCAL_GET, l).add(&d).call("upto");
            }
            c.i32c(at).i32c(cap).call("append");
        }
        // only the characters STRING wrote change: the rest of the item
        // keeps what it held
        let (a, l) = (self.local(Ty::I32), self.local(Ty::I32));
        c.op_u(op::LOCAL_SET, l).op_u(op::LOCAL_SET, a);
        let d = self.slot_addr(dst).whole();
        c.add(&d).op_u(op::LOCAL_GET, a).op_u(op::LOCAL_GET, l);
        c.bytes.extend_from_slice(&[0xFC, 10, 0, 0]); // memory.copy
        self.code.add(&c);
    }

    fn unstring(&mut self, src: &StrSrc, default: &StrDelim, dests: &[(usize, Option<StrDelim>)],
                tally: Option<usize>, all: bool) {
        let (p, rest) = (self.local(Ty::I32), self.local(Ty::I32));
        let mut s = self.source(src, 0);
        s.op_u(op::LOCAL_SET, rest).op_u(op::LOCAL_SET, p);
        self.code.add(&s);
        if let StrSrc::Var(v) = src {
            // a receiving item over the source would change it as we go
            let d = &self.g.comp.vars[*v];
            let over = |o: usize| {
                let o = &self.g.comp.vars[o];
                o.off < d.off + d.size && d.off < o.off + o.size
            };
            if d.alnum && dests.iter().any(|(i, _)| over(*i)) {
                let (at, size) = (self.g.scratch as i64, d.size as i64);
                self.code.i32c(at).i32c(self.g.store as i64 + d.off as i64).i32c(size);
                self.code.bytes.extend_from_slice(&[0xFC, 10, 0, 0]);
                self.code.i32c(at).op_u(op::LOCAL_SET, p);
            }
        }
        let count = tally.map(|_| self.local(Ty::I32));
        if let Some(n) = count {
            self.code.i32c(0).op_u(op::LOCAL_SET, n);
        }
        for (dst, delim) in dests {
            let n = self.local(Ty::I32);
            let d = self.delimiter(delim.as_ref().unwrap_or(default));
            let mut here = Code::new();
            here.op_u(op::LOCAL_GET, p).op_u(op::LOCAL_GET, n);
            self.code.op_u(op::LOCAL_GET, rest).open(op::IF);
            self.code.op_u(op::LOCAL_GET, p).op_u(op::LOCAL_GET, rest);
            match &d {
                Some(d) => self.code.add(d).call("upto").op_u(op::LOCAL_SET, n),
                None => self.code.op_u(op::LOCAL_SET, n).op(op::DROP),
            };
            self.store(*dst, Val::Str { code: here, len: None }, false);
            // step over the piece and its delimiter
            let skip = match delim.as_ref().unwrap_or(default) {
                StrDelim::Size => 0,
                StrDelim::Space => 1,
                StrDelim::Lit(i) => self.g.str_bytes(*i).len(),
            };
            self.code.op_u(op::LOCAL_GET, n).i32c(skip as i64).op(op::I32_ADD).op_u(op::LOCAL_SET, n);
            self.code.op_u(op::LOCAL_GET, p).op_u(op::LOCAL_GET, n).op(op::I32_ADD).op_u(op::LOCAL_SET, p);
            self.code.op_u(op::LOCAL_GET, rest).op_u(op::LOCAL_GET, n).call("less").op_u(op::LOCAL_SET, rest);
            if all && delim.is_none() && skip > 0 {
                // ALL: step over the delimiter's repeats
                let dc = self.delimiter(default).unwrap_or_default();
                let k = self.local(Ty::I32);
                self.code.op_u(op::LOCAL_GET, p).op_u(op::LOCAL_GET, rest).add(&dc)
                    .call("skip_all").op_u(op::LOCAL_SET, k);
                self.code.op_u(op::LOCAL_GET, p).op_u(op::LOCAL_GET, k).op(op::I32_ADD).op_u(op::LOCAL_SET, p);
                self.code.op_u(op::LOCAL_GET, rest).op_u(op::LOCAL_GET, k).op(op::I32_SUB).op_u(op::LOCAL_SET, rest);
            }
            if let Some(n) = count {
                self.code.op_u(op::LOCAL_GET, n).i32c(1).op(op::I32_ADD).op_u(op::LOCAL_SET, n);
            }
            self.code.op(op::ELSE);
            let mut empty = Code::new();
            empty.i32c(0);
            self.store(*dst, Val::Str { code: empty, len: Some(0) }, false);
            self.code.op(op::END);
        }
        if let (Some(t), Some(n)) = (tally, count) {
            let mut c = Code::new();
            c.op_u(op::LOCAL_GET, n).op(op::I64_EXTEND_I32_U);
            let td = self.g.comp.vars[t].dec_digits.max(0);
            self.store(t, Val::Num(Num::new(c, 1 << 32).scale(td)), false);
        }
    }

    /// Reference modification: pops the length (when `has_len`), the start
    /// and the subscript; the code leaves the slice's address, and its
    /// length unless that is returned.
    fn slice(&mut self, base: usize, count: usize, dep: usize, sub: bool, has_len: bool)
        -> Res<(Code, Option<usize>)> {
        let what = "reference modification must be numeric";
        let len = if has_len { Some(self.pop_num(what)?) } else { None };
        let start = self.pop_num(what)?;
        let (slot, a) = self.element_or_slot(base, count, dep, sub)?;
        let d = &self.g.comp.vars[slot];
        let (size, name) = (d.size as i64, d.name.clone());
        let known = |n: &Num| n.known;
        let s0 = known(&start);
        let l0 = match &len {
            Some(l) => known(l),
            None => s0.map(|s| size - s + 1),
        };
        if let (Some(s), Some(l)) = (s0, l0)
            && s >= 1 && l >= 1 && s + l - 1 <= size {
            let a = Addr { code: a.code, off: a.off + s as usize - 1 };
            return Ok((a.whole(), Some(l as usize)));
        }
        let mut c = a.whole();
        c.add(&start.code);
        let n = self.local(Ty::I64);
        let mut fixed = None;
        match (&len, l0) {
            (Some(_), Some(l)) => {
                c.i64c(l);
                fixed = usize::try_from(l).ok();
            }
            (Some(l), None) => {
                c.add(&l.code).op_u(op::LOCAL_TEE, n);
            }
            (None, _) => {
                let t = self.local(Ty::I64);
                c.op_u(op::LOCAL_TEE, t);
                c.i64c(size + 1).op_u(op::LOCAL_GET, t).op(op::I64_SUB).op_u(op::LOCAL_TEE, n);
            }
        }
        let p = self.g.literal(name.as_bytes());
        c.i32c(size).i32c(p as i64).i32c(name.len() as i64).i32c(self.line as i64).call("ref");
        if fixed.is_none() {
            if l0.is_some() {
                c.i32c(0); // never reached: $ref refused the length
            } else {
                c.op_u(op::LOCAL_GET, n).op(op::I32_WRAP_I64);
            }
        }
        Ok((c, fixed))
    }

    /// CALL of a function the host supplies: every argument is an i32, and
    /// so is the result unless an 8-byte item receives it.
    fn c_call(&mut self, name: usize, nargs: usize, wide: bool) -> Res<()> {
        let name = self.g.comp.strs[name].clone();
        let mut args = Vec::new();
        for k in (0..nargs).rev() {
            args.push(match self.pop()? {
                Val::Addr(c) => c,
                v => {
                    let what = format!("CALL '{}': argument {} must be numeric", name, k + 1);
                    let mut c = self.num(v, &what).code;
                    c.op(op::I32_WRAP_I64);
                    c
                }
            });
        }
        let ty = if wide { Ty::I64 } else { Ty::I32 };
        let sig = Sig { params: vec![Ty::I32; nargs], results: vec![ty] };
        match self.g.c_calls.iter().find(|(n, _)| n[4..] == *name) {
            None => self.g.c_calls.push((format!("env.{}", name), sig)),
            Some((_, s)) if *s == sig => {}
            Some(_) => return Err(format!(
                "CALL '{}': a WebAssembly import has one form, but the calls differ in their arguments or in RETURNING an 8-byte item", name)),
        }
        // the host's output may interleave with ours
        self.end_text();
        if self.g.shows {
            self.code.i32c(1).call("flush");
        }
        for a in args.iter().rev() {
            self.code.add(a);
        }
        self.code.call(&format!("env.{}", name));
        if !wide {
            self.code.op(op::I64_EXTEND_I32_S);
        }
        let t = self.local(Ty::I64);
        self.code.op_u(op::LOCAL_SET, t);
        let mut c = Code::new();
        c.op_u(op::LOCAL_GET, t);
        self.stack.push(Val::Num(Num::new(c, if wide { MAX } else { 1 << 32 })));
        Ok(())
    }

    // ---- files ----

    fn file(&self, fidx: usize) -> i64 {
        (self.g.files + 4 * fidx) as i64
    }

    /// Store FILE STATUS number `n` (an i32: 00, 10, 35 or 30) in slot `st`.
    fn status(&mut self, st: usize, n: Code) {
        let t = self.g.literal(b"00103530");
        let mut c = n;
        c.i32c(1).op(op::I32_SHL).i32c(t as i64).op(op::I32_ADD);
        self.store(st, Val::Str { code: c, len: Some(2) }, false);
    }

    fn warn_if(&mut self, cond: &Code, msg: &str) {
        let p = self.g.literal(msg.as_bytes());
        self.code.add(cond).open(op::IF).i32c(p as i64).i32c(msg.len() as i64).call("warn").op(op::END);
    }
}

// ============================== arithmetic ==============================

fn with_len(code: &Code, len: Option<usize>) -> Code {
    let mut c = code.clone();
    if let Some(n) = len {
        c.i32c(n as i64);
    }
    c
}

fn add_sub(a: &Num, b: &Num, o: u8) -> Num {
    let mut c = a.val();
    c.add(&b.val()).op(o);
    Num::new(c, a.mag.saturating_add(b.mag))
}

fn mul(a: &Num, b: &Num) -> Num {
    let mut c = a.val();
    c.add(&b.val()).op(op::I64_MUL);
    Num::new(c, a.mag.saturating_mul(b.mag))
}

/// The integer a field stores (code `c`, at most `max`), as a number: it
/// is the number, at the field's own decimal places.
fn from_stored(c: Code, _d: &VarDecl, max: i128) -> Num {
    Num::new(c, max)
}

/// The integer field `d` stores for number `n` (already at its decimal
/// places): with `fit`, the high digits its PICTURE lacks are cut, as
/// vm::fit_num cuts them.
fn to_stored(n: &Num, d: &VarDecl, fit: bool) -> Code {
    let mut c = n.val();
    let digits = d.int_digits + d.dec_digits.max(0);
    if fit && (0..=18).contains(&digits) && n.mag >= pow10(digits) {
        c.i64c(pow10(digits) as i64).op(op::I64_REM_S);
    }
    c
}
