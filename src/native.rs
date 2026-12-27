// native.rs — Cranelift native code backend for ferrobol.
//
// Lowers the stack bytecode to x86-64 machine code via Cranelift, emits a
// COFF object, links with rust-lld (GNU flavor) against the self-contained
// kernel32 import library -> standalone .exe, no deps beyond kernel32.dll.
// On Linux it emits an ELF object instead and links it with cc against the
// C library; the kernel32 calls become local shims (emit_linux_shims).
//
// All program state lives in static data objects (__vars, __strs, an output
// buffer, a shadow call stack), so the machine stack sees only tiny frames.

use cranelift_codegen::ir::{self, condcodes::IntCC, types::{self}, InstBuilder,
                          AbiParam, Function, Signature, UserFuncName};
use cranelift_codegen::ir::immediates::Offset32;
use cranelift_codegen::{isa, settings, Context};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Switch, Variable};
use cranelift_module::{default_libcall_names, DataDescription, DataId, FuncId, Linkage, Module};
use cranelift_object::{ObjectBuilder, ObjectModule};
use crate::ast::CmpOp;
use crate::bytecode::*;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use target_lexicon::Triple;

type Res<T> = Result<T, String>;

const I64: ir::Type = types::I64;
const I32: ir::Type = types::I32;
const I8: ir::Type = types::I8;

fn merr<E: std::fmt::Display>(e: E) -> String { e.to_string() }

/// Layout of one data variable inside __vars: the VM's byte layout
/// (VarDecl::off/size), so group items, tables of records and REDEFINES
/// share bytes on both backends.
#[derive(Clone)]
struct VarSlot {
    /// byte offset in __vars; `len` is the item's size in bytes
    off: u32, len: usize, alnum: bool, dec: i32, int: i32,
    /// PIC carried a leading S: DISPLAY shows `+` for values >= 0
    signed: bool,
    /// a machine word narrower than 8 bytes holds a signed number
    sext: bool,
    /// VarDecl::kept
    kept: bool,
    /// how a numeric item's value is held in its bytes
    usage: crate::ast::Usage,
}

impl VarSlot {
    fn ndigits(&self) -> i32 { self.int + self.dec }
}

/// Runtime helpers: (name, params, ret).
const HELPERS: &[(&str, &[ir::Type], Option<ir::Type>)] = &[
    ("rt_putc",         &[I64], None),
    ("rt_flush",        &[], None),
    ("rt_print_bytes",  &[I64, I64], None),
    ("rt_print_trim",   &[I64, I64], None),
    ("rt_print_int",    &[I64], None),
    ("rt_print_scaled", &[I64], None),
    ("rt_format_num",   &[I64, I64, I64, I64, I64], Some(I64)),
    ("rt_parse_num",    &[I64, I64, I64], Some(I64)),
    ("rt_pack",         &[I64, I64, I64, I64, I64, I64], None),
    ("rt_unpack",       &[I64, I64, I64, I64], Some(I64)),
    ("rt_str_cmp",      &[I64, I64, I64, I64], Some(I64)),
    ("rt_copy",         &[I64, I64, I64], None),
    ("rt_pad",          &[I64, I64], None),
    ("rt_find",         &[I64, I64, I64, I64, I64], Some(I64)),
    ("rt_trim_len",     &[I64, I64], Some(I64)),
    ("rt_cat_part",     &[I64, I64, I64, I64, I64, I64, I64, I64], Some(I64)),
    ("rt_err",          &[I64, I64, I64], None),
    ("rt_bind_copy",    &[I64, I64], None),
    ("rt_strfn",        &[I64, I64, I64], None),
    ("rt_write_line",   &[I64, I64, I64], Some(I64)),
    ("rt_read_line",    &[I64, I64, I64], Some(I64)),
    ("rt_write_var",    &[I64, I64, I64, I64], Some(I64)),
    ("rt_read_var",     &[I64, I64, I64], Some(I64)),
];

struct Nat {
    module: ObjectModule,
    ptrty: ir::Type,
    vars: Vec<VarSlot>,
    strs: Vec<(u32, usize)>,
    d: HashMap<&'static str, DataId>,
    fids: HashMap<String, FuncId>,
    f_writefile: FuncId,
    f_createfile: FuncId,
    f_readfile: FuncId,
    f_closehandle: FuncId,
    f_getsh: FuncId,
    f_exit: FuncId,
    /// Linux: the C library functions the Windows-shaped shims call.
    libc: Option<Libc>,
    /// C functions the program CALLs, by name (sorted, for a stable order)
    cfuns: std::collections::BTreeMap<String, FuncId>,
    sites: Vec<(usize, FuncId)>,
    /// PROGRAM COLLATING SEQUENCE weights, when the program has one
    /// (the "collate" table holds them; else it is the identity).
    collate: bool,
}

/// The C library functions a Linux build imports. The generated code calls
/// the same six "kernel32" entry points on every target; on Linux those are
/// local shims (GetStdHandle, WriteFile, ...) over these.
#[derive(Clone, Copy)]
struct Libc {
    write: FuncId,
    read: FuncId,
    open: FuncId,
    creat: FuncId,
    close: FuncId,
    exit: FuncId,
}

/// True when the native backend targets Linux (ELF, the C library) rather
/// than Windows (COFF, kernel32): it follows the host ferrobol runs on.
pub const LINUX: bool = cfg!(target_os = "linux");

/// Stack type tag for lowering the value stack.
#[derive(Clone, Copy)]
enum StTy {
    /// a number, at the decimal places the code generator knows it has
    Num,
    /// a number known to stay within a bound (`Whole`): what a binary item
    /// with no decimal places and a literal load as, so whole-number
    /// arithmetic can keep the bound.
    Int(Whole),
    /// text at an address, `n` bytes long
    Str(usize),
    /// text whose length is only known at run time (reference
    /// modification): the length is in this variable
    Dyn(Variable),
}

/// What is known of a whole number on the value stack.
#[derive(Clone, Copy)]
struct Whole {
    /// it is never further from zero than this
    max: i64,
    /// it depends on an item that `keep` made an integer. Such an item
    /// must work as its digits did, scaled arithmetic's overflow
    /// included, so it stays unscaled only where nothing can overflow.
    kept: bool,
}

impl Whole {
    /// The whole number `a op b`, or None when it has to be computed
    /// scaled.
    fn combine(a: Whole, b: Whole, op: &Ins) -> Option<Whole> {
        let (x, y) = (a.max as i128, b.max as i128);
        let max = match op {
            Ins::Mul => x * y,
            _ => x + y,
        };
        let kept = a.kept || b.kept;
        if kept && max > i64::MAX as i128 {
            return None;
        }
        Some(Whole { max: max.min(i64::MAX as i128) as i64, kept })
    }
}

/// Per-destination block set for a StrSplit site.
#[derive(Clone, Copy)]
struct SBlocks {
    jtop: ir::Block, jseg: ir::Block, jdisp: ir::Block, jsize: ir::Block,
    jsp: ir::Block, jsp_f: ir::Block, jlit: ir::Block, jlit_f: ir::Block,
    jlit2: ir::Block, jcopy: ir::Block, jpad: ir::Block, jnext: ir::Block,
}

/// Fit a value, already at the field's decimal places, to a numeric
/// field's PICTURE on store, matching `vm::fit_num`: drop high-order
/// integer digits past the PIC.
fn fit_num(cx: &Cx, v: ir::Value, int: i32, dec: i32) -> ir::Value {
    let nd = int + dec.max(0);
    if (0..=18).contains(&nd) {
        cx.srem(v, cx.c(10i64.pow(nd as u32)))
    } else {
        v
    }
}


/// The integer type of a binary item `n` bytes wide.
fn bin_ty(n: usize) -> ir::Type {
    match n { 1 => I8, 2 => types::I16, 4 => I32, _ => I64 }
}

/// Load the numeric item `sl` at `a` as the value the value stack
/// carries (an integer at the item's own decimal places), the way vm::decode_num reads its bytes.
fn ld_num(cx: &Cx, sl: &VarSlot, a: ir::Value) -> ir::Value {
    use crate::ast::Usage;
    match sl.usage {
        Usage::Display | Usage::Packed => cx.call("rt_unpack",
            &[a, cx.c(sl.ndigits() as i64), cx.c(sl.dec as i64),
              cx.c((sl.usage == Usage::Packed) as i64)]).unwrap(),
        Usage::BinNative | Usage::BinBig => {
            let ty = bin_ty(sl.len);
            let mut v = cx.ldt(ty, a);
            if sl.usage == Usage::BinBig && ty != I8 {
                v = cx.bswap(v);
            }
            if ty != I64 {
                v = if sl.sext { cx.sext(v) } else { cx.uext(v) };
            }
            v
        }
    }
}

/// Store the value `v` (at the item's decimal places, already fitted to the PICTURE) into the
/// numeric item `sl` at `a`, the way vm::encode_num writes its bytes.
fn st_num(cx: &Cx, sl: &VarSlot, a: ir::Value, v: ir::Value) {
    use crate::ast::Usage;
    match sl.usage {
        Usage::Display | Usage::Packed => {
            // a negative value keeps its sign even in an unsigned field,
            // as on the VM
            let neg = cx.uext(cx.icmp(IntCC::SignedLessThan, v, cx.c(0)));
            let signed = cx.bor(cx.c(sl.signed as i64), neg);
            cx.call("rt_pack", &[a, v, cx.c(sl.ndigits() as i64), cx.c(sl.dec as i64),
                                 signed, cx.c((sl.usage == Usage::Packed) as i64)]);
        }
        Usage::BinNative | Usage::BinBig => {
            let mut x = v;
            let ty = bin_ty(sl.len);
            if ty != I64 {
                x = cx.ireduce(ty, x);
            }
            if sl.usage == Usage::BinBig && ty != I8 {
                x = cx.bswap(x);
            }
            cx.stt(x, a);
        }
    }
}

/// The value of numeric slot `v` (unsubscripted).
fn ld_var(cx: &Cx, vars: &[VarSlot], v: usize) -> ir::Value {
    let sl = &vars[v];
    ld_num(cx, sl, cx.iadd(cx.sym("vars"), cx.c(sl.off as i64)))
}

/// The integer part of numeric item `v` (a DEPENDING ON count, RETURN-CODE).
fn whole_of(cx: &Cx, vars: &[VarSlot], v: usize) -> ir::Value {
    let x = ld_var(cx, vars, v);
    match vars[v].dec {
        d if d > 0 => cx.sdiv(x, cx.c(crate::ast::pow10(d.min(18)))),
        _ => x,
    }
}

/// Store the value `x` (already fitted) into numeric slot `v`.
fn st_var(cx: &Cx, vars: &[VarSlot], v: usize, x: ir::Value) {
    let sl = &vars[v];
    st_num(cx, sl, cx.iadd(cx.sym("vars"), cx.c(sl.off as i64)), x)
}


/// Bytes from one element of the table at slot `base` to the next (a
/// table of records repeats the whole record).
fn elem_stride(vars: &[VarSlot], base: usize, count: usize) -> i64 {
    if count > 1 { vars[base + 1].off as i64 - vars[base].off as i64 } else { 0 }
}

/// Store the popped value `val` (of stack type `sty`) into item `sl` at
/// `dst`: text is copied and space-padded or cut; a number is formatted
/// into an alphanumeric item, or fitted to the PICTURE and encoded in the
/// numeric item's USAGE; text into a numeric item is a numeric conversion.
fn store_item(cx: &Cx, sl: &VarSlot, dst: ir::Value, val: ir::Value, sty: StTy) {
    let (val, sty) = match sty {
        StTy::Int(_) if is_int_slot(sl) => {
            st_word(cx, sl, dst, val);
            return;
        }
        StTy::Int(_) => (val, StTy::Num),
        other => (val, other),
    };
    if sl.alnum {
        match sty {
            StTy::Num | StTy::Int(_) => {
                cx.call("rt_format_num",
                    &[dst, val, cx.c(sl.dec as i64), cx.c(sl.int as i64), cx.c(sl.len as i64)]);
            }
            StTy::Str(slen) => {
                let m = sl.len.min(slen);
                if m > 0 {
                    cx.call("rt_copy", &[dst, val, cx.c(m as i64)]);
                }
                if sl.len > m {
                    cx.call("rt_pad", &[cx.iadd(dst, cx.c(m as i64)), cx.c((sl.len - m) as i64)]);
                }
            }
            StTy::Dyn(lv) => {
                let n = cx.uvar(lv);
                let room = cx.c(sl.len as i64);
                let m = cx.sel(cx.icmp(IntCC::SignedLessThan, n, room), n, room);
                cx.call("rt_copy", &[dst, val, m]);
                cx.call("rt_pad", &[cx.iadd(dst, m), cx.isub(room, m)]);
            }
        }
    } else {
        let x = match sty {
            StTy::Num | StTy::Int(_) => val,
            StTy::Str(_) | StTy::Dyn(_) => cx.call("rt_parse_num",
                &[val, cx.str_len(sty), cx.c(sl.dec.max(0) as i64)]).unwrap(),
        };
        let x = fit_num(cx, x, sl.int, sl.dec);
        st_num(cx, sl, dst, x);
    }
}


/// The address of item `base`, subscripted when `sub` (the subscript is
/// popped and bounds-checked against `count`, or the DEPENDING ON item).
#[allow(clippy::too_many_arguments)]
fn elem_at(cx: &mut Cx, vars: &[VarSlot], strs: &[(u32, usize)], base: usize, count: usize,
           dep: usize, sub: bool, line: i64) -> ir::Value {
    let sl = &vars[base];
    let a0 = cx.iadd(cx.sym("vars"), cx.c(sl.off as i64));
    if !sub {
        return a0;
    }
    let s = cx.pop_int();
    let bound = if dep == usize::MAX {
        cx.c(count as i64)
    } else {
        whole_of(cx, vars, dep)
    };
    let bad = cx.bor(cx.icmp(IntCC::SignedLessThan, s, cx.c(1)),
                     cx.icmp(IntCC::SignedGreaterThan, s, bound));
    let okb = cx.blk();
    let errb = cx.blk();
    cx.brif(bad, errb, okb);
    cx.at(errb);
    cx.call("rt_err", &[cx.iadd(cx.sym("strs"), cx.c(strs[0].0 as i64)),
                        cx.c(strs[0].1 as i64), cx.c(line)]);
    cx.retn(cx.c(1));
    cx.at(okb);
    cx.iadd(a0, cx.imul(cx.isub(s, cx.c(1)), cx.c(elem_stride(vars, base, count))))
}

/// Address and length of a reference-modified item: the stack holds the
/// subscript when `sub`, the start, and the length when `has_len`, as
/// for vm::ref_bytes. A slice outside the item is a runtime error.
#[allow(clippy::too_many_arguments)]
fn refmod_at(cx: &mut Cx, vars: &[VarSlot], strs: &[(u32, usize)], base: usize, count: usize,
             dep: usize, sub: bool, has_len: bool, line: i64) -> (ir::Value, ir::Value) {
    let len = if has_len { Some(cx.pop_int()) } else { None };
    let start = cx.pop_int();
    let a = elem_at(cx, vars, strs, base, count, dep, sub, line);
    let size = cx.c(vars[base].len as i64);
    let n = match len {
        Some(l) => l,
        None => cx.iadd(cx.isub(size, start), cx.c(1)),
    };
    let end = cx.iadd(start, n); // one past the last byte, 1-based
    let bad = cx.bor(cx.bor(cx.icmp(IntCC::SignedLessThan, start, cx.c(1)),
                            cx.icmp(IntCC::SignedLessThan, n, cx.c(1))),
                     cx.icmp(IntCC::SignedGreaterThan, end, cx.iadd(size, cx.c(1))));
    let okb = cx.blk();
    let errb = cx.blk();
    cx.brif(bad, errb, okb);
    cx.at(errb);
    cx.call("rt_err", &[cx.iadd(cx.sym("strs"), cx.c(strs[4].0 as i64)),
                        cx.c(strs[4].1 as i64), cx.c(line)]);
    cx.retn(cx.c(1));
    cx.at(okb);
    (cx.iadd(a, cx.isub(start, cx.c(1))), n)
}


/// Copy slot `from` into slot `to` as the VM's CALL binds do: the value
/// is converted to `to`'s declaration (text copied and padded or cut, a
/// number fitted to the PICTURE and encoded in the USAGE).
fn copy_slot(cx: &Cx, vars: &[VarSlot], from: usize, to: usize) {
    let fs = &vars[from];
    let a = cx.iadd(cx.sym("vars"), cx.c(fs.off as i64));
    let d = cx.iadd(cx.sym("vars"), cx.c(vars[to].off as i64));
    if fs.alnum {
        store_item(cx, &vars[to], d, a, StTy::Str(fs.len));
    } else if vars[to].alnum {
        // the number as its own field shows it, as vm::convert_from does
        let v = ld_num(cx, fs, a);
        cx.call("rt_format_num",
            &[d, v, cx.c(fs.dec as i64), cx.c(fs.int as i64), cx.c(vars[to].len as i64)]);
    } else {
        let v = ld_num(cx, fs, a);
        let v = rescale_val(cx, v, fs.dec.max(0), vars[to].dec.max(0));
        store_item(cx, &vars[to], d, v, StTy::Num);
    }
}

/// `v` at `from` decimal places brought to `to` places (toward zero).
fn rescale_val(cx: &Cx, v: ir::Value, from: i32, to: i32) -> ir::Value {
    use std::cmp::Ordering::*;
    match to.cmp(&from) {
        Equal => v,
        Greater => cx.imul(v, cx.c(crate::ast::pow10((to - from).min(18)))),
        Less if from - to > 18 => cx.c(0),
        Less => cx.sdiv(v, cx.c(crate::ast::pow10(from - to))),
    }
}


/// A binary item with no decimal places: it loads as an unscaled whole
/// number (StTy::Int).
fn is_int_slot(sl: &VarSlot) -> bool {
    use crate::ast::Usage;
    !sl.alnum && sl.dec == 0 && matches!(sl.usage, Usage::BinNative | Usage::BinBig)
}

/// The raw machine word of binary item `sl` at `a`, sign- or zero-extended.
fn ld_word(cx: &Cx, sl: &VarSlot, a: ir::Value) -> ir::Value {
    use crate::ast::Usage;
    let ty = bin_ty(sl.len);
    let mut v = cx.ldt(ty, a);
    if sl.usage == Usage::BinBig && ty != I8 {
        v = cx.bswap(v);
    }
    if ty != I64 {
        v = if sl.sext { cx.sext(v) } else { cx.uext(v) };
    }
    v
}

/// Store whole number `x` into binary item `sl` (no decimal places) at
/// `a`, cut to its PICTURE's digits as fit_num cuts a scaled value.
fn st_word(cx: &Cx, sl: &VarSlot, a: ir::Value, x: ir::Value) {
    use crate::ast::Usage;
    let mut x = x;
    if (0..=16).contains(&sl.int) {
        x = cx.srem(x, cx.c(10i64.pow(sl.int as u32)));
    }
    let ty = bin_ty(sl.len);
    if ty != I64 {
        x = cx.ireduce(ty, x);
    }
    if sl.usage == Usage::BinBig && ty != I8 {
        x = cx.bswap(x);
    }
    cx.stt(x, a);
}

/// Push the value of numeric item `sl` at `a`, at its own decimal places
/// (tagged Int, with its bound, when the item is binary with no decimals).
fn push_item_num(cx: &mut Cx, sl: &VarSlot, a: ir::Value) {
    if is_int_slot(sl) {
        let x = ld_word(cx, sl, a);
        let max = if sl.kept {
            10i64.pow(sl.int as u32) - 1
        } else {
            i64::MAX >> (64 - 8 * sl.len.min(8)).saturating_sub(1)
        };
        cx.push_int(x, Whole { max, kept: sl.kept });
    } else {
        let x = ld_num(cx, sl, a);
        cx.push_num(x);
    }
}

/// A StrSplit destination, precomputed at emit time.
struct SDest { off: i32, len: i64, dk: i64, lit: Option<usize>, all: bool }

/// Per-function lowering context: the builder plus resolved refs.
struct Cx<'a> {
    fb: RefCell<FunctionBuilder<'a>>,
    /// Pre-computed `symbol_value` results, inserted in the entry block so
    /// they dominate every block and `sym` stays a pure (&self) lookup.
    syms: HashMap<&'static str, ir::Value>,
    f: HashMap<String, ir::FuncRef>,
    params: Vec<ir::Value>,
    // value stack (variable slots reused across expressions)
    vars: Vec<Variable>,
    /// per-depth length variables for StTy::Dyn entries
    lvars: Vec<Variable>,
    stack: Vec<(Variable, StTy)>,
}

impl<'a> Cx<'a> {
    fn new(fb: RefCell<FunctionBuilder<'a>>,
           syms: HashMap<&'static str, ir::Value>,
           f: HashMap<String, ir::FuncRef>,
           params: Vec<ir::Value>) -> Self {
        Cx { fb, syms, f, params, vars: Vec::new(), lvars: Vec::new(), stack: Vec::new() }
    }
    fn c(&self, n: i64) -> ir::Value { self.fb.borrow_mut().ins().iconst(I64, n) }
    fn c32(&self, n: i32) -> ir::Value { self.fb.borrow_mut().ins().iconst(I32, n as i64) }
    fn ld(&self, addr: ir::Value, off: i32) -> ir::Value {
        self.fb.borrow_mut().ins().load(I64, ir::MemFlagsData::new(), addr, Offset32::new(off))
    }
    fn st(&self, addr: ir::Value, off: i32, v: ir::Value) {
        self.fb.borrow_mut().ins().store(ir::MemFlagsData::new(), v, addr, Offset32::new(off));
    }
    fn ldb(&self, addr: ir::Value) -> ir::Value {
        let b = self.fb.borrow_mut().ins().load(I8, ir::MemFlagsData::new(), addr, Offset32::new(0));
        self.fb.borrow_mut().ins().uextend(I64, b)
    }
    fn stb(&self, addr: ir::Value, v: ir::Value) {
        let b = self.fb.borrow_mut().ins().ireduce(I8, v);
        self.fb.borrow_mut().ins().store(ir::MemFlagsData::new(), b, addr, Offset32::new(0));
    }
    /// Store a two-char FILE STATUS code: c0 at `addr`, c1 at `addr + 1`.
    fn st2(&self, addr: ir::Value, c0: u8, c1: u8) {
        self.stb(addr, self.c(c0 as i64));
        let a1 = self.iadd(addr, self.c(1));
        self.stb(a1, self.c(c1 as i64));
    }
    fn sym(&self, name: &str) -> ir::Value { *self.syms.get(name).expect("global") }
    fn blk(&self) -> ir::Block { self.fb.borrow_mut().create_block() }
    fn at(&self, b: ir::Block) { self.fb.borrow_mut().switch_to_block(b); }
    fn br(&self, b: ir::Block) {
        // a jump to the block currently being emitted into is a no-op:
        // the next instruction simply continues in this block (the
        // basic-block merge in emit_main relies on this)
        if self.fb.borrow().current_block() == Some(b) { return; }
        self.fb.borrow_mut().ins().jump(b, &[]);
    }
    /// A jump that is never a no-op: GO TO or PERFORM back to the start of
    /// the block it is in (a paragraph that loops on itself) must jump.
    fn jump(&self, b: ir::Block) { self.fb.borrow_mut().ins().jump(b, &[]); }
    fn brif(&self, cond: ir::Value, t: ir::Block, f: ir::Block) {
        self.fb.borrow_mut().ins().brif(cond, t, &[], f, &[]);
    }
    fn ret(&self) { self.fb.borrow_mut().ins().return_(&[]); }
    fn retn(&self, v: ir::Value) { self.fb.borrow_mut().ins().return_(&[v]); }
    fn iadd(&self, a: ir::Value, b: ir::Value) -> ir::Value { self.fb.borrow_mut().ins().iadd(a, b) }
    fn isub(&self, a: ir::Value, b: ir::Value) -> ir::Value { self.fb.borrow_mut().ins().isub(a, b) }
    fn imul(&self, a: ir::Value, b: ir::Value) -> ir::Value { self.fb.borrow_mut().ins().imul(a, b) }
    fn sdiv(&self, a: ir::Value, b: ir::Value) -> ir::Value { self.fb.borrow_mut().ins().sdiv(a, b) }
    fn srem(&self, a: ir::Value, b: ir::Value) -> ir::Value { self.fb.borrow_mut().ins().srem(a, b) }
    fn icmp(&self, cc: IntCC, a: ir::Value, b: ir::Value) -> ir::Value {
        self.fb.borrow_mut().ins().icmp(cc, a, b)
    }
    fn sel(&self, c: ir::Value, x: ir::Value, y: ir::Value) -> ir::Value {
        self.fb.borrow_mut().ins().select(c, x, y)
    }
    fn band(&self, a: ir::Value, b: ir::Value) -> ir::Value { self.fb.borrow_mut().ins().band(a, b) }
    fn bor(&self, a: ir::Value, b: ir::Value) -> ir::Value { self.fb.borrow_mut().ins().bor(a, b) }
    fn ushr(&self, a: ir::Value, b: ir::Value) -> ir::Value { self.fb.borrow_mut().ins().ushr(a, b) }
    fn ireduce(&self, ty: ir::Type, v: ir::Value) -> ir::Value { self.fb.borrow_mut().ins().ireduce(ty, v) }
    fn sext(&self, v: ir::Value) -> ir::Value { self.fb.borrow_mut().ins().sextend(I64, v) }
    fn uext(&self, v: ir::Value) -> ir::Value { self.fb.borrow_mut().ins().uextend(I64, v) }
    fn uext32(&self, v: ir::Value) -> ir::Value { self.fb.borrow_mut().ins().uextend(I32, v) }
    /// Load a `ty`-wide integer at `addr` (no alignment assumed).
    fn ldt(&self, ty: ir::Type, addr: ir::Value) -> ir::Value {
        self.fb.borrow_mut().ins().load(ty, ir::MemFlagsData::new(), addr, Offset32::new(0))
    }
    /// Store `v` (any integer width) at `addr`.
    fn stt(&self, v: ir::Value, addr: ir::Value) {
        self.fb.borrow_mut().ins().store(ir::MemFlagsData::new(), v, addr, Offset32::new(0));
    }
    fn bswap(&self, v: ir::Value) -> ir::Value { self.fb.borrow_mut().ins().bswap(v) }
    fn st32(&self, addr: ir::Value, v: ir::Value) {
        self.fb.borrow_mut().ins().store(ir::MemFlagsData::new(), v, addr, Offset32::new(0));
    }
    fn var(&mut self) -> Variable { self.fb.borrow_mut().declare_var(I64) }
    fn dvar(&self, v: Variable, val: ir::Value) { self.fb.borrow_mut().def_var(v, val); }
    fn uvar(&self, v: Variable) -> ir::Value { self.fb.borrow_mut().use_var(v) }
    /// Call a helper. Returns the result value if the helper returns one.
    fn call(&self, name: &str, args: &[ir::Value]) -> Option<ir::Value> {
        let fref = *self.f.get(name).expect("funcref");
        let inst = self.fb.borrow_mut().ins().call(fref, args);
        let fb = self.fb.borrow();
        fb.inst_results(inst).first().copied()
    }
    fn param(&self, i: usize) -> ir::Value { self.params[i] }
    fn push_num(&mut self, v: ir::Value) {
        let d = self.stack.len();
        if self.vars.len() <= d { self.vars.push(self.fb.borrow_mut().declare_var(I64)); }
        let var = self.vars[d];
        self.fb.borrow_mut().def_var(var, v);
        self.stack.push((var, StTy::Num));
    }
    fn push_str(&mut self, addr: ir::Value, len: usize) {
        let d = self.stack.len();
        if self.vars.len() <= d { self.vars.push(self.fb.borrow_mut().declare_var(I64)); }
        let var = self.vars[d];
        self.fb.borrow_mut().def_var(var, addr);
        self.stack.push((var, StTy::Str(len)));
    }
    /// Push text of a run-time length: its address and its length.
    fn push_dyn(&mut self, addr: ir::Value, len: ir::Value) {
        let d = self.stack.len();
        if self.vars.len() <= d { self.vars.push(self.fb.borrow_mut().declare_var(I64)); }
        while self.lvars.len() <= d { let v = self.fb.borrow_mut().declare_var(I64); self.lvars.push(v); }
        let var = self.vars[d];
        let lv = self.lvars[d];
        self.fb.borrow_mut().def_var(var, addr);
        self.fb.borrow_mut().def_var(lv, len);
        self.stack.push((var, StTy::Dyn(lv)));
    }
    /// The length of a text stack entry, as a value.
    fn str_len(&self, ty: StTy) -> ir::Value {
        match ty {
            StTy::Str(n) => self.c(n as i64),
            StTy::Dyn(lv) => self.uvar(lv),
            StTy::Num | StTy::Int(_) => self.c(0),
        }
    }
    /// Pop a value; a whole number comes back as Num.
    fn pop(&mut self) -> (ir::Value, StTy) {
        match self.pop_raw() {
            (v, StTy::Int(_)) => (v, StTy::Num),
            other => other,
        }
    }
    /// Pop a value as it was pushed, StTy::Int included.
    fn pop_raw(&mut self) -> (ir::Value, StTy) {
        let (var, ty) = self.stack.pop().expect("stack underflow");
        (self.fb.borrow_mut().use_var(var), ty)
    }
    /// Pop a whole number (a subscript, a slice's start or length): the
    /// code generator pushes those with no decimal places.
    fn pop_int(&mut self) -> ir::Value {
        match self.pop_raw() {
            (v, _) => v,
        }
    }
    /// What `op` of the two values on top of the stack gives when it can be
    /// computed on whole numbers.
    fn whole_result(&self, op: &Ins) -> Option<Whole> {
        match self.stack[..] {
            [.., (_, StTy::Int(a)), (_, StTy::Int(b))] => Whole::combine(a, b, op),
            _ => None,
        }
    }
    /// Push a whole number, unscaled.
    fn push_int(&mut self, v: ir::Value, w: Whole) {
        self.push_num(v);
        if let Some(e) = self.stack.last_mut() { e.1 = StTy::Int(w); }
    }
    /// Dispatch on a runtime value to one of the pre-created blocks
    /// (jump table; used for the shadow-callstack `Ret`).
    fn ret_dispatch(&mut self, saved: ir::Value, table: &[ir::Block], fallback: ir::Block) {
        let mut sw = Switch::new();
        // entry i = return address i -> its block; addresses that are not
        // real call-return targets point at `fallback` so the switch adds
        // no extra edges into ordinary blocks (which would break SSA
        // dominance for values defined along the fall-through path)
        for (i, &b) in table.iter().enumerate() {
            sw.set_entry(i as u128, b);
        }
        sw.emit(&mut *self.fb.borrow_mut(), saved, fallback);
    }
}




// ------------------------------------------------------------------ build
impl Nat {
    fn sig_of(&self, name: &str) -> Signature {
        let (_, params, ret) = HELPERS.iter().find(|h| h.0 == name).expect("helper");
        let mut s = Signature::new(isa::CallConv::WindowsFastcall);
        for p in *params { s.params.push(AbiParam::new(*p)); }
        if let Some(r) = ret { s.returns.push(AbiParam::new(*r)); }
        s
    }

    fn build_fn(&mut self, name: &str, _linkage: Linkage, sig: &Signature,
                gnames: &[&'static str], frels: &[(&str, FuncId)],
                body: &dyn for<'x> Fn(&mut Cx<'x>)) -> Res<()> {
        let fid = self.fids[name];
        let mut ctx = Context::new();
        ctx.func = Function::with_name_signature(UserFuncName::user(0, fid.as_u32()), sig.clone());
        let mut g = HashMap::new();
        for gn in gnames {
            g.insert(*gn, self.module.declare_data_in_func(self.d[*gn], &mut ctx.func));
        }
        let mut f = HashMap::new();
        for (fname, fid2) in frels {
            f.insert(fname.to_string(), self.module.declare_func_in_func(*fid2, &mut ctx.func));
        }
        let mut fbcx = FunctionBuilderContext::new();
        let dump = std::env::var("FERROBOL_DUMP").is_ok() && name == "cobol_main";
        {
            let mut fb = FunctionBuilder::new(&mut ctx.func, &mut fbcx);
            let entry = fb.create_block();
            fb.switch_to_block(entry);
            fb.append_block_params_for_function_params(entry);
            let params = fb.block_params(entry).to_vec();
            // Pre-compute symbol values in the entry block: they dominate
            // every block, so helpers can be pure lookups (&self).
            let mut syms = HashMap::new();
            for (gn, gv) in &g {
                syms.insert(*gn, fb.ins().symbol_value(self.ptrty, *gv));
            }
            let mut cx = Cx::new(RefCell::new(fb), syms, f, params);
            body(&mut cx);
            let mut fb = cx.fb.into_inner();
            fb.seal_all_blocks();
            fb.finalize(self.module.target_config());
        }
        if dump { println!("{}", ctx.func); }
        self.module.define_function(fid, &mut ctx)
            .map_err(|e| format!("{}: {:?}", name, e))?;
        // FERROBOL_SRCMAP=file: write "start end instruction" code ranges of
        // cobol_main, to map a profiler's addresses back to the bytecode
        if name == "cobol_main" {
            if let Ok(path) = std::env::var("FERROBOL_SRCMAP") {
                if let Some(cc) = ctx.compiled_code() {
                    let mut out = String::new();
                    let base = ctx.func.params.base_srcloc();
                    for r in cc.buffer.get_srclocs_sorted() {
                        let l = if r.loc.is_rel() { r.loc.as_rel().expand(base) } else { r.loc.as_abs() };
                        if !l.is_default() {
                            out.push_str(&format!("{} {} {}\n", r.start, r.end, l.bits() - 1));
                        }
                    }
                    let _ = std::fs::write(path, out);
                }
            }
        }
        Ok(())
    }
}

// ------------------------------------------------------------- helpers A
impl Nat {
    fn emit_helpers_a(&mut self) -> Res<()> {
        // rt_putc(c)
        let sig = self.sig_of("rt_putc");
        self.build_fn("rt_putc", Linkage::Local, &sig,
            &["outbuf", "outpos"], &[("rt_flush", self.fids["rt_flush"])],
            &|cx: &mut Cx| {
                let c = cx.param(0);
                let pos0 = cx.ld(cx.sym("outpos"), 0);
                let full = cx.icmp(IntCC::SignedGreaterThan, pos0, cx.c(65534));
                let body = cx.blk(); let flush = cx.blk();
                cx.brif(full, flush, body);
                cx.at(flush);
                cx.call("rt_flush", &[]);
                cx.br(body);
                cx.at(body);
                let addr = cx.iadd(cx.sym("outbuf"), pos0);
                cx.stb(addr, c);
                cx.st(cx.sym("outpos"), 0, cx.iadd(pos0, cx.c(1)));
                cx.ret();
            })?;

        // rt_flush()
        let sig = self.sig_of("rt_flush");
        self.build_fn("rt_flush", Linkage::Local, &sig,
            &["outbuf", "outpos", "outh", "written"],
            &[("writefile", self.f_writefile)],
            &|cx: &mut Cx| {
                let pos = cx.ld(cx.sym("outpos"), 0);
                let zero = cx.c(0);
                let done = cx.blk(); let dofl = cx.blk();
                cx.brif(cx.icmp(IntCC::Equal, pos, zero), done, dofl);
                cx.at(dofl);
                let outh = cx.ld(cx.sym("outh"), 0);
                let buf = cx.sym("outbuf");
                let n32 = cx.ireduce(I32, pos);
                let w = cx.sym("written");
                let nul = cx.c(0);
                cx.call("writefile", &[outh, buf, n32, w, nul]);
                cx.st(cx.sym("outpos"), 0, zero);
                cx.br(done);
                cx.at(done);
                cx.ret();
            })?;

        // rt_print_bytes(ptr, len)
        let sig = self.sig_of("rt_print_bytes");
        self.build_fn("rt_print_bytes", Linkage::Local, &sig,
            &[], &[("rt_putc", self.fids["rt_putc"])],
            &|cx: &mut Cx| {
                let p = cx.param(0); let n = cx.param(1);
                let i = cx.var(); cx.dvar(i, cx.c(0));
                let cond = cx.blk(); let bd = cx.blk(); let done = cx.blk();
                cx.br(cond);
                cx.at(cond);
                let iv = cx.uvar(i);
                cx.brif(cx.icmp(IntCC::UnsignedLessThan, iv, n), bd, done);
                cx.at(bd);
                let b = cx.ldb(cx.iadd(p, iv));
                cx.call("rt_putc", &[b]);
                cx.dvar(i, cx.iadd(iv, cx.c(1)));
                cx.br(cond);
                cx.at(done);
                cx.ret();
            })?;

        // rt_print_trim(ptr, len) — trailing-trimmed display (VM trim_end)
        let sig = self.sig_of("rt_print_trim");
        self.build_fn("rt_print_trim", Linkage::Local, &sig,
            &[], &[("rt_trim_len", self.fids["rt_trim_len"]), ("rt_putc", self.fids["rt_putc"])],
            &|cx: &mut Cx| {
                let p = cx.param(0); let n = cx.param(1);
                let l = cx.call("rt_trim_len", &[p, n]).unwrap();
                let i = cx.var(); cx.dvar(i, cx.c(0));
                let cond = cx.blk(); let bd = cx.blk(); let done = cx.blk();
                cx.br(cond);
                cx.at(cond);
                let iv = cx.uvar(i);
                cx.brif(cx.icmp(IntCC::UnsignedLessThan, iv, l), bd, done);
                cx.at(bd);
                let b = cx.ldb(cx.iadd(p, iv));
                cx.call("rt_putc", &[b]);
                cx.dvar(i, cx.iadd(iv, cx.c(1)));
                cx.br(cond);
                cx.at(done);
                cx.ret();
            })?;

        // rt_copy(dst, src, len)
        let sig = self.sig_of("rt_copy");
        self.build_fn("rt_copy", Linkage::Local, &sig, &[], &[],
            &|cx: &mut Cx| {
                let d = cx.param(0); let s = cx.param(1); let n = cx.param(2);
                let i = cx.var(); cx.dvar(i, cx.c(0));
                let cond = cx.blk(); let bd = cx.blk(); let done = cx.blk();
                cx.br(cond);
                cx.at(cond);
                let iv = cx.uvar(i);
                cx.brif(cx.icmp(IntCC::UnsignedLessThan, iv, n), bd, done);
                cx.at(bd);
                let b = cx.ldb(cx.iadd(s, iv));
                cx.stb(cx.iadd(d, iv), b);
                cx.dvar(i, cx.iadd(iv, cx.c(1)));
                cx.br(cond);
                cx.at(done);
                cx.ret();
            })?;

        // rt_pad(ptr, len)
        let sig = self.sig_of("rt_pad");
        self.build_fn("rt_pad", Linkage::Local, &sig, &[], &[],
            &|cx: &mut Cx| {
                let p = cx.param(0); let n = cx.param(1);
                let i = cx.var(); cx.dvar(i, cx.c(0));
                let cond = cx.blk(); let bd = cx.blk(); let done = cx.blk();
                cx.br(cond);
                cx.at(cond);
                let iv = cx.uvar(i);
                cx.brif(cx.icmp(IntCC::UnsignedLessThan, iv, n), bd, done);
                cx.at(bd);
                cx.stb(cx.iadd(p, iv), cx.c(32));
                cx.dvar(i, cx.iadd(iv, cx.c(1)));
                cx.br(cond);
                cx.at(done);
                cx.ret();
            })?;

        // rt_trim_len(ptr, len) -> i64  (length after trailing-space trim)
        let sig = self.sig_of("rt_trim_len");
        self.build_fn("rt_trim_len", Linkage::Local, &sig, &[], &[],
            &|cx: &mut Cx| {
                let p = cx.param(0); let n = cx.param(1);
                let i = cx.var(); cx.dvar(i, n);
                let test = cx.blk(); let cont = cx.blk(); let dec = cx.blk(); let done = cx.blk();
                cx.br(test);
                cx.at(test);
                let iv = cx.uvar(i);
                cx.brif(cx.icmp(IntCC::Equal, iv, cx.c(0)), done, cont);
                cx.at(cont);
                let addr = cx.iadd(p, cx.isub(iv, cx.c(1)));
                let b = cx.ldb(addr);
                cx.brif(cx.icmp(IntCC::NotEqual, b, cx.c(32)), done, dec);
                cx.at(dec);
                cx.dvar(i, cx.isub(iv, cx.c(1)));
                cx.br(test);
                cx.at(done);
                cx.retn(cx.uvar(i));
            })?;

        // rt_strfn(ptr, len, f) — rewrite a field in place for an
        // intrinsic function (VM Ins::StrFn): f 0 = drop leading spaces and
        // pad on the right (TRIM), 1 = upper case, 2 = lower case
        let sig = self.sig_of("rt_strfn");
        self.build_fn("rt_strfn", Linkage::Local, &sig,
            &[], &[("rt_copy", self.fids["rt_copy"]), ("rt_pad", self.fids["rt_pad"])],
            &|cx: &mut Cx| {
                let p = cx.param(0); let n = cx.param(1); let f = cx.param(2);
                let lj = cx.blk(); let cs = cx.blk();
                cx.brif(cx.icmp(IntCC::Equal, f, cx.c(0)), lj, cs);
                // ---- left-justify ----
                cx.at(lj);
                let k = cx.var(); cx.dvar(k, cx.c(0));
                let lcond = cx.blk(); let lchk = cx.blk(); let linc = cx.blk();
                let ldone = cx.blk();
                cx.br(lcond);
                cx.at(lcond);
                let kv = cx.uvar(k);
                cx.brif(cx.icmp(IntCC::UnsignedLessThan, kv, n), lchk, ldone);
                cx.at(lchk);
                let b = cx.ldb(cx.iadd(p, kv));
                cx.brif(cx.icmp(IntCC::Equal, b, cx.c(32)), linc, ldone);
                cx.at(linc);
                cx.dvar(k, cx.iadd(kv, cx.c(1)));
                cx.br(lcond);
                cx.at(ldone);
                let kv = cx.uvar(k);
                let m = cx.isub(n, kv);
                // forward byte copy: safe with the destination below the source
                cx.call("rt_copy", &[p, cx.iadd(p, kv), m]);
                cx.call("rt_pad", &[cx.iadd(p, m), kv]);
                cx.ret();
                // ---- case ----
                cx.at(cs);
                let up = cx.icmp(IntCC::Equal, f, cx.c(1));
                let lo = cx.sel(up, cx.c(97), cx.c(65));
                let hi = cx.sel(up, cx.c(122), cx.c(90));
                let delta = cx.sel(up, cx.c(-32), cx.c(32));
                let i = cx.var(); cx.dvar(i, cx.c(0));
                let ccond = cx.blk(); let cbody = cx.blk(); let cdone = cx.blk();
                cx.br(ccond);
                cx.at(ccond);
                let iv = cx.uvar(i);
                cx.brif(cx.icmp(IntCC::UnsignedLessThan, iv, n), cbody, cdone);
                cx.at(cbody);
                let a = cx.iadd(p, iv);
                let b = cx.ldb(a);
                let inr = cx.band(cx.icmp(IntCC::UnsignedGreaterThanOrEqual, b, lo),
                                  cx.icmp(IntCC::UnsignedLessThanOrEqual, b, hi));
                cx.stb(a, cx.sel(inr, cx.iadd(b, delta), b));
                cx.dvar(i, cx.iadd(iv, cx.c(1)));
                cx.br(ccond);
                cx.at(cdone);
                cx.ret();
            })?;
        Ok(())
    }
}

// ------------------------------------------------------------- helpers B
impl Nat {
    fn emit_helpers_b(&mut self) -> Res<()> {
        // rt_pack(buf, val, ndigits, dec, signed, comp3) — write a
        // byte-group numeric's true storage bytes into the alnum buffer:
        // zoned decimal (ASCII digits; negative overpunch '{' for 0 and
        // 'A'..'I' for 1..9 on the last digit) or packed decimal (COMP-3
        // nibbles, sign C/D). Byte-for-byte parity with
        // crate::bytes::{encode_zoned, encode_comp3}.
        let sig = self.sig_of("rt_pack");
        self.build_fn("rt_pack", Linkage::Local, &sig,
            &["pow10"], &[],
            &|cx: &mut Cx| {
                let buf = cx.param(0); let val = cx.param(1); let nd = cx.param(2);
                let dec = cx.param(3); let signed = cx.param(4); let comp3 = cx.param(5);
                let done = cx.blk(); let packed = cx.blk(); let zoned = cx.blk();
                cx.brif(cx.icmp(IntCC::NotEqual, comp3, cx.c(0)), packed, zoned);
                // digit_at(d, p) = (d / 10^p) % 10, with p held in 0..18: the
                // packed path asks for a digit in the sign and pad nibbles
                // too (p < 0), and must not divide by what's before pow10
                let digit_at = |cx: &mut Cx, d: ir::Value, p: ir::Value| -> ir::Value {
                    let p = cx.sel(cx.icmp(IntCC::SignedLessThan, p, cx.c(0)), cx.c(0), p);
                    let p18 = cx.sel(cx.icmp(IntCC::SignedGreaterThan, p, cx.c(18)),
                                     cx.c(18), p);
                    cx.srem(cx.sdiv(d, cx.ld(cx.iadd(cx.sym("pow10"),
                                             cx.imul(p18, cx.c(8))), 0)), cx.c(10))
                };
                // ---- zoned path ----
                cx.at(zoned);
                let ndc = cx.sel(cx.icmp(IntCC::SignedLessThan, nd, cx.c(0)), cx.c(0),
                             cx.sel(cx.icmp(IntCC::SignedGreaterThan, nd, cx.c(18)),
                                    cx.c(18), nd));
                // |val| (two's-complement negate; never i64::MIN here)
                let av = cx.sel(cx.icmp(IntCC::SignedLessThan, val, cx.c(0)),
                                cx.isub(cx.c(0), val), val);
                // D = (|val| / 10^max(2-dec,0)) % 10^nd — truncated to field
                let e = cx.c(0); let _ = dec; // a value is at the field's decimal places
                let d0 = cx.srem(cx.sdiv(av, cx.ld(cx.iadd(cx.sym("pow10"),
                                       cx.imul(e, cx.c(8))), 0)),
                                 cx.ld(cx.iadd(cx.sym("pow10"), cx.imul(ndc, cx.c(8))), 0));
                let neg = cx.band(cx.sel(cx.icmp(IntCC::NotEqual, signed, cx.c(0)),
                                         cx.c(1), cx.c(0)),
                                  cx.sel(cx.icmp(IntCC::SignedLessThan, val, cx.c(0)),
                                         cx.c(1), cx.c(0)));
                let negb = cx.icmp(IntCC::NotEqual, neg, cx.c(0));
                let i = cx.var(); cx.dvar(i, cx.c(0));
                let cnd = cx.blk(); let bd = cx.blk();
                cx.br(cnd);
                cx.at(cnd);
                let iv = cx.uvar(i);
                cx.brif(cx.icmp(IntCC::UnsignedLessThan, iv, ndc), bd, done);
                cx.at(bd);
                let p = cx.isub(cx.isub(ndc, cx.c(1)), iv);
                let digit = digit_at(cx, d0, p);
                let ch = cx.iadd(cx.c(48), digit);
                let islastb = cx.icmp(IntCC::Equal, iv, cx.isub(ndc, cx.c(1)));
                let isovb = cx.band(negb, islastb);
                let iszerob = cx.icmp(IntCC::Equal, digit, cx.c(0));
                let ch = cx.sel(isovb,
                                cx.sel(iszerob, cx.c(123), cx.iadd(cx.c(64), digit)),
                                ch);
                cx.stb(cx.iadd(buf, iv), ch);
                cx.dvar(i, cx.iadd(iv, cx.c(1)));
                cx.br(cnd);
                // ---- packed path ----
                cx.at(packed);
                let ndc = cx.sel(cx.icmp(IntCC::SignedLessThan, nd, cx.c(0)), cx.c(0),
                             cx.sel(cx.icmp(IntCC::SignedGreaterThan, nd, cx.c(18)),
                                    cx.c(18), nd));
                let av = cx.sel(cx.icmp(IntCC::SignedLessThan, val, cx.c(0)),
                                cx.isub(cx.c(0), val), val);
                let e = cx.c(0); let _ = dec; // a value is at the field's decimal places
                let d0 = cx.srem(cx.sdiv(av, cx.ld(cx.iadd(cx.sym("pow10"),
                                       cx.imul(e, cx.c(8))), 0)),
                                 cx.ld(cx.iadd(cx.sym("pow10"), cx.imul(ndc, cx.c(8))), 0));
                let neg = cx.band(cx.sel(cx.icmp(IntCC::NotEqual, signed, cx.c(0)),
                                         cx.c(1), cx.c(0)),
                                  cx.sel(cx.icmp(IntCC::SignedLessThan, val, cx.c(0)),
                                         cx.c(1), cx.c(0)));
                let negb = cx.icmp(IntCC::NotEqual, neg, cx.c(0));
                let sign = cx.sel(negb, cx.c(13), cx.c(12)); // 0xD negative / 0xC positive
                let bsn = cx.sdiv(cx.iadd(ndc, cx.c(2)), cx.c(2)); // ceil((nd+1)/2)
                let stream = cx.imul(bsn, cx.c(2));
                let lastidx = cx.isub(stream, cx.c(1));
                let nib_at = |cx: &mut Cx, d: ir::Value, s: ir::Value| -> ir::Value {
                    let islast = cx.icmp(IntCC::Equal, s, lastidx);
                    let p = cx.isub(cx.isub(stream, cx.c(2)), s);
                    let dv = digit_at(cx, d, p);
                    cx.sel(islast, sign, dv)
                };
                let j = cx.var(); cx.dvar(j, cx.c(0));
                let cnd2 = cx.blk(); let bd2 = cx.blk();
                cx.br(cnd2);
                cx.at(cnd2);
                let jv = cx.uvar(j);
                cx.brif(cx.icmp(IntCC::UnsignedLessThan, jv, bsn), bd2, done);
                cx.at(bd2);
                let s0 = cx.imul(jv, cx.c(2));
                let n0 = nib_at(cx, d0, s0);
                let n1 = nib_at(cx, d0, cx.iadd(s0, cx.c(1)));
                cx.stb(cx.iadd(buf, jv), cx.iadd(cx.imul(n0, cx.c(16)), n1));
                cx.dvar(j, cx.iadd(jv, cx.c(1)));
                cx.br(cnd2);
                cx.at(done);
                cx.ret();
            })?;
        // rt_unpack(buf, ndigits, dec, comp3) -> i64 — strict decode of a
        // byte-group buffer's true storage bytes (inverse of rt_pack).
        // Any non-digit in a zoned field (except a final overpunch
        // '{' / 'A'..'I') makes the whole field garbage and yields 0 —
        // parity with crate::bytes::{decode_zoned, decode_comp3}.
        let sig = self.sig_of("rt_unpack");
        self.build_fn("rt_unpack", Linkage::Local, &sig,
            &["pow10"], &[],
            &|cx: &mut Cx| {
                let buf = cx.param(0); let nd = cx.param(1);
                let dec = cx.param(2); let comp3 = cx.param(3);
                let pdone = cx.blk(); let packed = cx.blk(); let zoned = cx.blk();
                cx.brif(cx.icmp(IntCC::NotEqual, comp3, cx.c(0)), packed, zoned);
                // ---- zoned path ----
                cx.at(zoned);
                let ndc = cx.sel(cx.icmp(IntCC::SignedLessThan, nd, cx.c(0)), cx.c(0),
                             cx.sel(cx.icmp(IntCC::SignedGreaterThan, nd, cx.c(18)),
                                    cx.c(18), nd));
                let e = cx.c(0); let _ = dec; // a value is at the field's decimal places
                let scale = cx.ld(cx.iadd(cx.sym("pow10"), cx.imul(e, cx.c(8))), 0);
                let zd = cx.var(); let zneg = cx.var(); let zbad = cx.var();
                cx.dvar(zd, cx.c(0)); cx.dvar(zneg, cx.c(0)); cx.dvar(zbad, cx.c(0));
                let i = cx.var(); cx.dvar(i, cx.c(0));
                let cnd = cx.blk(); let bd = cx.blk(); let zdone = cx.blk();
                cx.br(cnd);
                cx.at(cnd);
                let iv = cx.uvar(i);
                cx.brif(cx.icmp(IntCC::UnsignedLessThan, iv, ndc), bd, zdone);
                cx.at(bd);
                let b = cx.ldb(cx.iadd(buf, iv));
                let isdigb = cx.icmp(IntCC::UnsignedLessThan,
                                     cx.isub(b, cx.c(48)), cx.c(10));
                let islastb = cx.icmp(IntCC::Equal, iv, cx.isub(ndc, cx.c(1)));
                let isbrb = cx.icmp(IntCC::Equal, b, cx.c(123)); // '{' = negative 0
                let isaib = cx.icmp(IntCC::UnsignedLessThan,
                                    cx.isub(b, cx.c(65)), cx.c(9)); // 'A'..'I'
                let notdig = cx.icmp(IntCC::NotEqual,
                                     cx.sel(isdigb, cx.c(0), cx.c(1)), cx.c(0));
                let ov = cx.band(islastb, cx.band(notdig, cx.bor(isbrb, isaib)));
                let valid = cx.bor(isdigb, cx.band(islastb, cx.bor(isbrb, isaib)));
                let digit = cx.sel(isdigb, cx.isub(b, cx.c(48)),
                               cx.sel(isbrb, cx.c(0), cx.isub(b, cx.c(64)))); // 'A' = 1
                cx.dvar(zd, cx.iadd(cx.imul(cx.uvar(zd), cx.c(10)), digit));
                cx.dvar(zneg, cx.bor(cx.uvar(zneg), cx.sel(ov, cx.c(1), cx.c(0))));
                cx.dvar(zbad, cx.bor(cx.uvar(zbad), cx.sel(valid, cx.c(0), cx.c(1))));
                cx.dvar(i, cx.iadd(iv, cx.c(1)));
                cx.br(cnd);
                cx.at(zdone);
                let scaled = cx.imul(cx.uvar(zd), scale);
                let badb = cx.icmp(IntCC::NotEqual, cx.uvar(zbad), cx.c(0));
                let negb = cx.icmp(IntCC::NotEqual, cx.uvar(zneg), cx.c(0));
                cx.retn(cx.sel(badb, cx.c(0),
                           cx.sel(negb, cx.isub(cx.c(0), scaled), scaled)));
                // ---- packed path ----
                cx.at(packed);
                let ndc = cx.sel(cx.icmp(IntCC::SignedLessThan, nd, cx.c(0)), cx.c(0),
                             cx.sel(cx.icmp(IntCC::SignedGreaterThan, nd, cx.c(18)),
                                    cx.c(18), nd));
                let e = cx.c(0); let _ = dec; // a value is at the field's decimal places
                let scale = cx.ld(cx.iadd(cx.sym("pow10"), cx.imul(e, cx.c(8))), 0);
                let bsn = cx.sdiv(cx.iadd(ndc, cx.c(2)), cx.c(2));
                let stream = cx.imul(bsn, cx.c(2));
                let pd = cx.var(); cx.dvar(pd, cx.c(0));
                let s = cx.var(); cx.dvar(s, cx.c(0));
                let cnd2 = cx.blk(); let bd2 = cx.blk();
                cx.br(cnd2);
                cx.at(cnd2);
                let sv = cx.uvar(s);
                let limit = cx.isub(stream, cx.c(1));
                cx.brif(cx.icmp(IntCC::UnsignedLessThan, sv, limit), bd2, pdone);
                cx.at(bd2);
                let byte = cx.ldb(cx.iadd(buf, cx.sdiv(sv, cx.c(2))));
                let evenb = cx.icmp(IntCC::Equal, cx.band(sv, cx.c(1)), cx.c(0));
                let nib = cx.sel(evenb, cx.sdiv(byte, cx.c(16)), cx.band(byte, cx.c(15)));
                cx.dvar(pd, cx.iadd(cx.imul(cx.uvar(pd), cx.c(10)), nib));
                cx.dvar(s, cx.iadd(sv, cx.c(1)));
                cx.br(cnd2);
                cx.at(pdone);
                let lastb = cx.ldb(cx.iadd(buf, cx.isub(bsn, cx.c(1))));
                let negb = cx.icmp(IntCC::Equal, cx.band(lastb, cx.c(15)), cx.c(13));
                let scaled = cx.imul(cx.uvar(pd), scale);
                cx.retn(cx.sel(negb, cx.isub(cx.c(0), scaled), scaled));
            })?;
        // rt_print_int(v)
        let sig = self.sig_of("rt_print_int");
        self.build_fn("rt_print_int", Linkage::Local, &sig,
            &["tmpbuf"], &[("rt_putc", self.fids["rt_putc"])],
            &|cx: &mut Cx| {
                let v = cx.param(0);
                let av = cx.var(); let t = cx.var(); let d = cx.var();
                cx.dvar(av, v); cx.dvar(t, cx.c(0));
                let vneg = cx.blk(); let zchk = cx.blk(); let zblk = cx.blk();
                let dcond = cx.blk(); let dbody = cx.blk(); let ddone = cx.blk();
                let pcond = cx.blk(); let pbody = cx.blk(); let pdone = cx.blk();
                cx.brif(cx.icmp(IntCC::SignedLessThan, v, cx.c(0)), vneg, zchk);
                cx.at(vneg);
                cx.call("rt_putc", &[cx.c(45)]);
                cx.dvar(av, cx.isub(cx.c(0), v));
                cx.br(dcond);
                cx.at(zchk);
                let a0 = cx.uvar(av);
                cx.brif(cx.icmp(IntCC::Equal, a0, cx.c(0)), zblk, dcond);
                cx.at(zblk);
                cx.stb(cx.sym("tmpbuf"), cx.c(48));
                cx.dvar(t, cx.c(1));
                cx.br(ddone);
                cx.at(dcond);
                let a = cx.uvar(av);
                cx.brif(cx.icmp(IntCC::SignedGreaterThan, a, cx.c(0)), dbody, ddone);
                cx.at(dbody);
                let q = cx.srem(a, cx.c(10));
                let tv = cx.uvar(t);
                cx.stb(cx.iadd(cx.sym("tmpbuf"), tv), cx.iadd(cx.c(48), q));
                cx.dvar(t, cx.iadd(tv, cx.c(1)));
                cx.dvar(av, cx.sdiv(a, cx.c(10)));
                cx.br(dcond);
                cx.at(ddone);
                let tv2 = cx.uvar(t);
                cx.dvar(d, cx.isub(tv2, cx.c(1)));
                cx.br(pcond);
                cx.at(pcond);
                let dv = cx.uvar(d);
                cx.brif(cx.icmp(IntCC::SignedLessThan, dv, cx.c(0)), pdone, pbody);
                cx.at(pbody);
                let b = cx.ldb(cx.iadd(cx.sym("tmpbuf"), dv));
                cx.call("rt_putc", &[b]);
                cx.dvar(d, cx.isub(dv, cx.c(1)));
                cx.br(pcond);
                cx.at(pdone);
                cx.ret();
            })?;

        // rt_print_scaled(n)  — DisplayNum: "{}.{:02}" of n/100, |n%100|
        let sig = self.sig_of("rt_print_scaled");
        self.build_fn("rt_print_scaled", Linkage::Local, &sig,
            &[], &[("rt_print_int", self.fids["rt_print_int"]), ("rt_putc", self.fids["rt_putc"])],
            &|cx: &mut Cx| {
                let n = cx.param(0);
                let r = cx.srem(n, cx.c(100));
                let intonly = cx.blk(); let decpart = cx.blk();
                cx.brif(cx.icmp(IntCC::Equal, r, cx.c(0)), intonly, decpart);
                cx.at(intonly);
                cx.call("rt_print_int", &[cx.sdiv(n, cx.c(100))]);
                cx.ret();
                cx.at(decpart);
                cx.call("rt_print_int", &[cx.sdiv(n, cx.c(100))]);
                cx.call("rt_putc", &[cx.c(46)]);
                let ar = cx.sel(cx.icmp(IntCC::SignedLessThan, r, cx.c(0)),
                                cx.isub(cx.c(0), r), r);
                let d1 = cx.sdiv(ar, cx.c(10));
                let d2 = cx.srem(ar, cx.c(10));
                cx.call("rt_putc", &[cx.iadd(cx.c(48), d1)]);
                cx.call("rt_putc", &[cx.iadd(cx.c(48), d2)]);
                cx.ret();
            })?;

        // rt_find(hay, haylen, needle, needlelen, start) -> i64 (-1 if absent)
        let sig = self.sig_of("rt_find");
        self.build_fn("rt_find", Linkage::Local, &sig, &[], &[],
            &|cx: &mut Cx| {
                let hay = cx.param(0); let hl = cx.param(1);
                let nd = cx.param(2); let nl = cx.param(3); let st = cx.param(4);
                let i = cx.var(); let j = cx.var();
                let retm1 = cx.blk(); let init = cx.blk();
                cx.brif(cx.icmp(IntCC::Equal, nl, cx.c(0)), retm1, init);
                cx.at(init);
                cx.dvar(i, st);
                let cond = cx.blk(); let scan = cx.blk();
                cx.br(cond);
                cx.at(cond);
                let iv = cx.uvar(i);
                let sum = cx.iadd(iv, nl);
                cx.brif(cx.icmp(IntCC::UnsignedLessThanOrEqual, sum, hl), scan, retm1);
                cx.at(scan);
                cx.dvar(j, cx.c(0));
                let scond = cx.blk(); let sbody = cx.blk();
                let smatch = cx.blk(); let smism = cx.blk(); let snext = cx.blk();
                cx.br(scond);
                cx.at(scond);
                let jv = cx.uvar(j);
                cx.brif(cx.icmp(IntCC::UnsignedLessThan, jv, nl), sbody, smatch);
                cx.at(sbody);
                let ah = cx.iadd(cx.iadd(hay, iv), jv);
                let an = cx.iadd(nd, jv);
                let b1 = cx.ldb(ah); let b2 = cx.ldb(an);
                cx.brif(cx.icmp(IntCC::Equal, b1, b2), snext, smism);
                cx.at(snext);
                cx.dvar(j, cx.iadd(jv, cx.c(1)));
                cx.br(scond);
                cx.at(smatch);
                cx.retn(iv);
                cx.at(smism);
                cx.dvar(i, cx.iadd(iv, cx.c(1)));
                cx.br(cond);
                cx.at(retm1);
                cx.retn(cx.c(-1));
            })?;

        // rt_str_cmp(a, alen, b, blen) -> i64 (-1/0/1): COBOL's compare,
        // the shorter side taken as padded with spaces. It stops at the
        // first difference, so a long field costs only what is compared.
        let sig = self.sig_of("rt_str_cmp");
        let collate = self.collate;
        self.build_fn("rt_str_cmp", Linkage::Local, &sig,
            &["space", "collate"], &[],
            &|cx: &mut Cx| {
                let a = cx.param(0); let al = cx.param(1);
                let b = cx.param(2); let bl = cx.param(3);
                let n = cx.sel(cx.icmp(IntCC::UnsignedLessThan, al, bl), bl, al);
                let i = cx.var(); cx.dvar(i, cx.c(0));
                let cond = cx.blk(); let body = cx.blk(); let nx = cx.blk();
                let diff = cx.blk(); let same = cx.blk();
                cx.br(cond);
                cx.at(cond);
                let iv = cx.uvar(i);
                cx.brif(cx.icmp(IntCC::UnsignedLessThan, iv, n), body, same);
                cx.at(body);
                // a byte past either side's end is a space
                let ina = cx.icmp(IntCC::UnsignedLessThan, iv, al);
                let inb = cx.icmp(IntCC::UnsignedLessThan, iv, bl);
                let pa = cx.sel(ina, cx.iadd(a, iv), cx.sym("space"));
                let pb = cx.sel(inb, cx.iadd(b, iv), cx.sym("space"));
                let x = cx.ldb(pa);
                let y = cx.ldb(pb);
                cx.brif(cx.icmp(IntCC::NotEqual, x, y), diff, nx);
                cx.at(nx);
                cx.dvar(i, cx.iadd(iv, cx.c(1)));
                cx.br(cond);
                cx.at(diff);
                // with a collating sequence the bytes compare by weight
                let (x, y) = if collate {
                    let t = cx.sym("collate");
                    (cx.ldb(cx.iadd(t, x)), cx.ldb(cx.iadd(t, y)))
                } else {
                    (x, y)
                };
                let r = cx.sel(cx.icmp(IntCC::UnsignedLessThan, x, y), cx.c(-1), cx.c(1));
                cx.retn(r);
                cx.at(same);
                cx.retn(cx.c(0));
            })?;

        // rt_err(msgptr, msglen, line): prints "runtime error: <msg> (line N)"
        let sig = self.sig_of("rt_err");
        self.build_fn("rt_err", Linkage::Local, &sig,
            &["errpre", "errmid", "errend", "errnum"],
            &[("rt_print_bytes", self.fids["rt_print_bytes"]),
              ("rt_flush", self.fids["rt_flush"]),
              ("exit", self.f_exit)],
            &|cx: &mut Cx| {
                let p = cx.param(0); let n = cx.param(1); let ln = cx.param(2);
                cx.call("rt_print_bytes", &[cx.sym("errpre"), cx.c(15)]);
                cx.call("rt_print_bytes", &[p, n]);
                cx.call("rt_print_bytes", &[cx.sym("errmid"), cx.c(7)]);
                // decimal digits of ln, least-significant first in errnum
                let v = cx.var(); let k = cx.var(); let j = cx.var();
                cx.dvar(v, ln);
                cx.dvar(k, cx.c(0));
                cx.dvar(j, cx.c(0));
                let zb = cx.blk(); let cc = cx.blk(); let cb = cx.blk();
                let cd = cx.blk();
                cx.brif(cx.icmp(IntCC::Equal, ln, cx.c(0)), zb, cc);
                cx.at(zb);
                cx.stb(cx.sym("errnum"), cx.c(48));
                cx.dvar(k, cx.c(1));
                cx.br(cd);
                cx.at(cc);
                cx.brif(cx.icmp(IntCC::SignedGreaterThan, cx.uvar(v), cx.c(0)), cb, cd);
                cx.at(cb);
                let q = cx.srem(cx.uvar(v), cx.c(10));
                cx.stb(cx.iadd(cx.sym("errnum"), cx.uvar(k)), cx.iadd(cx.c(48), q));
                cx.dvar(k, cx.iadd(cx.uvar(k), cx.c(1)));
                cx.dvar(v, cx.sdiv(cx.uvar(v), cx.c(10)));
                cx.br(cc);
                cx.at(cd);
                // print them back-to-front: errnum[k-1-j], j = 0..k
                let pc2 = cx.blk(); let pb = cx.blk(); let pe = cx.blk();
                cx.br(pc2);
                cx.at(pc2);
                cx.brif(cx.icmp(IntCC::SignedLessThan, cx.uvar(j), cx.uvar(k)), pb, pe);
                cx.at(pb);
                let idx = cx.isub(cx.isub(cx.uvar(k), cx.c(1)), cx.uvar(j));
                cx.call("rt_print_bytes", &[cx.iadd(cx.sym("errnum"), idx), cx.c(1)]);
                cx.dvar(j, cx.iadd(cx.uvar(j), cx.c(1)));
                cx.br(pc2);
                cx.at(pe);
                cx.call("rt_print_bytes", &[cx.sym("errend"), cx.c(2)]);
                cx.call("rt_flush", &[]);
                cx.call("exit", &[cx.c32(1)]);
                cx.ret();
            })?;
        Ok(())
    }
}

// ------------------------------------------------------------- helpers C
impl Nat {
    fn emit_helpers_c(&mut self) -> Res<()> {
        // rt_write_line(h, rec, len) -> i64 — a LINE SEQUENTIAL record: its
        // bytes without the trailing spaces, then a line feed. 1 if both
        // writes worked.
        let sig = self.sig_of("rt_write_line");
        self.build_fn("rt_write_line", Linkage::Local, &sig,
            &["written", "nl"],
            &[("writefile", self.f_writefile), ("rt_trim_len", self.fids["rt_trim_len"])],
            &|cx: &mut Cx| {
                let h = cx.param(0); let rec = cx.param(1); let len = cx.param(2);
                let n = cx.call("rt_trim_len", &[rec, len]).unwrap();
                let a = cx.call("writefile",
                    &[h, rec, cx.ireduce(I32, n), cx.sym("written"), cx.c(0)]);
                let b = cx.call("writefile",
                    &[h, cx.sym("nl"), cx.ireduce(I32, cx.c(1)), cx.sym("written"), cx.c(0)]);
                let ok = match (a, b) {
                    (Some(a), Some(b)) => cx.band(
                        cx.uext(cx.icmp(IntCC::NotEqual, a, cx.c32(0))),
                        cx.uext(cx.icmp(IntCC::NotEqual, b, cx.c32(0)))),
                    _ => cx.c(1),
                };
                cx.retn(ok);
            })?;
        // rt_write_var(h, rec, len, n) -> i64 — a RECORD VARYING record: n
        // (cut to 0..len) as 2 big-endian bytes and 2 zero bytes, then n
        // bytes of the record. 1 if both writes worked.
        let sig = self.sig_of("rt_write_var");
        self.build_fn("rt_write_var", Linkage::Local, &sig,
            &["written", "linebyte"],
            &[("writefile", self.f_writefile)],
            &|cx: &mut Cx| {
                let h = cx.param(0); let rec = cx.param(1); let len = cx.param(2);
                let n = cx.param(3);
                let n = cx.sel(cx.icmp(IntCC::SignedLessThan, n, cx.c(0)), cx.c(0), n);
                let n = cx.sel(cx.icmp(IntCC::SignedGreaterThan, n, len), len, n);
                let hb = cx.sym("linebyte");
                cx.stb(hb, cx.sdiv(n, cx.c(256)));
                cx.stb(cx.iadd(hb, cx.c(1)), cx.srem(n, cx.c(256)));
                cx.stb(cx.iadd(hb, cx.c(2)), cx.c(0));
                cx.stb(cx.iadd(hb, cx.c(3)), cx.c(0));
                let a = cx.call("writefile",
                    &[h, hb, cx.ireduce(I32, cx.c(4)), cx.sym("written"), cx.c(0)]);
                let b = cx.call("writefile",
                    &[h, rec, cx.ireduce(I32, n), cx.sym("written"), cx.c(0)]);
                let ok = match (a, b) {
                    (Some(a), Some(b)) => cx.band(
                        cx.uext(cx.icmp(IntCC::NotEqual, a, cx.c32(0))),
                        cx.uext(cx.icmp(IntCC::NotEqual, b, cx.c32(0)))),
                    _ => cx.c(1),
                };
                cx.retn(ok);
            })?;
        // rt_read_var(h, rec, len) -> i64 — the next RECORD VARYING record
        // into the record, cut to it or padded with spaces: its length, -1
        // at the end of the file, -2 when a read fails.
        let sig = self.sig_of("rt_read_var");
        self.build_fn("rt_read_var", Linkage::Local, &sig,
            &["nread", "linebyte"],
            &[("readfile", self.f_readfile), ("rt_pad", self.fids["rt_pad"])],
            &|cx: &mut Cx| {
                let h = cx.param(0); let rec = cx.param(1); let len = cx.param(2);
                let hb = cx.sym("linebyte");
                let failed = |cx: &mut Cx, v: Option<ir::Value>| match v {
                    Some(v) => cx.icmp(IntCC::Equal, v, cx.c32(0)),
                    None => cx.icmp(IntCC::Equal, cx.c(0), cx.c(1)),
                };
                cx.st(cx.sym("nread"), 0, cx.c(0));
                let r = cx.call("readfile", &[h, hb, cx.ireduce(I32, cx.c(4)), cx.sym("nread"), cx.c(0)]);
                let bad = failed(cx, r);
                let errb = cx.blk(); let c1 = cx.blk(); let eofb = cx.blk(); let body = cx.blk();
                cx.brif(bad, errb, c1);
                cx.at(c1);
                let got = cx.ld(cx.sym("nread"), 0);
                cx.brif(cx.icmp(IntCC::Equal, got, cx.c(0)), eofb, body);
                cx.at(eofb);
                cx.retn(cx.c(-1));
                cx.at(errb);
                cx.retn(cx.c(-2));
                cx.at(body);
                let n = cx.iadd(cx.imul(cx.ldb(hb), cx.c(256)), cx.ldb(cx.iadd(hb, cx.c(1))));
                let m = cx.sel(cx.icmp(IntCC::SignedGreaterThan, n, len), len, n);
                cx.st(cx.sym("nread"), 0, cx.c(0));
                let r = cx.call("readfile", &[h, rec, cx.ireduce(I32, m), cx.sym("nread"), cx.c(0)]);
                let bad = failed(cx, r);
                let c2 = cx.blk();
                cx.brif(bad, errb, c2);
                cx.at(c2);
                let got = cx.ld(cx.sym("nread"), 0);
                cx.call("rt_pad", &[cx.iadd(rec, got), cx.isub(len, got)]);
                // what a record holds past the item is skipped
                let k = cx.var(); cx.dvar(k, m);
                let top = cx.blk(); let one = cx.blk(); let done = cx.blk();
                cx.br(top);
                cx.at(top);
                cx.brif(cx.icmp(IntCC::SignedLessThan, cx.uvar(k), n), one, done);
                cx.at(one);
                cx.call("readfile", &[h, hb, cx.ireduce(I32, cx.c(1)), cx.sym("nread"), cx.c(0)]);
                cx.dvar(k, cx.iadd(cx.uvar(k), cx.c(1)));
                cx.br(top);
                cx.at(done);
                cx.retn(n);
            })?;
        // rt_read_line(h, rec, len) -> i64 — the next line of a LINE
        // SEQUENTIAL file into the record, cut to it or padded with spaces,
        // without its line feed (or a carriage return before that). The
        // bytes the line had (1 for an empty line), 0 at the end of the
        // file, -1 when the read fails.
        let sig = self.sig_of("rt_read_line");
        self.build_fn("rt_read_line", Linkage::Local, &sig,
            &["nread", "linebyte"],
            &[("readfile", self.f_readfile), ("rt_pad", self.fids["rt_pad"])],
            &|cx: &mut Cx| {
                let h = cx.param(0); let rec = cx.param(1); let len = cx.param(2);
                let k = cx.var(); cx.dvar(k, cx.c(0));     // bytes stored
                let tot = cx.var(); cx.dvar(tot, cx.c(0)); // bytes of the line
                let top = cx.blk(); let got = cx.blk(); let notnl = cx.blk();
                let keep = cx.blk(); let skip = cx.blk(); let end = cx.blk();
                let eofb = cx.blk(); let errb = cx.blk(); let fin = cx.blk();
                cx.br(top);
                cx.at(top);
                cx.st(cx.sym("nread"), 0, cx.c(0));
                let okv = cx.call("readfile",
                    &[h, cx.sym("linebyte"), cx.ireduce(I32, cx.c(1)), cx.sym("nread"), cx.c(0)]);
                let bad = match okv {
                    Some(v) => cx.icmp(IntCC::Equal, v, cx.c32(0)),
                    None => cx.icmp(IntCC::Equal, cx.c(0), cx.c(1)),
                };
                let cont = cx.blk();
                cx.brif(bad, errb, cont);
                cx.at(cont);
                let n = cx.ld(cx.sym("nread"), 0);
                cx.brif(cx.icmp(IntCC::Equal, n, cx.c(0)), end, got);
                cx.at(got);
                let b = cx.ldb(cx.sym("linebyte"));
                cx.brif(cx.icmp(IntCC::Equal, b, cx.c(10)), fin, notnl);
                cx.at(notnl);
                cx.dvar(tot, cx.iadd(cx.uvar(tot), cx.c(1)));
                let kv = cx.uvar(k);
                cx.brif(cx.icmp(IntCC::SignedLessThan, kv, len), keep, skip);
                cx.at(keep);
                cx.stb(cx.iadd(rec, kv), b);
                cx.dvar(k, cx.iadd(kv, cx.c(1)));
                cx.br(top);
                cx.at(skip);
                cx.br(top);
                // the end of the file: a last line with no line feed, or none
                cx.at(end);
                cx.brif(cx.icmp(IntCC::Equal, cx.uvar(tot), cx.c(0)), eofb, fin);
                cx.at(eofb);
                cx.retn(cx.c(0));
                cx.at(errb);
                cx.retn(cx.c(-1));
                cx.at(fin);
                // a carriage return before the line feed isn't data
                let kv = cx.uvar(k);
                let crb = cx.blk(); let padb = cx.blk();
                let has = cx.icmp(IntCC::SignedGreaterThan, kv, cx.c(0));
                let lastb = cx.blk();
                cx.brif(has, lastb, padb);
                cx.at(lastb);
                let last = cx.ldb(cx.iadd(rec, cx.isub(kv, cx.c(1))));
                cx.brif(cx.icmp(IntCC::Equal, last, cx.c(13)), crb, padb);
                cx.at(crb);
                cx.dvar(k, cx.isub(kv, cx.c(1)));
                cx.br(padb);
                cx.at(padb);
                let kv = cx.uvar(k);
                cx.call("rt_pad", &[cx.iadd(rec, kv), cx.isub(len, kv)]);
                let t = cx.uvar(tot);
                cx.retn(cx.sel(cx.icmp(IntCC::Equal, t, cx.c(0)), cx.c(1), t));
            })?;

        // rt_format_num(dst, n, dec, intd, cap) -> i64
        let sig = self.sig_of("rt_format_num");
        self.build_fn("rt_format_num", Linkage::Local, &sig,
            &["tmpbuf", "fmtbuf", "pow10"],
            &[("rt_copy", self.fids["rt_copy"]), ("rt_pad", self.fids["rt_pad"])],
            &|cx: &mut Cx| {
                let dst = cx.param(0); let v = cx.param(1);
                let dec = cx.param(2); let intd = cx.param(3); let cap = cx.param(4);
                let p = cx.var(); let t = cx.var(); let av = cx.var();
                let z = cx.var(); let d = cx.var(); let k = cx.var();
                cx.dvar(p, cx.c(0)); cx.dvar(t, cx.c(0));
                let neg = cx.icmp(IntCC::SignedLessThan, v, cx.c(0));
                let a = cx.sel(neg, cx.isub(cx.c(0), v), v);
                // n is at the field's `dec` places
                let dec = cx.sel(cx.icmp(IntCC::SignedLessThan, dec, cx.c(0)), cx.c(0),
                             cx.sel(cx.icmp(IntCC::SignedGreaterThan, dec, cx.c(18)),
                                    cx.c(18), dec));
                let pw = cx.ld(cx.iadd(cx.sym("pow10"), cx.imul(dec, cx.c(8))), 0);
                let ip = cx.sdiv(a, pw);
                let fp = cx.srem(a, pw);
                cx.dvar(av, ip);
                let putneg = cx.blk(); let putip = cx.blk();
                cx.brif(neg, putneg, putip);
                cx.at(putneg);
                cx.stb(cx.sym("fmtbuf"), cx.c(45));
                cx.dvar(p, cx.c(1));
                cx.br(putip);
                cx.at(putip);
                let ipzero = cx.blk(); let dcond = cx.blk(); let dbody = cx.blk(); let ddone = cx.blk();
                cx.brif(cx.icmp(IntCC::Equal, ip, cx.c(0)), ipzero, dcond);
                cx.at(ipzero);
                cx.stb(cx.sym("tmpbuf"), cx.c(48));
                cx.dvar(t, cx.c(1));
                cx.br(ddone);
                cx.at(dcond);
                let avv = cx.uvar(av);
                cx.brif(cx.icmp(IntCC::SignedGreaterThan, avv, cx.c(0)), dbody, ddone);
                cx.at(dbody);
                let q = cx.srem(avv, cx.c(10));
                let tv = cx.uvar(t);
                cx.stb(cx.iadd(cx.sym("tmpbuf"), tv), cx.iadd(cx.c(48), q));
                cx.dvar(t, cx.iadd(tv, cx.c(1)));
                cx.dvar(av, cx.sdiv(avv, cx.c(10)));
                cx.br(dcond);
                cx.at(ddone);
                let tv = cx.uvar(t);
                let zc = cx.sel(cx.icmp(IntCC::SignedLessThan, tv, intd),
                                cx.isub(intd, tv), cx.c(0));
                cx.dvar(z, cx.c(0));
                let zcond = cx.blk(); let zbody = cx.blk(); let zdig = cx.blk();
                cx.br(zcond);
                cx.at(zcond);
                let zv = cx.uvar(z);
                cx.brif(cx.icmp(IntCC::UnsignedLessThan, zv, zc), zbody, zdig);
                cx.at(zbody);
                let pv = cx.uvar(p);
                cx.stb(cx.iadd(cx.sym("fmtbuf"), pv), cx.c(48));
                cx.dvar(p, cx.iadd(pv, cx.c(1)));
                cx.dvar(z, cx.iadd(zv, cx.c(1)));
                cx.br(zcond);
                cx.at(zdig);
                let tv = cx.uvar(t);
                cx.dvar(d, cx.isub(tv, cx.c(1)));
                let dc2 = cx.blk(); let db2 = cx.blk(); let de2 = cx.blk();
                cx.br(dc2);
                cx.at(dc2);
                let dv = cx.uvar(d);
                cx.brif(cx.icmp(IntCC::SignedLessThan, dv, cx.c(0)), de2, db2);
                cx.at(db2);
                let ch = cx.ldb(cx.iadd(cx.sym("tmpbuf"), dv));
                let pv = cx.uvar(p);
                cx.stb(cx.iadd(cx.sym("fmtbuf"), pv), ch);
                cx.dvar(p, cx.iadd(pv, cx.c(1)));
                cx.dvar(d, cx.isub(dv, cx.c(1)));
                cx.br(dc2);
                cx.at(de2);
                let fin = cx.blk(); let putdot = cx.blk();
                cx.brif(cx.icmp(IntCC::Equal, dec, cx.c(0)), fin, putdot);
                cx.at(putdot);
                let pv = cx.uvar(p);
                cx.stb(cx.iadd(cx.sym("fmtbuf"), pv), cx.c(46));
                cx.dvar(p, cx.iadd(pv, cx.c(1)));
                cx.dvar(k, cx.isub(dec, cx.c(1)));
                let kcond = cx.blk(); let kbody = cx.blk();
                cx.br(kcond);
                cx.at(kcond);
                let kv = cx.uvar(k);
                cx.brif(cx.icmp(IntCC::SignedLessThan, kv, cx.c(0)), fin, kbody);
                cx.at(kbody);
                let pw = cx.ld(cx.iadd(cx.sym("pow10"), cx.imul(kv, cx.c(8))), 0);
                let q = cx.sdiv(fp, pw);
                let dgt = cx.srem(q, cx.c(10));
                let pv = cx.uvar(p);
                cx.stb(cx.iadd(cx.sym("fmtbuf"), pv), cx.iadd(cx.c(48), dgt));
                cx.dvar(p, cx.iadd(pv, cx.c(1)));
                cx.dvar(k, cx.isub(kv, cx.c(1)));
                cx.br(kcond);
                cx.at(fin);
                let pv = cx.uvar(p);
                let m = cx.sel(cx.icmp(IntCC::UnsignedLessThan, pv, cap), pv, cap);
                cx.call("rt_copy", &[dst, cx.sym("fmtbuf"), m]);
                let rem = cx.isub(cap, m);
                cx.call("rt_pad", &[cx.iadd(dst, m), rem]);
                cx.retn(m);
            })?;

        // rt_parse_num(ptr, len) -> i64
        let sig = self.sig_of("rt_parse_num");
        self.build_fn("rt_parse_num", Linkage::Local, &sig, &["pow10"], &[],
            &|cx: &mut Cx| {
                let p = cx.param(0); let n = cx.param(1);
                // the decimal places to read the number at, 0..=18
                let dec = cx.param(2);
                let dec = cx.sel(cx.icmp(IntCC::SignedLessThan, dec, cx.c(0)), cx.c(0),
                             cx.sel(cx.icmp(IntCC::SignedGreaterThan, dec, cx.c(18)),
                                    cx.c(18), dec));
                let i = cx.var(); let negv = cx.var();
                let ipv = cx.var(); let fpv = cx.var(); let cnt = cx.var();
                cx.dvar(i, cx.c(0)); cx.dvar(negv, cx.c(0));
                cx.dvar(ipv, cx.c(0)); cx.dvar(fpv, cx.c(0)); cx.dvar(cnt, cx.c(0));
                let tl = cx.blk(); let tlb = cx.blk(); let tln = cx.blk();
                let sign = cx.blk(); let il = cx.blk(); let ilb = cx.blk(); let ildig = cx.blk();
                let fracchk = cx.blk(); let fcload = cx.blk(); let fracinit = cx.blk();
                let fl = cx.blk(); let inbchk = cx.blk(); let loadchk = cx.blk(); let flb = cx.blk();
                let flp = cx.blk(); let flp2 = cx.blk(); let finish = cx.blk();
                cx.br(tl);
                cx.at(tl);
                let iv = cx.uvar(i);
                cx.brif(cx.icmp(IntCC::UnsignedLessThan, iv, n), tlb, sign);
                cx.at(tlb);
                let b = cx.ldb(cx.iadd(p, iv));
                cx.brif(cx.icmp(IntCC::Equal, b, cx.c(32)), tln, sign);
                cx.at(tln);
                cx.dvar(i, cx.iadd(iv, cx.c(1)));
                cx.br(tl);
                cx.at(sign);
                let iv = cx.uvar(i);
                let inb = cx.icmp(IntCC::UnsignedLessThan, iv, n);
                let addr = cx.sel(inb, cx.iadd(p, iv), p);
                let b = cx.ldb(addr);
                let isminus = cx.icmp(IntCC::Equal, b, cx.c(45));
                cx.dvar(negv, cx.sel(isminus, cx.c(1), cx.c(0)));
                let isplus = cx.icmp(IntCC::Equal, b, cx.c(43));
                let adv = cx.sel(isminus, cx.iadd(iv, cx.c(1)),
                             cx.sel(isplus, cx.iadd(iv, cx.c(1)), iv));
                cx.dvar(i, adv);
                cx.br(il);
                cx.at(il);
                let iv = cx.uvar(i);
                cx.brif(cx.icmp(IntCC::UnsignedLessThan, iv, n), ilb, fracchk);
                cx.at(ilb);
                let b = cx.ldb(cx.iadd(p, iv));
                let sub = cx.isub(b, cx.c(48));
                let dig = cx.icmp(IntCC::UnsignedLessThanOrEqual, sub, cx.c(9));
                cx.brif(dig, ildig, fracchk);
                cx.at(ildig);
                let dgt = cx.isub(b, cx.c(48));
                let cur = cx.uvar(ipv);
                cx.dvar(ipv, cx.iadd(cx.imul(cur, cx.c(10)), dgt));
                cx.dvar(i, cx.iadd(iv, cx.c(1)));
                cx.br(il);
                cx.at(fracchk);
                let iv = cx.uvar(i);
                let inb = cx.icmp(IntCC::UnsignedLessThan, iv, n);
                cx.brif(inb, fcload, finish);
                cx.at(fcload);
                let b = cx.ldb(cx.iadd(p, iv));
                let isdot = cx.icmp(IntCC::Equal, b, cx.c(46));
                cx.brif(isdot, fracinit, finish);
                cx.at(fracinit);
                cx.dvar(i, cx.iadd(iv, cx.c(1)));
                cx.br(fl);
                cx.at(fl);
                let cv = cx.uvar(cnt);
                let notlt2 = cx.icmp(IntCC::SignedGreaterThanOrEqual, cv, dec);
                cx.brif(notlt2, flp, inbchk);
                cx.at(inbchk);
                let iv = cx.uvar(i);
                let inb = cx.icmp(IntCC::UnsignedLessThan, iv, n);
                cx.brif(inb, loadchk, flp);
                cx.at(loadchk);
                let b = cx.ldb(cx.iadd(p, cx.uvar(i)));
                let sub = cx.isub(b, cx.c(48));
                let dig = cx.icmp(IntCC::UnsignedLessThanOrEqual, sub, cx.c(9));
                cx.brif(dig, flb, flp);
                cx.at(flb);
                let iv = cx.uvar(i); let cv = cx.uvar(cnt);
                let dgt = cx.isub(b, cx.c(48));
                let fp0 = cx.uvar(fpv);
                cx.dvar(fpv, cx.iadd(cx.imul(fp0, cx.c(10)), dgt));
                cx.dvar(cnt, cx.iadd(cv, cx.c(1)));
                cx.dvar(i, cx.iadd(iv, cx.c(1)));
                cx.br(fl);
                cx.at(flp);
                let cv = cx.uvar(cnt);
                cx.brif(cx.icmp(IntCC::SignedLessThan, cv, dec), flp2, finish);
                cx.at(flp2);
                let fp0 = cx.uvar(fpv);
                cx.dvar(fpv, cx.imul(fp0, cx.c(10)));
                cx.dvar(cnt, cx.iadd(cv, cx.c(1)));
                cx.br(flp);
                cx.at(finish);
                // a trailing sign after the digits and any spaces
                // ("12.50 -", as NUMVAL takes it)
                let ts = cx.blk(); let tsb = cx.blk(); let tsn = cx.blk();
                let tsg = cx.blk(); let tsm = cx.blk(); let tdone = cx.blk();
                cx.br(ts);
                cx.at(ts);
                let iv = cx.uvar(i);
                cx.brif(cx.icmp(IntCC::UnsignedLessThan, iv, n), tsb, tdone);
                cx.at(tsb);
                let b = cx.ldb(cx.iadd(p, iv));
                cx.brif(cx.icmp(IntCC::Equal, b, cx.c(32)), tsn, tsg);
                cx.at(tsn);
                cx.dvar(i, cx.iadd(iv, cx.c(1)));
                cx.br(ts);
                cx.at(tsg);
                cx.brif(cx.icmp(IntCC::Equal, b, cx.c(45)), tsm, tdone);
                cx.at(tsm);
                cx.dvar(negv, cx.c(1));
                cx.br(tdone);
                cx.at(tdone);
                let ip0 = cx.uvar(ipv); let fp0 = cx.uvar(fpv);
                let pw = cx.ld(cx.iadd(cx.sym("pow10"), cx.imul(dec, cx.c(8))), 0);
                let val = cx.iadd(cx.imul(ip0, pw), fp0);
                let nv = cx.uvar(negv);
                let r = cx.sel(cx.icmp(IntCC::Equal, nv, cx.c(1)), cx.isub(cx.c(0), val), val);
                cx.retn(r);
            })?;

        // rt_cat_part(dst, dstlen, off, src, slen, dk, dp, dlen) -> i64
        let sig = self.sig_of("rt_cat_part");
        self.build_fn("rt_cat_part", Linkage::Local, &sig,
            &["space"],
            &[("rt_find", self.fids["rt_find"]), ("rt_copy", self.fids["rt_copy"])],
            &|cx: &mut Cx| {
                let dst = cx.param(0); let dstlen = cx.param(1); let off = cx.param(2);
                let src = cx.param(3); let slen = cx.param(4);
                let dk = cx.param(5); let dp = cx.param(6); let dlen = cx.param(7);
                let ce = cx.var();
                let pk = cx.var();
                let size = cx.blk(); let nonsize = cx.blk();
                let spc = cx.blk(); let lit = cx.blk(); let found = cx.blk(); let copy = cx.blk();
                cx.brif(cx.icmp(IntCC::Equal, dk, cx.c(0)), size, nonsize);
                cx.at(size);
                cx.dvar(ce, slen);
                cx.br(copy);
                cx.at(nonsize);
                cx.brif(cx.icmp(IntCC::Equal, dk, cx.c(1)), spc, lit);
                cx.at(spc);
                let sptr = cx.sym("space"); // address of the space byte, not its value
                let pos = cx.call("rt_find", &[src, slen, sptr, cx.c(1), cx.c(0)]).unwrap();
                cx.dvar(pk, pos);
                cx.br(found);
                cx.at(lit);
                let pos = cx.call("rt_find", &[src, slen, dp, dlen, cx.c(0)]).unwrap();
                cx.dvar(pk, pos);
                cx.br(found);
                cx.at(found);
                let pv = cx.uvar(pk);
                cx.dvar(ce, cx.sel(cx.icmp(IntCC::Equal, pv, cx.c(-1)), slen, pv));
                cx.br(copy);
                cx.at(copy);
                let cev = cx.uvar(ce);
                let room = cx.isub(dstlen, off);
                let m = cx.sel(cx.icmp(IntCC::UnsignedLessThan, room, cev), room, cev);
                cx.call("rt_copy", &[cx.iadd(dst, off), src, m]);
                cx.retn(cx.iadd(off, m));
            })?;

        // rt_bind_copy(block, mode) — CALL argument copy engine.
        // `block` points at a site block: [count i64] followed by count
        // 32-byte entries (src_off, dst_off, len, flags); flags bit0 =
        // byte-string copy, bit1 = writeback. mode 0 = copy-in (every
        // bind, src -> dst); mode 1 = copy-back (writeback binds only,
        // dst -> src). Offsets are relative to the `vars` global.
        let sig = self.sig_of("rt_bind_copy");
        self.build_fn("rt_bind_copy", Linkage::Local, &sig,
            &["vars"],
            &[("rt_copy", self.fids["rt_copy"]), ("rt_pad", self.fids["rt_pad"])],
            &|cx: &mut Cx| {
                let block = cx.param(0);
                let mode = cx.param(1);
                let count = cx.ld(block, 0);
                let i = cx.var(); cx.dvar(i, cx.c(0));
                let outer = cx.blk(); let cont = cx.blk();
                let done = cx.blk(); let next = cx.blk();
                cx.br(outer);
                cx.at(outer);
                let iv = cx.uvar(i);
                cx.brif(cx.icmp(IntCC::SignedLessThan, iv, count), cont, done);
                cx.at(cont);
                let e = cx.iadd(cx.iadd(block, cx.c(8)),
                                cx.imul(cx.uvar(i), cx.c(32)));
                // the table holds offsets into __vars
                let src = cx.iadd(cx.sym("vars"), cx.ld(e, 0));
                let dst = cx.iadd(cx.sym("vars"), cx.ld(e, 8));
                let len = cx.ld(e, 16);
                let flags = cx.ld(e, 24);
                let mode1 = cx.icmp(IntCC::Equal, mode, cx.c(1));
                let from = cx.sel(mode1, dst, src);
                let to = cx.sel(mode1, src, dst);
                let pad_in = cx.band(cx.ushr(flags, cx.c(8)), cx.c(0xFF_FFFF));
                let pad_back = cx.band(cx.ushr(flags, cx.c(32)), cx.c(0xFF_FFFF));
                let pad = cx.sel(mode1, pad_back, pad_in);
                let wb = cx.icmp(IntCC::NotEqual,
                                 cx.band(flags, cx.c(2)), cx.c(0));
                let act = cx.bor(cx.icmp(IntCC::Equal, mode, cx.c(0)), wb);
                let actb = cx.blk(); let numb = cx.blk();
                cx.brif(act, actb, next);
                cx.at(actb);
                let isb = cx.icmp(IntCC::NotEqual,
                                  cx.band(flags, cx.c(1)), cx.c(0));
                let bytesb = cx.blk();
                cx.brif(isb, bytesb, numb);
                cx.at(bytesb);
                cx.call("rt_copy", &[to, from, len]);
                // a longer receiving field is space-filled past the copy
                cx.call("rt_pad", &[cx.iadd(to, len), pad]);
                cx.br(next);
                cx.at(numb);
                let v = cx.ld(from, 0);
                cx.st(to, 0, v);
                cx.br(next);
                cx.at(next);
                cx.dvar(i, cx.iadd(cx.uvar(i), cx.c(1)));
                cx.br(outer);
                cx.at(done);
                cx.ret();
            })?;
        Ok(())
    }
}


// ============================================================ module setup
impl Nat {
    fn new(comp: &Compiled) -> Res<Nat> {
        // ---- data layout: the VM's ----
        let vars: Vec<VarSlot> = comp.vars.iter().map(|d| VarSlot {
            off: d.off as u32,
            len: d.size,
            alnum: d.alnum,
            dec: d.dec_digits,
            int: d.int_digits,
            signed: d.signed,
            sext: d.signed || d.kept,
            kept: d.kept,
            usage: d.usage,
        }).collect();
        let mut strs = Vec::new();
        let mut strs_bytes: Vec<u8> = Vec::new();
        for (si, s) in comp.strs.iter().enumerate() {
            // hex-literal entries pool their true raw bytes
            let raw = comp.hexstrs.get(&si).cloned()
                .unwrap_or_else(|| s.as_bytes().to_vec());
            strs.push((strs_bytes.len() as u32, raw.len()));
            strs_bytes.extend_from_slice(&raw);
            strs_bytes.push(0); // NUL-terminate: C APIs (CreateFileA) need it
        }
        let mut pow10: Vec<u8> = Vec::new();
        for i in 0..19 { pow10.extend_from_slice(&10i64.pow(i as u32).to_le_bytes()); }

        // ---- module ----
        let isa = isa::lookup(Triple::host())
            .map_err(|e| format!("isa lookup: {}", e))?
            .finish(settings::Flags::new({
                use settings::Configurable;
                let mut b = settings::builder();
                b.set("opt_level", "speed").expect("opt_level");
                b
            }))
            .map_err(|e| format!("isa finish: {}", e))?;
        let mut module = ObjectModule::new(
            ObjectBuilder::new(isa, "ferrobol", default_libcall_names())
                .map_err(|e| format!("object module: {}", e))?);
        let ptrty = module.target_config().pointer_type();

        // ---- kernel32 imports (Windows) or local shims of them (Linux) ----
        let k32link = if LINUX { Linkage::Local } else { Linkage::Import };
        let mut s = Signature::new(isa::CallConv::WindowsFastcall);
        s.call_conv = isa::CallConv::WindowsFastcall;
        s.params.push(AbiParam::new(I32));
        s.returns.push(AbiParam::new(I64));
        let f_getsh = module.declare_function("GetStdHandle",
                        k32link, &s).map_err(merr)?;
        let mut s = Signature::new(isa::CallConv::WindowsFastcall);
        s.call_conv = isa::CallConv::WindowsFastcall;
        for t in [I64, I64, I32, I64, I64] { s.params.push(AbiParam::new(t)); }
        s.returns.push(AbiParam::new(I32));
        let f_writefile = module.declare_function("WriteFile",
                        k32link, &s).map_err(merr)?;
        // CreateFileA(name, access, share, sec, disp, flags, template) -> HANDLE
        let mut s = Signature::new(isa::CallConv::WindowsFastcall);
        s.call_conv = isa::CallConv::WindowsFastcall;
        for t in [I64, I32, I32, I64, I32, I32, I64] { s.params.push(AbiParam::new(t)); }
        s.returns.push(AbiParam::new(I64));
        let f_createfile = module.declare_function("CreateFileA",
                        k32link, &s).map_err(merr)?;
        // ReadFile(h, buf, n, &read, overlapped) -> BOOL
        let mut s = Signature::new(isa::CallConv::WindowsFastcall);
        s.call_conv = isa::CallConv::WindowsFastcall;
        for t in [I64, I64, I32, I64, I64] { s.params.push(AbiParam::new(t)); }
        s.returns.push(AbiParam::new(I32));
        let f_readfile = module.declare_function("ReadFile",
                        k32link, &s).map_err(merr)?;
        // CloseHandle(h) -> BOOL
        let mut s = Signature::new(isa::CallConv::WindowsFastcall);
        s.call_conv = isa::CallConv::WindowsFastcall;
        s.params.push(AbiParam::new(I64));
        s.returns.push(AbiParam::new(I32));
        let f_closehandle = module.declare_function("CloseHandle",
                        k32link, &s).map_err(merr)?;
        let mut s = Signature::new(isa::CallConv::WindowsFastcall);
        s.call_conv = isa::CallConv::WindowsFastcall;
        s.params.push(AbiParam::new(I32));
        let f_exit = module.declare_function("ExitProcess",
                        k32link, &s).map_err(merr)?;

        let libc = if LINUX {
            // every C function is imported as taking and returning 64-bit
            // integers, so a COBOL CALL of the same name shares the import
            let mut imp = |name: &str, nargs: usize| {
                let mut s = Signature::new(isa::CallConv::SystemV);
                for _ in 0..nargs { s.params.push(AbiParam::new(I64)); }
                s.returns.push(AbiParam::new(I64));
                module.declare_function(name, Linkage::Import, &s).map_err(merr)
            };
            Some(Libc {
                write: imp("write", 3)?,
                read: imp("read", 3)?,
                open: imp("open", 3)?,
                creat: imp("creat", 2)?,
                close: imp("close", 1)?,
                exit: imp("exit", 1)?,
            })
        } else {
            None
        };

        Ok(Nat { module, ptrty, vars, strs,
                 d: HashMap::new(), fids: HashMap::new(),
                 f_writefile, f_createfile, f_readfile, f_closehandle,
                 f_getsh, f_exit, libc, cfuns: Default::default(),
                 sites: Vec::new(), collate: comp.collate.is_some() })
    }

    fn def_data(&mut self, name: &'static str, linkage: Linkage,
                writable: bool, bytes: Vec<u8>) -> Res<()> {
        let mut dd = DataDescription::new();
        dd.define(bytes.into_boxed_slice());
        let id = self.module.declare_data(name, linkage, writable, false)
            .map_err(merr)?;
        self.module.define_data(id, &dd).map_err(merr)?;
        self.d.insert(name, id);
        Ok(())
    }

    fn def_zeroinit(&mut self, name: &'static str, bytes: usize) -> Res<()> {
        let mut dd = DataDescription::new();
        dd.define_zeroinit(bytes);
        let id = self.module.declare_data(name, Linkage::Local, true, false)
            .map_err(merr)?;
        self.module.define_data(id, &dd).map_err(merr)?;
        self.d.insert(name, id);
        Ok(())
    }

    fn declare_all(&mut self, comp: &Compiled) -> Res<()> {
        // ---- data objects ----
        // __vars starts as the VM's initial storage: every item's default,
        // then the VALUE clauses, in each item's own USAGE.
        let mut vars_bytes = crate::vm::init_mem(comp);
        // keep a little slack past the last item so a 16-byte vector load
        // of a short item never reads past the object
        vars_bytes.resize(vars_bytes.len() + 16, 0);
        self.def_data("vars", Linkage::Local, true, vars_bytes)?;
        let mut strs_bytes: Vec<u8> = Vec::new();
        for (si, s) in comp.strs.iter().enumerate() {
            let raw = comp.hexstrs.get(&si).cloned()
                .unwrap_or_else(|| s.as_bytes().to_vec());
            strs_bytes.extend_from_slice(&raw);
            strs_bytes.push(0); // keep in sync with the offset table above
        }
        self.def_data("strs", Linkage::Local, false, strs_bytes)?;
        self.def_zeroinit("outbuf", 65536)?;
        self.def_zeroinit("outpos", 8)?;
        self.def_zeroinit("outh", 8)?;
        self.def_zeroinit("written", 8)?;
        self.def_zeroinit("files", 8 * 16)?; // open file handles, by FD slot
        self.def_zeroinit("nread", 8)?;      // ReadFile bytes-read scratch
        self.def_zeroinit("linebyte", 8)?;   // rt_read_line's byte
        self.def_data("nl", Linkage::Local, false, vec![10])?;
        self.def_zeroinit("scratch", 65536)?;
        self.def_zeroinit("tmpbuf", 256)?;
        self.def_zeroinit("fmtbuf", 512)?;
        self.def_zeroinit("callstack", 24 * 8192)?;
        self.def_zeroinit("sp", 8)?;
        let mut pow10: Vec<u8> = Vec::new();
        for i in 0..19 { pow10.extend_from_slice(&10i64.pow(i as u32).to_le_bytes()); }
        self.def_data("pow10", Linkage::Local, false, pow10)?;
        self.def_data("space", Linkage::Local, false, vec![32])?;
        let coll = comp.collate.clone().unwrap_or_else(|| (0..=255u8).collect());
        self.def_data("collate", Linkage::Local, false, coll)?;
        self.def_zeroinit("errmsg", 128)?;
        // rt_err diagnostics: "runtime error: <msg> (line N)"
        self.def_data("errpre", Linkage::Local, false, b"runtime error: ".to_vec())?;
        self.def_data("errmid", Linkage::Local, false, b" (line ".to_vec())?;
        self.def_data("errend", Linkage::Local, false, b")\n".to_vec())?;
        self.def_zeroinit("errnum", 24)?;
        // ---- CALL bind tables ----
        // One site block per CallUnit instruction, in instruction order:
        //   [count i64] then count x 32-byte entries
        //   (src_off i64, dst_off i64, len i64, flags i64)
        // flags: bit0 = byte-string copy (else 8-byte numeric), bit1 =
        // writeback (BY REFERENCE); bits 8..31 = spaces to pad the callee
        // field with after a copy-in (its length past `len`), bits 32..55 =
        // the same for the caller field on copy-back (as VM::convert pads).
        // Byte offsets are resolved here against the final __vars layout;
        // rt_bind_copy adds the __vars base.
        let mut cb_bytes: Vec<u8> = Vec::new();
        for ins in &comp.ins {
            if let Ins::CallUnit { binds, .. } = ins {
                cb_bytes.extend_from_slice(&(binds.len() as i64).to_le_bytes());
                for b in binds {
                    let (ss, ds) = (&self.vars[b.src], &self.vars[b.dst]);
                    cb_bytes.extend_from_slice(&(ss.off as i64).to_le_bytes());
                    cb_bytes.extend_from_slice(&(ds.off as i64).to_le_bytes());
                    // numeric binds copy their bytes too
                    let len = if b.bytes { b.len } else { ss.len as i64 };
                    cb_bytes.extend_from_slice(&len.to_le_bytes());
                    let mut flags: i64 = 1 | if b.writeback { 2 } else { 0 };
                    if b.bytes {
                        let pad_in = (ds.len as i64 - b.len).clamp(0, 0xFF_FFFF);
                        let pad_back = (ss.len as i64 - b.len).clamp(0, 0xFF_FFFF);
                        flags |= pad_in << 8;
                        flags |= pad_back << 32;
                    }
                    cb_bytes.extend_from_slice(&flags.to_le_bytes());
                }
            }
        }
        self.def_data("callbinds", Linkage::Local, false, cb_bytes)?;

        // ---- runtime helpers ----
        for (name, _, _) in HELPERS {
            let sig = self.sig_of(name);
            let fid = self.module.declare_function(name, Linkage::Local, &sig)
                .map_err(merr)?;
            self.fids.insert(name.to_string(), fid);
        }

        // ---- string-operation sites ----
        for (i, ins) in comp.ins.iter().enumerate() {
            let is_site = matches!(ins,
                Ins::StrCat { .. } | Ins::StrSplit { .. } |
                Ins::InspectCount { .. } | Ins::InspectReplace { .. });
            if is_site {
                let k = self.sites.len();
                let name = format!("__site_{}", k);
                let sig = Signature::new(isa::CallConv::WindowsFastcall);
                let fid = self.module.declare_function(&name, Linkage::Local, &sig)
                    .map_err(merr)?;
                self.fids.insert(name.clone(), fid);
                self.sites.push((i, fid));
            }
        }

        // ---- C functions the program CALLs (Linux) ----
        for ins in &comp.ins {
            if let Ins::CCall { name, nargs, .. } = ins {
                let cname = comp.strs[*name].clone();
                if self.cfuns.contains_key(&cname) {
                    continue;
                }
                let mut s = Signature::new(isa::CallConv::SystemV);
                for _ in 0..*nargs { s.params.push(AbiParam::new(I64)); }
                s.returns.push(AbiParam::new(I64));
                // the same name again (the OS shims import write, read,
                // open, creat, close and exit) must take as many arguments
                let fid = self.module.declare_function(&cname, Linkage::Import, &s)
                    .map_err(|_| format!("CALL '{}' with {} argument(s) doesn't match the C library \
                                          function the native backend already uses", cname, nargs))?;
                self.cfuns.insert(cname, fid);
            }
        }

        // ---- entry point ----
        let mut s = Signature::new(isa::CallConv::WindowsFastcall);
        s.returns.push(AbiParam::new(I64));
        let fid = self.module.declare_function("cobol_main",
                        Linkage::Export, &s).map_err(merr)?;
        self.fids.insert("cobol_main".to_string(), fid);
        Ok(())
    }
}


// ------------------------------------------------------- Linux OS shims
impl Nat {
    /// On Linux, define the six kernel32 entry points the generated code
    /// calls as local functions over the C library, and a `main` that
    /// runs cobol_main. On Windows they are real kernel32 imports.
    fn emit_linux_shims(&mut self) -> Res<()> {
        let Some(c) = self.libc else { return Ok(()) };
        let fast = |params: &[ir::Type], ret: Option<ir::Type>| {
            let mut s = Signature::new(isa::CallConv::WindowsFastcall);
            for p in params { s.params.push(AbiParam::new(*p)); }
            if let Some(r) = ret { s.returns.push(AbiParam::new(r)); }
            s
        };
        for (n, id) in [("GetStdHandle", self.f_getsh), ("WriteFile", self.f_writefile),
                        ("CreateFileA", self.f_createfile), ("ReadFile", self.f_readfile),
                        ("CloseHandle", self.f_closehandle), ("ExitProcess", self.f_exit)] {
            self.fids.insert(n.to_string(), id);
        }
        // GetStdHandle(-10/-11/-12) -> fd 0/1/2
        self.build_fn("GetStdHandle", Linkage::Local, &fast(&[I32], Some(I64)), &[], &[],
            &|cx: &mut Cx| {
                let n = cx.sext(cx.param(0));
                cx.retn(cx.isub(cx.c(-10), n));
            })?;
        // WriteFile(h, buf, n, &written, overlapped) -> BOOL
        self.build_fn("WriteFile", Linkage::Local, &fast(&[I64, I64, I32, I64, I64], Some(I32)),
            &[], &[("write", c.write)],
            &|cx: &mut Cx| {
                let r = cx.call("write", &[cx.param(0), cx.param(1), cx.uext(cx.param(2))]).unwrap();
                let done = cx.blk(); let put = cx.blk();
                cx.brif(cx.icmp(IntCC::Equal, cx.param(3), cx.c(0)), done, put);
                cx.at(put);
                cx.st32(cx.param(3), cx.ireduce(I32, r));
                cx.br(done);
                cx.at(done);
                let ok = cx.icmp(IntCC::SignedGreaterThanOrEqual, r, cx.c(0));
                cx.retn(cx.uext32(ok));
            })?;
        // CreateFileA(name, access, share, sec, disposition, flags, template)
        // -> fd, or -1 (INVALID_HANDLE_VALUE). GENERIC_WRITE creates or
        // truncates the file; FILE_APPEND_DATA opens it to append, creating
        // it if missing; anything else opens it to read.
        self.build_fn("CreateFileA", Linkage::Local,
            &fast(&[I64, I32, I32, I64, I32, I32, I64], Some(I64)),
            &[], &[("open", c.open), ("creat", c.creat)],
            &|cx: &mut Cx| {
                let wr = cx.blk(); let rd = cx.blk();
                let ap = cx.blk(); let rd0 = cx.blk();
                let access = cx.uext(cx.param(1));
                cx.brif(cx.icmp(IntCC::NotEqual, cx.band(access, cx.c(0x4000_0000)), cx.c(0)), wr, rd0);
                cx.at(wr);
                let fd = cx.call("creat", &[cx.param(0), cx.c(0o644)]).unwrap();
                cx.retn(cx.sext(cx.ireduce(I32, fd)));
                cx.at(rd0);
                cx.brif(cx.icmp(IntCC::NotEqual, cx.band(access, cx.c(4)), cx.c(0)), ap, rd);
                cx.at(ap);
                // O_WRONLY | O_CREAT | O_APPEND
                let fd = cx.call("open", &[cx.param(0), cx.c(0o2101), cx.c(0o644)]).unwrap();
                cx.retn(cx.sext(cx.ireduce(I32, fd)));
                cx.at(rd);
                let fd = cx.call("open", &[cx.param(0), cx.c(0), cx.c(0)]).unwrap();
                cx.retn(cx.sext(cx.ireduce(I32, fd)));
            })?;
        // ReadFile(h, buf, n, &read, overlapped) -> BOOL
        self.build_fn("ReadFile", Linkage::Local, &fast(&[I64, I64, I32, I64, I64], Some(I32)),
            &[], &[("read", c.read)],
            &|cx: &mut Cx| {
                let r = cx.call("read", &[cx.param(0), cx.param(1), cx.uext(cx.param(2))]).unwrap();
                let ok = cx.icmp(IntCC::SignedGreaterThanOrEqual, r, cx.c(0));
                let n = cx.sel(ok, r, cx.c(0));
                let done = cx.blk(); let put = cx.blk();
                cx.brif(cx.icmp(IntCC::Equal, cx.param(3), cx.c(0)), done, put);
                cx.at(put);
                cx.st32(cx.param(3), cx.ireduce(I32, n));
                cx.br(done);
                cx.at(done);
                cx.retn(cx.uext32(ok));
            })?;
        // CloseHandle(h) -> BOOL
        self.build_fn("CloseHandle", Linkage::Local, &fast(&[I64], Some(I32)),
            &[], &[("close", c.close)],
            &|cx: &mut Cx| {
                let r = cx.call("close", &[cx.param(0)]).unwrap();
                cx.retn(cx.uext32(cx.icmp(IntCC::Equal, cx.sext(cx.ireduce(I32, r)), cx.c(0))));
            })?;
        // ExitProcess(code)
        self.build_fn("ExitProcess", Linkage::Local, &fast(&[I32], None),
            &[], &[("exit", c.exit)],
            &|cx: &mut Cx| {
                cx.call("exit", &[cx.sext(cx.param(0))]);
                cx.ret();
            })?;
        // int main(void) { return cobol_main(); }
        let mut ms = Signature::new(isa::CallConv::SystemV);
        ms.returns.push(AbiParam::new(I32));
        let mid = self.module.declare_function("main", Linkage::Export, &ms).map_err(merr)?;
        self.fids.insert("main".to_string(), mid);
        let cm = self.fids["cobol_main"];
        self.build_fn("main", Linkage::Export, &ms, &[], &[("cobol_main", cm)],
            &|cx: &mut Cx| {
                let r = cx.call("cobol_main", &[]).unwrap();
                cx.retn(cx.ireduce(I32, r));
            })?;
        Ok(())
    }
}

// ============================================================ build + link
/// Compile `comp` to a standalone .exe. Returns the object bytes too so the
/// caller can keep them for debugging.
pub fn build_native_exe(comp: &Compiled, obj_path: &Path, exe_path: &Path) -> Res<()> {
    if let Some(why) = &comp.native_blocker {
        return Err(format!("{}; run the program on the VM", why));
    }
    let mut nat = Nat::new(comp)?;
    nat.declare_all(comp)?;
    nat.emit_helpers_a()?;
    nat.emit_helpers_b()?;
    nat.emit_helpers_c()?;
    nat.emit_sites(comp)?;
    nat.emit_main(comp)?;
    nat.emit_linux_shims()?;
    let product = nat.module.finish();
    let bytes = product.emit().map_err(|e| format!("object emit: {}", e))?;
    std::fs::write(obj_path, &bytes)
        .map_err(|e| format!("write {}: {}", obj_path.display(), e))?;
    link_exe(obj_path, exe_path)
}

/// Link the COFF object into a standalone PE executable using rust-lld
/// (shipped with the Rust GNU toolchain) and the self-contained kernel32
/// import library. No MSVC or MinGW installation required.
fn link_exe(obj_path: &Path, exe_path: &Path) -> Res<()> {
    let output = if LINUX {
        // the system C compiler links against the C library; the object's
        // data references are absolute, so no PIE
        let cc = std::env::var("CC").unwrap_or_else(|_| "cc".into());
        Command::new(&cc)
            .arg("-no-pie")
            .arg(obj_path)
            .arg("-o")
            .arg(exe_path)
            .output()
            .map_err(|e| format!("spawn {}: {}", cc, e))?
    } else {
        let (lld, k32) = find_toolchain()?;
        Command::new(&lld)
            .arg("/NOLOGO")
            .arg("/SUBSYSTEM:CONSOLE")
            .arg("/ENTRY:cobol_main")
            .arg(obj_path)
            .arg(&k32)
            .arg(format!("/OUT:{}", exe_path.display()))
            .output()
            .map_err(|e| format!("spawn {}: {}", lld.display(), e))?
    };
    if !output.status.success() {
        let mut msg = String::from_utf8_lossy(&output.stderr).to_string();
        if msg.trim().is_empty() {
            msg = String::from_utf8_lossy(&output.stdout).to_string();
        }
        return Err(format!("link failed: {}", msg.trim()));
    }
    Ok(())
}

/// Locate rust-lld.exe and the self-contained libkernel32.a inside the
/// installed Rust GNU toolchain.
fn find_toolchain() -> Res<(PathBuf, PathBuf)> {
    let rustup_home = std::env::var("RUSTUP_HOME").unwrap_or_else(|_| {
        let home = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".into());
        format!("{}/.rustup", home.replace('\\', "/"))
    });
    let tc_root = Path::new(&rustup_home).join("toolchains");
    let entries = std::fs::read_dir(&tc_root)
        .map_err(|e| format!("cannot read {}: {}", tc_root.display(), e))?;
    let mut first_err = None;
    for e in entries.flatten() {
        let tc = e.path();
        let lld = tc.join("lib/rustlib/x86_64-pc-windows-gnu/bin/gcc-ld/lld-link.exe");
        let k32 = tc.join("lib/rustlib/x86_64-pc-windows-gnu/lib/self-contained/libkernel32.a");
        if lld.exists() && k32.exists() {
            return Ok((lld, k32));
        }
        if lld.exists() {
            first_err.get_or_insert(format!("missing libkernel32.a in {}", tc.display()));
        }
    }
    Err(first_err.unwrap_or_else(|| {
        "no Rust GNU toolchain with rust-lld found (looked under RUSTUP_HOME/toolchains)".into()
    }))
}


// ============================================================ string sites

/// Resolve a StrSrc to (address, length-as-Value). Numeric vars are
/// formatted into __tmpbuf (matching the VM's src_chars).
/// Append `src[0..len]` bytes into __scratch at the running write position
/// variable `ov`, clamped so __scratch never overflows (65000-byte budget).
fn site_append(cx: &mut Cx, ov: Variable, src: ir::Value, len: ir::Value) {
    let o = cx.uvar(ov);
    let rem = cx.isub(cx.c(65000), o);
    let m = cx.sel(cx.icmp(IntCC::UnsignedLessThan, len, rem), len, rem);
    cx.call("rt_copy", &[cx.iadd(cx.sym("scratch"), o), src, m]);
    cx.dvar(ov, cx.iadd(o, m));
}

fn site_src(cx: &mut Cx, src: &StrSrc, vars: &[VarSlot],
            strs: &[(u32, usize)]) -> (ir::Value, ir::Value) {
    match src {
        StrSrc::Lit(k) => {
            let (off, len) = strs[*k];
            (cx.iadd(cx.sym("strs"), cx.c(off as i64)), cx.c(len as i64))
        }
        StrSrc::Var(i) => {
            let sl = &vars[*i];
            if sl.alnum {
                (cx.iadd(cx.sym("vars"), cx.c(sl.off as i64)),
                 cx.c(sl.len as i64))
            } else {
                let x = ld_var(cx, vars, *i);
                let w = cx.call("rt_format_num",
                    &[cx.sym("tmpbuf"), x, cx.c(sl.dec as i64),
                      cx.c(sl.int as i64), cx.c(200)]).unwrap();
                (cx.sym("tmpbuf"), w)
            }
        }
    }
}

impl Nat {
    fn emit_sites(&mut self, comp: &Compiled) -> Res<()> {
        let vars = self.vars.clone();
        let strs = self.strs.clone();
        let sites = self.sites.clone();
        for (k, &(ins_idx, _fid)) in sites.iter().enumerate() {
            let name = format!("__site_{}", k);
            let ins = &comp.ins[ins_idx];
            let gnames: Vec<&'static str> =
                vec!["vars", "strs", "tmpbuf", "space"];
            let mut frels: Vec<(&str, FuncId)> = vec![
                ("rt_format_num", self.fids["rt_format_num"]),
                ("rt_copy", self.fids["rt_copy"]),
                ("rt_pad", self.fids["rt_pad"]),
                ("rt_find", self.fids["rt_find"]),
                ("rt_pack", self.fids["rt_pack"]),
                ("rt_unpack", self.fids["rt_unpack"]),
            ];
            match ins {
                Ins::StrCat { parts, dst } => {
                    let dslot = vars[*dst].clone();
                    let parts = parts.clone();
                    let dlen = dslot.len as i64;
                    let doff = dslot.off as i32;
                    frels.push(("rt_cat_part", self.fids["rt_cat_part"]));
                    frels.push(("rt_trim_len", self.fids["rt_trim_len"]));
                    let n_parts = parts.len();
                    self.build_fn(&name, Linkage::Local, &Signature::new(isa::CallConv::WindowsFastcall),
                        &gnames, &frels,
                        &|cx: &mut Cx| {
                            // STRING writes only what it puts there:
                            // the rest of the item keeps what it held
                            let daddr = cx.iadd(cx.sym("vars"), cx.c(doff as i64));
                            let mut off = cx.c(0);
                            for p in &parts {
                                let (saddr, slen) =
                                    site_src(cx, &p.src, &vars, &strs);
                                // a FUNCTION TRIM result: without its
                                // trailing spaces
                                let slen = if p.trim {
                                    cx.call("rt_trim_len", &[saddr, slen]).unwrap()
                                } else {
                                    slen
                                };
                                let (dk, dp, dl) = match &p.delim {
                                    None | Some(StrDelim::Size) =>
                                        (cx.c(0), cx.c(0), cx.c(0)),
                                    Some(StrDelim::Space) =>
                                        (cx.c(1), cx.c(0), cx.c(0)),
                                    Some(StrDelim::Lit(li)) => {
                                        let (dp, dl) =
                                            site_src(cx, &StrSrc::Lit(*li),
                                                      &vars, &strs);
                                        (cx.c(2), dp, dl)
                                    }
                                };
                                off = cx.call("rt_cat_part", &[daddr,
                                    cx.c(dlen), off, saddr, slen,
                                    dk, dp, dl]).unwrap();
                            }
                            let _ = n_parts;
                            cx.ret();
                        })?;
                }
                Ins::StrSplit { src, default_delim, dests, tally, all } => {
                let all = *all;
                let src = src.clone();
                let dd = default_delim.clone();
                let tally = *tally;
                // precompute dest info
                let mut sdests: Vec<SDest> = Vec::new();
                for (di, dspec) in dests.iter() {
                    let slot = &vars[*di];
                    let d = dspec.as_ref().unwrap_or(&dd);
                    let (dk, lit) = match d {
                        StrDelim::Size => (0, None),
                        StrDelim::Space => (1, None),
                        StrDelim::Lit(k) => (2, Some(*k)),
                    };
                    sdests.push(SDest { off: slot.off as i32,
                                         len: slot.len.max(0) as i64, dk, lit,
                                         all: all && dspec.is_none() && dk != 0 });
                }
                let n_dests = sdests.len();
                self.build_fn(&name, Linkage::Local, &Signature::new(isa::CallConv::WindowsFastcall),
                    &gnames, &frels,
                    &|cx: &mut Cx| {
                        let (saddr, slen) = site_src(cx, &src, &vars, &strs);
                        let offv = cx.var();
                        let cntv = cx.var();
                        let cev = cx.var();
                        let nxv = cx.var();
                        cx.dvar(offv, cx.c(0));
                        cx.dvar(cntv, cx.c(0));
                        let mut bs: Vec<SBlocks> = Vec::new();
                        for _ in 0..n_dests {
                            bs.push(SBlocks {
                                jtop: cx.blk(), jseg: cx.blk(), jdisp: cx.blk(),
                                jsize: cx.blk(), jsp: cx.blk(), jsp_f: cx.blk(),
                                jlit: cx.blk(), jlit_f: cx.blk(), jlit2: cx.blk(),
                                jcopy: cx.blk(), jpad: cx.blk(), jnext: cx.blk(),
                            });
                        }
                        let endblk = cx.blk();
                        if n_dests > 0 {
                            cx.br(bs[0].jtop);
                        } else {
                            cx.br(endblk);
                        }
                        for k in 0..n_dests {
                            let d = &sdests[k];
                            let b = bs[k];
                            cx.at(b.jtop);
                            let o = cx.uvar(offv);
                            cx.brif(cx.icmp(IntCC::UnsignedLessThan, o, slen),
                                    b.jseg, b.jpad);
                            cx.at(b.jseg);
                            cx.brif(cx.icmp(IntCC::Equal, cx.c(d.dk), cx.c(0)),
                                    b.jsize, b.jdisp);
                            cx.at(b.jdisp);
                            cx.brif(cx.icmp(IntCC::Equal, cx.c(d.dk), cx.c(1)),
                                    b.jsp, b.jlit);
                            cx.at(b.jsize);
                            cx.dvar(cev, slen);
                            cx.dvar(nxv, slen);
                            cx.br(b.jcopy);
                            cx.at(b.jsp);
                            let sptr = cx.sym("space");
                            let pos = cx.call("rt_find",
                                    &[saddr, slen, sptr, cx.c(1), o]).unwrap();
                            cx.br(b.jsp_f);
                            cx.at(b.jsp_f);
                            let ism = cx.icmp(IntCC::Equal, pos, cx.c(-1));
                            cx.dvar(cev, cx.sel(ism, slen, pos));
                            cx.dvar(nxv, cx.sel(ism, slen, cx.iadd(pos, cx.c(1))));
                            cx.br(b.jcopy);
                            cx.at(b.jlit);
                            let (dp, dl) = match d.lit {
                                Some(li) => site_src(cx, &StrSrc::Lit(li),
                                                     &vars, &strs),
                                None => (cx.c(0), cx.c(0)),
                            };
                            cx.brif(cx.icmp(IntCC::Equal, dl, cx.c(0)),
                                    b.jsize, b.jlit_f);
                            cx.at(b.jlit_f);
                            let pos2 = cx.call("rt_find",
                                    &[saddr, slen, dp, dl, o]).unwrap();
                            cx.br(b.jlit2);
                            cx.at(b.jlit2);
                            let ism2 = cx.icmp(IntCC::Equal, pos2, cx.c(-1));
                            cx.dvar(cev, cx.sel(ism2, slen, pos2));
                            cx.dvar(nxv, cx.sel(ism2, slen, cx.iadd(pos2, dl)));
                            cx.br(b.jcopy);
                            cx.at(b.jcopy);
                            if d.all {
                                // ALL: step over the delimiter's repeats
                                let (dp, dl) = match d.lit {
                                    Some(li) => site_src(cx, &StrSrc::Lit(li), &vars, &strs),
                                    None => (cx.sym("space"), cx.c(1)),
                                };
                                let top = cx.blk(); let more = cx.blk(); let done = cx.blk();
                                cx.br(top);
                                cx.at(top);
                                let nx = cx.uvar(nxv);
                                let at = cx.call("rt_find", &[saddr, slen, dp, dl, nx]).unwrap();
                                let rep = cx.band(
                                    cx.uext(cx.icmp(IntCC::Equal, at, nx)),
                                    cx.uext(cx.icmp(IntCC::SignedLessThan, nx, slen)));
                                cx.brif(cx.icmp(IntCC::NotEqual, rep, cx.c(0)), more, done);
                                cx.at(more);
                                cx.dvar(nxv, cx.iadd(nx, dl));
                                cx.br(top);
                                cx.at(done);
                            }
                            let o2 = cx.uvar(offv);
                            let ce = cx.uvar(cev);
                            let nx = cx.uvar(nxv);
                            let seglen = cx.isub(ce, o2);
                            let dlenv = cx.c(d.len);
                            let m = cx.sel(cx.icmp(IntCC::UnsignedLessThan,
                                                   seglen, dlenv),
                                           seglen, dlenv);
                            let daddr = cx.iadd(cx.sym("vars"), cx.c(d.off as i64));
                            cx.call("rt_copy",
                                    &[daddr, cx.iadd(saddr, o2), m]);
                            cx.call("rt_pad",
                                    &[cx.iadd(daddr, m), cx.isub(dlenv, m)]);
                            cx.dvar(offv, nx);
                            cx.dvar(cntv, cx.iadd(cx.uvar(cntv), cx.c(1)));
                            cx.br(b.jnext);
                            cx.at(b.jpad);
                            let daddr = cx.iadd(cx.sym("vars"), cx.c(d.off as i64));
                            cx.call("rt_pad", &[daddr, cx.c(d.len)]);
                            cx.br(b.jnext);
                            cx.at(b.jnext);
                            if k + 1 < n_dests {
                                cx.br(bs[k + 1].jtop);
                            } else {
                                cx.br(endblk);
                            }
                        }
                        cx.at(endblk);
                        if let Some(t) = tally {
                            let cv = cx.uvar(cntv);
                            let x = fit_num(cx, cx.imul(cv, cx.c(crate::ast::pow10(vars[t].dec.max(0)))), vars[t].int, vars[t].dec);
                            st_var(cx, &vars, t, x);
                        }
                        cx.ret();
                    })?;
            }
            Ins::InspectCount { v, tally, mode, target } => {
                let v = *v; let tally = *tally; let mode = *mode;
                let target = target.clone();
                self.build_fn(&name, Linkage::Local, &Signature::new(isa::CallConv::WindowsFastcall),
                    &gnames, &frels,
                    &|cx: &mut Cx| {
                        let (taddr, tlen) = site_src(cx, &target, &vars, &strs);
                        let vaddr = cx.iadd(cx.sym("vars"),
                                             cx.c(vars[v].off as i64));
                        let vlen = cx.c(vars[v].len.max(0) as i64);
                        let cntv = cx.var();
                        cx.dvar(cntv, cx.c(0));
                        match mode {
                            0 => {
                                let iv = cx.var();
                                cx.dvar(iv, cx.c(0));
                                let top = cx.blk();
                                let hit = cx.blk();
                                let done = cx.blk();
                                cx.br(top);
                                cx.at(top);
                                let i = cx.uvar(iv);
                                let pos = cx.call("rt_find",
                                        &[vaddr, vlen, taddr, tlen, i]).unwrap();
                                cx.brif(cx.icmp(IntCC::Equal, pos, cx.c(-1)),
                                        done, hit);
                                cx.at(hit);
                                cx.dvar(cntv, cx.iadd(cx.uvar(cntv), cx.c(1)));
                                cx.dvar(iv, cx.iadd(pos, tlen));
                                cx.br(top);
                                cx.at(done);
                            }
                            1 => {
                                let iv = cx.var();
                                cx.dvar(iv, cx.c(0));
                                let top = cx.blk();
                                let hit = cx.blk();
                                let done = cx.blk();
                                cx.br(top);
                                cx.at(top);
                                let i = cx.uvar(iv);
                                let pos = cx.call("rt_find",
                                        &[vaddr, vlen, taddr, tlen, i]).unwrap();
                                cx.brif(cx.icmp(IntCC::Equal, pos, i),
                                        hit, done);
                                cx.at(hit);
                                cx.dvar(cntv, cx.iadd(cx.uvar(cntv), cx.c(1)));
                                cx.dvar(iv, cx.iadd(i, tlen));
                                cx.br(top);
                                cx.at(done);
                            }
                            _ => {
                                let ev = cx.var();
                                cx.dvar(ev, vlen);
                                let top = cx.blk();
                                let srch = cx.blk();
                                let hit = cx.blk();
                                let done = cx.blk();
                                cx.br(top);
                                cx.at(top);
                                let e = cx.uvar(ev);
                                cx.brif(cx.icmp(IntCC::UnsignedLessThan,
                                                e, tlen), done, srch);
                                cx.at(srch);
                                let start = cx.isub(e, tlen);
                                let pos = cx.call("rt_find",
                                        &[vaddr, vlen, taddr, tlen, start])
                                    .unwrap();
                                cx.brif(cx.icmp(IntCC::Equal, pos, start),
                                        hit, done);
                                cx.at(hit);
                                cx.dvar(cntv, cx.iadd(cx.uvar(cntv), cx.c(1)));
                                cx.dvar(ev, start);
                                cx.br(top);
                                cx.at(done);
                            }
                        }
                        let cv = cx.uvar(cntv);
                        let x = fit_num(cx, cx.imul(cv, cx.c(crate::ast::pow10(vars[tally].dec.max(0)))), vars[tally].int, vars[tally].dec);
                        st_var(cx, &vars, tally, x);
                        cx.ret();
                    })?;
            }
            Ins::InspectReplace { v, mode, from, to } => {
                let v = *v; let mode = *mode;
                let from = from.clone(); let to = to.clone();
                let frels2: Vec<(&str, FuncId)> =
                    vec![("rt_find", self.fids["rt_find"]),
                         ("rt_copy", self.fids["rt_copy"]),
                         ("rt_pad", self.fids["rt_pad"]),
                         ("rt_format_num", self.fids["rt_format_num"]),
                         ("rt_pack", self.fids["rt_pack"]),
                         ("rt_unpack", self.fids["rt_unpack"])];
                let gnames2 = ["vars", "strs", "tmpbuf", "scratch"];
                self.build_fn(&name, Linkage::Local, &Signature::new(isa::CallConv::WindowsFastcall),
                    &gnames2, &frels2,
                    &|cx: &mut Cx| {
                        let (faddr, flen) = site_src(cx, &from, &vars, &strs);
                        let (taddr, tlen) = site_src(cx, &to, &vars, &strs);
                        let vaddr = cx.iadd(cx.sym("vars"),
                                             cx.c(vars[v].off as i64));
                        let vlen = cx.c(vars[v].len.max(0) as i64);
                        let ov = cx.var();
                        cx.dvar(ov, cx.c(0));
                        match mode {
                            0 => {
                                let iv = cx.var();
                                cx.dvar(iv, cx.c(0));
                                let top = cx.blk();
                                let hit = cx.blk();
                                let tail = cx.blk();
                                let fin = cx.blk();
                                cx.br(top);
                                cx.at(top);
                                let i = cx.uvar(iv);
                                let pos = cx.call("rt_find",
                                        &[vaddr, vlen, faddr, flen, i]).unwrap();
                                cx.brif(cx.icmp(IntCC::Equal, pos, cx.c(-1)),
                                        tail, hit);
                                cx.at(hit);
                                let n = cx.isub(pos, i);
                                site_append(cx, ov, cx.iadd(vaddr, i), n);
                                site_append(cx, ov, taddr, tlen);
                                cx.dvar(iv, cx.iadd(pos, flen));
                                cx.br(top);
                                cx.at(tail);
                                let i2 = cx.uvar(iv);
                                let n2 = cx.isub(vlen, i2);
                                site_append(cx, ov, cx.iadd(vaddr, i2), n2);
                                cx.br(fin);
                                cx.at(fin);
                            }
                            1 => {
                                let iv = cx.var();
                                let kv = cx.var();
                                cx.dvar(iv, cx.c(0));
                                cx.dvar(kv, cx.c(0));
                                let top = cx.blk();
                                let hit = cx.blk();
                                let rest = cx.blk();
                                let ktop = cx.blk();
                                let kbody = cx.blk();
                                let kdone = cx.blk();
                                let fin = cx.blk();
                                cx.br(top);
                                cx.at(top);
                                let i = cx.uvar(iv);
                                let pos = cx.call("rt_find",
                                        &[vaddr, vlen, faddr, flen, i]).unwrap();
                                cx.brif(cx.icmp(IntCC::Equal, pos, i),
                                        hit, rest);
                                cx.at(hit);
                                cx.dvar(kv, cx.iadd(cx.uvar(kv), cx.c(1)));
                                cx.dvar(iv, cx.iadd(i, flen));
                                cx.br(top);
                                cx.at(rest);
                                let jv = cx.var();
                                cx.dvar(jv, cx.c(0));
                                cx.br(ktop);
                                cx.at(ktop);
                                let j = cx.uvar(jv);
                                let kvc = cx.uvar(kv);
                                cx.brif(cx.icmp(IntCC::UnsignedLessThan,
                                                j, kvc), kbody, kdone);
                                cx.at(kbody);
                                site_append(cx, ov, taddr, tlen);
                                cx.dvar(jv, cx.iadd(j, cx.c(1)));
                                cx.br(ktop);
                                cx.at(kdone);
                                let i3 = cx.uvar(iv);
                                let n3 = cx.isub(vlen, i3);
                                site_append(cx, ov, cx.iadd(vaddr, i3), n3);
                                cx.br(fin);
                                cx.at(fin);
                            }
                            _ => {
                                let ev = cx.var();
                                let cv = cx.var();
                                cx.dvar(ev, vlen);
                                cx.dvar(cv, cx.c(0));
                                let top = cx.blk();
                                let srch = cx.blk();
                                let hit = cx.blk();
                                let edone = cx.blk();
                                let ktop = cx.blk();
                                let kbody = cx.blk();
                                let kdone = cx.blk();
                                let fin = cx.blk();
                                cx.br(top);
                                cx.at(top);
                                let e = cx.uvar(ev);
                                cx.brif(cx.icmp(IntCC::UnsignedLessThan,
                                                e, flen), edone, srch);
                                cx.at(srch);
                                let start = cx.isub(e, flen);
                                let pos = cx.call("rt_find",
                                        &[vaddr, vlen, faddr, flen, start])
                                    .unwrap();
                                cx.brif(cx.icmp(IntCC::Equal, pos, start),
                                        hit, edone);
                                cx.at(hit);
                                cx.dvar(cv, cx.iadd(cx.uvar(cv), cx.c(1)));
                                cx.dvar(ev, start);
                                cx.br(top);
                                cx.at(edone);
                                let ee = cx.uvar(ev);
                                site_append(cx, ov, vaddr, ee);
                                let jv = cx.var();
                                cx.dvar(jv, cx.c(0));
                                cx.br(ktop);
                                cx.at(ktop);
                                let j = cx.uvar(jv);
                                let cvc = cx.uvar(cv);
                                cx.brif(cx.icmp(IntCC::UnsignedLessThan,
                                                j, cvc), kbody, kdone);
                                cx.at(kbody);
                                site_append(cx, ov, taddr, tlen);
                                cx.dvar(jv, cx.iadd(j, cx.c(1)));
                                cx.br(ktop);
                                cx.at(kdone);
                                cx.br(fin);
                                cx.at(fin);
                            }
                        }
                        let o = cx.uvar(ov);
                        let m = cx.sel(cx.icmp(IntCC::UnsignedLessThan,
                                               o, vlen), o, vlen);
                        cx.call("rt_copy", &[vaddr, cx.sym("scratch"), m]);
                        cx.call("rt_pad",
                                &[cx.iadd(vaddr, m), cx.isub(vlen, m)]);
                        cx.ret();
                    })?;
            }
            _ => return Err("emit_sites: unexpected instruction".into()),
            }
        }
        Ok(())
    }
}

// ------------------------------------------------------------------ main
impl Nat {
    // ------------------------------------------------------------ main
    fn emit_main(&mut self, comp: &Compiled) -> Res<()> {
        let vars = self.vars.clone();
        let strs = self.strs.clone();
        let n = comp.ins.len();
        let snames: Vec<String> =
            (0..self.sites.len()).map(|k| format!("__site_{}", k)).collect();
        let mut frels: Vec<(&str, FuncId)> = Vec::new();
        for (name, _, _) in HELPERS { frels.push((*name, self.fids[*name])); }
        for (k, &(_, fid)) in self.sites.iter().enumerate() {
            frels.push((snames[k].as_str(), fid));
        }
        frels.push(("getsh", self.f_getsh));
        frels.push(("writefile", self.f_writefile));
        frels.push(("createfile", self.f_createfile));
        frels.push(("readfile", self.f_readfile));
        frels.push(("closehandle", self.f_closehandle));
        frels.push(("exit", self.f_exit));
        // C functions the program CALLs: imported from the C library
        let cnames: Vec<String> = self.cfuns.keys().map(|k| format!("c:{}", k)).collect();
        for (cn, (_, fid)) in cnames.iter().zip(self.cfuns.iter()) {
            frels.push((cn.as_str(), *fid));
        }
        let gnames = ["vars", "strs", "callstack", "sp", "outh", "errmsg", "scratch",
                      "files", "nread", "written", "callbinds", "tmpbuf", "collate"];
        let site_k: std::collections::HashMap<usize, usize> =
            self.sites.iter().enumerate()
                .map(|(k, (ii, _))| (*ii, k)).collect();
        // CALL bind-site byte offsets into the callbinds table
        let mut bind_site: std::collections::HashMap<usize, i64> =
            std::collections::HashMap::new();
        {
            let mut off = 0i64;
            for (i, ins) in comp.ins.iter().enumerate() {
                if let Ins::CallUnit { binds, .. } = ins {
                    bind_site.insert(i, off);
                    off += 8 + 32 * binds.len() as i64;
                }
            }
        }
        // every CALL site's binds, by its offset in the callbinds table
        let unit_sites: Vec<(i64, Vec<CallBind>)> = comp.ins.iter().enumerate()
            .filter_map(|(i, ins)| match ins {
                Ins::CallUnit { binds, .. } => Some((bind_site[&i], binds.clone())),
                _ => None,
            })
            .collect();
        let mut sig = Signature::new(isa::CallConv::WindowsFastcall);
        sig.returns.push(AbiParam::new(I64));
        self.build_fn("cobol_main", Linkage::Export, &sig, &gnames, &frels,
            &|cx: &mut Cx| {
                // __outh = GetStdHandle(-11)
                let h = cx.call("getsh", &[cx.c32(-11)]).unwrap();
                cx.st(cx.sym("outh"), 0, h);
                // ---- basic-block layout ----
                // Consecutive instructions share one cranelift block; a new
                // block starts only where control flow can leave (branches,
                // calls, traps) or where the fall-through edge originates
                // from a sub-block (bounds-checked subscripts, division by
                // zero, file I/O with status). This removes most explicit
                // jumps and, more importantly, the SSA phis the value-stack
                // variables would otherwise need at every instruction.
                let is_term = |ins: &Ins| match ins {
                    Ins::Jmp(_) | Ins::JmpT(_) | Ins::JmpF(_) | Ins::Call(_)
                    | Ins::CallUnit { .. }
                    | Ins::Ret | Ins::Halt | Ins::Raise(_) | Ins::Div
                    | Ins::FnLen | Ins::FnTrimLen | Ins::FnInt | Ins::OpenFile { .. }
                    | Ins::LoadVarS(..) | Ins::StoreVarS(..)
                    | Ins::DisplayVarS(..) | Ins::ByteSync { .. }
                    | Ins::LoadRef { .. } | Ins::StoreRef { .. }
                    | Ins::PushAddr { .. } => true,
                    Ins::WriteRec { st, .. } => *st != NO_STATUS,
                    // a RECORD VARYING read sets its DEPENDING ON item
                    // in a block of its own
                    Ins::ReadRec { st, fidx, .. } => {
                        *st != NO_STATUS || comp.var_files.get(*fidx).copied().flatten().is_some()
                    }
                    _ => false,
                };
                // jump/call targets must start a block: a backward branch
                // landing mid-block would re-execute the merged prefix
                let mut forced = vec![false; n + 1];
                for ins in &comp.ins {
                    match ins {
                        Ins::Jmp(t) | Ins::JmpT(t) | Ins::JmpF(t) | Ins::Call(t) => {
                            forced[*t] = true;
                        }
                        Ins::CallUnit { target, .. } => {
                            forced[*target] = true;
                        }
                        _ => {}
                    }
                }
                let mut assign = vec![0usize; n];
                let mut nb = 1usize;
                for i in 1..n {
                    if is_term(&comp.ins[i - 1]) || forced[i] { nb += 1; }
                    assign[i] = nb - 1;
                }
                let exit = nb;
                let bh: Vec<ir::Block> = (0..=exit).map(|_| cx.blk()).collect();
                let tgt: Vec<ir::Block> = (0..n)
                    .map(|i| bh[assign[i]])
                    .chain(std::iter::once(bh[exit]))
                    .collect();
                // dense Ret jump table: only real call-return addresses
                // (i+1 for each Call at i) may point at instruction blocks
                let mut is_ret = vec![false; n + 1];
                let mut max_ret = 0usize;
                for (i, ins) in comp.ins.iter().enumerate() {
                    if matches!(ins, Ins::Call(_) | Ins::CallUnit { .. }) {
                        is_ret[i + 1] = true;
                        max_ret = max_ret.max(i + 1);
                    }
                }
                let ret_table: Vec<ir::Block> = (0..=max_ret)
                    .map(|i| if is_ret[i] { tgt[i] } else { bh[exit] })
                    .collect();
                cx.br(tgt[0]);
                for (i, ins) in comp.ins.iter().enumerate() {
                    cx.at(tgt[i]);
                    // tag the machine code with its bytecode instruction, for
                    // FERROBOL_SRCMAP (profiling)
                    cx.fb.borrow_mut().set_srcloc(ir::SourceLoc::new(i as u32 + 1));
                    let next = tgt[i + 1];
                    match ins {
                        Ins::Scale(k) => {
                            let (v, _) = cx.pop();
                            let r = if *k >= 0 {
                                cx.imul(v, cx.c(crate::ast::pow10((*k).min(18))))
                            } else if -*k > 18 {
                                cx.c(0)
                            } else {
                                cx.sdiv(v, cx.c(crate::ast::pow10(-*k)))
                            };
                            cx.push_num(r);
                            cx.br(next);
                        }
                        Ins::PushNum(v) => {
                            let x = cx.c(*v);
                            cx.push_int(x, Whole { max: v.saturating_abs(), kept: false });
                            cx.br(next);
                        }
                        Ins::PushStr(k) => {
                            let (off, len) = strs[*k];
                            let a = cx.iadd(cx.sym("strs"), cx.c(off as i64));
                            cx.push_str(a, len);
                            cx.br(next);
                        }
                        Ins::LoadVar(v) => {
                            let sl = &vars[*v];
                            let a = cx.iadd(cx.sym("vars"), cx.c(sl.off as i64));
                            if sl.alnum {
                                cx.push_str(a, sl.len);
                            } else {
                                push_item_num(cx, sl, a);
                            }
                            cx.br(next);
                        }
                        Ins::StoreVar(v) => {
                            let (val, sty) = cx.pop_raw();
                            let sl = &vars[*v];
                            let dst = cx.iadd(cx.sym("vars"), cx.c(sl.off as i64));
                            store_item(&cx, sl, dst, val, sty);
                            cx.br(next);
                        }
                        Ins::LoadVarS(base, count, dep) | Ins::StoreVarS(base, count, dep) => {
                            // stack: [value,] index; the index was pushed last
                            // subscript is 1-based
                            let sub = cx.pop_int();
                            let stored = if matches!(ins, Ins::StoreVarS(..)) {
                                Some(cx.pop_raw())
                            } else {
                                None
                            };
                            // bounds check: 1..=count
                            let lo = cx.icmp(IntCC::SignedLessThan, sub, cx.c(1));
                            let bound = if *dep == usize::MAX {
                                cx.c(*count as i64)
                            } else {
                                whole_of(&cx, &vars, *dep)
                            };
                            let hi = cx.icmp(IntCC::SignedGreaterThan, sub, bound);
                            let bad = cx.bor(lo, hi);
                            // fresh single-predecessor OK block: the popped raw
                            // operand values must stay dominated
                            let okb = cx.blk();
                            let errb = cx.blk();
                            cx.brif(bad, errb, okb);
                            cx.at(errb);
                            cx.call("rt_err",
                                &[cx.iadd(cx.sym("strs"), cx.c(strs[0].0 as i64)),
                                  cx.c(strs[0].1 as i64),
                                  cx.c(comp.lines.get(i).copied().unwrap_or(0) as i64)]);
                            cx.retn(cx.c(1));
                            cx.at(okb);
                            let sl = &vars[*base];
                            let a = cx.iadd(
                                cx.iadd(cx.sym("vars"), cx.c(sl.off as i64)),
                                cx.imul(cx.isub(sub, cx.c(1)), cx.c(elem_stride(&vars, *base, *count))));
                            match stored {
                                Some((val, sty)) => store_item(&cx, sl, a, val, sty),
                                None => {
                                    if sl.alnum {
                                        cx.push_str(a, sl.len);
                                    } else {
                                        push_item_num(cx, sl, a);
                                    }
                                }
                            }
                            cx.br(next);
                        }
                        Ins::Add | Ins::Sub | Ins::Mul if cx.whole_result(ins).is_some() => {
                            // whole numbers stay whole: no scaling at all
                            let w = cx.whole_result(ins).unwrap();
                            let (b, _) = cx.pop_raw();
                            let (a, _) = cx.pop_raw();
                            let r = match ins {
                                Ins::Add => cx.iadd(a, b),
                                Ins::Sub => cx.isub(a, b),
                                _ => cx.imul(a, b),
                            };
                            cx.push_int(r, w);
                            cx.br(next);
                        }
                        Ins::Add | Ins::Sub | Ins::Mul | Ins::Div => {
                            let (b, _) = cx.pop();
                            let (a, _) = cx.pop();
                            match ins {
                                Ins::Add => { let r = cx.iadd(a, b); cx.push_num(r); }
                                Ins::Sub => { let r = cx.isub(a, b); cx.push_num(r); }
                                Ins::Mul => {
                                    let r = cx.imul(a, b);
                                    cx.push_num(r);
                                }
                                _ => {
                                    // division by zero -> runtime error. The
                                    // quotient lives in a fresh single-predecessor
                                    // block so the popped raw operand values stay
                                    // dominated even after basic-block merging.
                                    let zb = cx.blk();
                                    let db = cx.blk();
                                    cx.brif(cx.icmp(IntCC::Equal, b, cx.c(0)),
                                            zb, db);
                                    cx.at(zb);
                                    cx.call("rt_err",
                                        &[cx.iadd(cx.sym("strs"), cx.c(strs[1].0 as i64)),
                                          cx.c(strs[1].1 as i64),
                                          cx.c(comp.lines.get(i).copied().unwrap_or(0) as i64)]);
                                    cx.retn(cx.c(1)); // never returns (ExitProcess)
                                    cx.at(db);
                                    let q = cx.sdiv(a, b);
                                    cx.push_num(q);
                                    cx.br(next);
                                }
                            }
                            if !matches!(ins, Ins::Div) { cx.br(next); }
                        }
                        Ins::Cmp(op) => {
                            let (b, tb) = cx.pop_raw();
                            let (a, ta) = cx.pop_raw();
                            // numbers come at one scale: a whole number is a number
                            let num = |t: StTy| match t { StTy::Int(_) => StTy::Num, o => o };
                            let (ta, tb) = (num(ta), num(tb));
                            let flag = match (ta, tb) {
                                (StTy::Num, StTy::Num) => {
                                    let cc = match op {
                                        CmpOp::Eq => IntCC::Equal,
                                        CmpOp::Ne => IntCC::NotEqual,
                                        CmpOp::Lt => IntCC::SignedLessThan,
                                        CmpOp::Le => IntCC::SignedLessThanOrEqual,
                                        CmpOp::Gt => IntCC::SignedGreaterThan,
                                        CmpOp::Ge => IntCC::SignedGreaterThanOrEqual,
                                    };
                                    cx.icmp(cc, a, b)
                                }
                                (StTy::Str(1), StTy::Str(1)) => {
                                    // one byte each: compare them inline
                                    let mut x = cx.ldb(a);
                                    let mut y = cx.ldb(b);
                                    if comp.collate.is_some() {
                                        let t = cx.sym("collate");
                                        x = cx.ldb(cx.iadd(t, x));
                                        y = cx.ldb(cx.iadd(t, y));
                                    }
                                    let cc = match op {
                                        CmpOp::Eq => IntCC::Equal,
                                        CmpOp::Ne => IntCC::NotEqual,
                                        CmpOp::Lt => IntCC::UnsignedLessThan,
                                        CmpOp::Le => IntCC::UnsignedLessThanOrEqual,
                                        CmpOp::Gt => IntCC::UnsignedGreaterThan,
                                        CmpOp::Ge => IntCC::UnsignedGreaterThanOrEqual,
                                    };
                                    cx.icmp(cc, x, y)
                                }
                                (StTy::Str(la), StTy::Str(lb))
                                    if la == lb && matches!(la, 2 | 4 | 8)
                                        && matches!(op, CmpOp::Eq | CmpOp::Ne) =>
                                {
                                    // equal short lengths: one machine-word compare
                                    let ty = bin_ty(la);
                                    let x = cx.ldt(ty, a);
                                    let y = cx.ldt(ty, b);
                                    let cc = if matches!(op, CmpOp::Eq) { IntCC::Equal } else { IntCC::NotEqual };
                                    cx.icmp(cc, x, y)
                                }
                                (StTy::Str(_) | StTy::Dyn(_), StTy::Str(_) | StTy::Dyn(_)) => {
                                    let (la, lb) = (cx.str_len(ta), cx.str_len(tb));
                                    let r = cx.call("rt_str_cmp", &[a, la, b, lb]).unwrap();
                                    let cc = match op {
                                        CmpOp::Eq => IntCC::Equal,
                                        CmpOp::Ne => IntCC::NotEqual,
                                        CmpOp::Lt => IntCC::SignedLessThan,
                                        CmpOp::Le => IntCC::SignedLessThanOrEqual,
                                        CmpOp::Gt => IntCC::SignedGreaterThan,
                                        CmpOp::Ge => IntCC::SignedGreaterThanOrEqual,
                                    };
                                    cx.icmp(cc, r, cx.c(0))
                                }
                                _ => {
                                    // mixed numeric/alphanumeric operands:
                                    // runtime type error. rt_err never
                                    // returns; the dead 0 flag keeps the
                                    // value stack consistent so the merged
                                    // fall-through block still lowers.
                                    cx.call("rt_err",
                                        &[cx.iadd(cx.sym("strs"), cx.c(strs[2].0 as i64)),
                                          cx.c(strs[2].1 as i64),
                                          cx.c(comp.lines.get(i).copied().unwrap_or(0) as i64)]);
                                    cx.c(0)
                                }
                            };
                            cx.push_num(cx.sel(flag, cx.c(1), cx.c(0)));
                            cx.br(next);
                        }
                        Ins::Jmp(t) => {
                            cx.jump(tgt[*t]);
                        }
                        Ins::JmpT(t) => {
                            let (v, _) = cx.pop_raw();
                            let nz = cx.icmp(IntCC::NotEqual, v, cx.c(0));
                            cx.brif(nz, tgt[*t], next);
                        }
                        Ins::JmpF(t) => {
                            let (v, _) = cx.pop_raw();
                            let z = cx.icmp(IntCC::Equal, v, cx.c(0));
                            cx.brif(z, tgt[*t], next);
                        }
                        Ins::LAnd | Ins::LOr => {
                            let is_and = matches!(comp.ins[i], Ins::LAnd);
                            let (b, _) = cx.pop();
                            let (a, _) = cx.pop();
                            let za = cx.icmp(IntCC::Equal, a, cx.c(0));
                            let zb = cx.icmp(IntCC::Equal, b, cx.c(0));
                            // AND is false if either side is false; OR is
                            // false only if both sides are false
                            let comb = if is_and { cx.bor(za, zb) } else { cx.band(za, zb) };
                            cx.push_num(cx.sel(comb, cx.c(0), cx.c(1)));
                            cx.br(next);
                        }
                        Ins::FnLen => {
                            let (_, ty) = cx.pop();
                            match ty {
                                StTy::Str(_) | StTy::Dyn(_) => {
                                    // LENGTH is a whole number
                                    let n = cx.str_len(ty);
                                    cx.push_num(n);
                                    cx.br(next);
                                }
                                StTy::Num | StTy::Int(_) => {
                                    // type error at runtime: exit(1), same
                                    // pattern as division by zero
                                    cx.call("rt_err",
                                        &[cx.iadd(cx.sym("strs"), cx.c(strs[3].0 as i64)),
                                          cx.c(strs[3].1 as i64),
                                          cx.c(comp.lines.get(i).copied().unwrap_or(0) as i64)]);
                                    cx.retn(cx.c(1));
                                }
                            }
                        }
                        Ins::FnTrimLen => {
                            let (v, ty) = cx.pop();
                            match ty {
                                StTy::Str(_) | StTy::Dyn(_) => {
                                    let n = cx.str_len(ty);
                                    let l = cx.call("rt_trim_len", &[v, n]).unwrap();
                                    cx.push_num(l);
                                    cx.br(next);
                                }
                                StTy::Num | StTy::Int(_) => {
                                    cx.call("rt_err",
                                        &[cx.iadd(cx.sym("strs"), cx.c(strs[3].0 as i64)),
                                          cx.c(strs[3].1 as i64),
                                          cx.c(comp.lines.get(i).copied().unwrap_or(0) as i64)]);
                                    cx.retn(cx.c(1));
                                }
                            }
                        }
                        Ins::StrFn { v, f } => {
                            let sl = &vars[*v];
                            let a = cx.iadd(cx.sym("vars"), cx.c(sl.off as i64));
                            cx.call("rt_strfn", &[a, cx.c(sl.len as i64), cx.c(*f as i64)]);
                            cx.br(next);
                        }
                        Ins::DisplayTrim(v) => {
                            let sl = &vars[*v];
                            let a = cx.iadd(cx.sym("vars"), cx.c(sl.off as i64));
                            // the hidden item is always alphanumeric
                            cx.call("rt_print_trim", &[a, cx.c(sl.len as i64)]);
                            cx.br(next);
                        }
                        Ins::Numval => {
                            let (v, ty) = cx.pop();
                            match ty {
                                StTy::Str(_) | StTy::Dyn(_) => {
                                    let n = cx.str_len(ty);
                                    let x = cx.call("rt_parse_num",
                                        &[v, n, cx.c(crate::bytecode::NUMVAL_PLACES as i64)]).unwrap();
                                    cx.push_num(x);
                                    cx.br(next);
                                }
                                StTy::Num | StTy::Int(_) => {
                                    cx.push_num(v);
                                    cx.br(next);
                                }
                            }
                        }
                        Ins::FnInt => {
                            let (a, ty) = cx.pop();
                            match ty {
                                StTy::Num | StTy::Int(_) => {
                                    // (the code generator no longer emits it: Scale)
                                    cx.push_num(a);
                                    cx.br(next);
                                }
                                StTy::Str(_) | StTy::Dyn(_) => {
                                    cx.call("rt_err",
                                        &[cx.iadd(cx.sym("strs"), cx.c(strs[3].0 as i64)),
                                          cx.c(strs[3].1 as i64),
                                          cx.c(comp.lines.get(i).copied().unwrap_or(0) as i64)]);
                                    cx.retn(cx.c(1));
                                }
                            }
                        }
                        Ins::FnMax | Ins::FnMin => {
                            let (b, _) = cx.pop();
                            let (a, _) = cx.pop();
                            let gt = cx.icmp(IntCC::SignedGreaterThan, a, b);
                            let r = if matches!(comp.ins[i], Ins::FnMax) {
                                cx.sel(gt, a, b)
                            } else {
                                cx.sel(gt, b, a)
                            };
                            cx.push_num(r);
                            cx.br(next);
                        }
                        Ins::Call(t) => {
                            // shadow call stack: push return address, and
                            // the paragraph end that returns from the call
                            let sp = cx.ld(cx.sym("sp"), 0);
                            let addr = cx.iadd(cx.sym("callstack"),
                                               cx.imul(sp, cx.c(24)));
                            cx.st(addr, 0, cx.c((i + 1) as i64));
                            cx.st(addr, 8, cx.c(-1));
                            cx.st(addr, 16, cx.c(comp.ends_at[i] as i64));
                            cx.st(cx.sym("sp"), 0, cx.iadd(sp, cx.c(1)));
                            cx.jump(tgt[*t]);
                        }
                        Ins::CallUnit { target, binds } => {
                            // copy args in, push a unit frame (ret, bind site)
                            let soff = bind_site[&i];
                            for b in binds {
                                copy_slot(&cx, &vars, b.src, b.dst);
                            }
                            let sp = cx.ld(cx.sym("sp"), 0);
                            let addr = cx.iadd(cx.sym("callstack"),
                                               cx.imul(sp, cx.c(24)));
                            cx.st(addr, 0, cx.c((i + 1) as i64));
                            cx.st(addr, 8, cx.c(soff));
                            cx.st(addr, 16, cx.c(comp.ends_at[i] as i64));
                            cx.st(cx.sym("sp"), 0, cx.iadd(sp, cx.c(1)));
                            cx.jump(tgt[*target]);
                        }
                        Ins::Ret => {
                            let sp = cx.ld(cx.sym("sp"), 0);
                            let rb = cx.blk();
                            cx.brif(cx.icmp(IntCC::Equal, sp, cx.c(0)),
                                    next, rb);
                            cx.at(rb);
                            let sp2 = cx.isub(sp, cx.c(1));
                            let addr = cx.iadd(cx.sym("callstack"),
                                               cx.imul(sp2, cx.c(24)));
                            if comp.is_end[i] {
                                // a paragraph's end returns only from the
                                // PERFORM or CALL that ends here; after a
                                // GO TO out of one, control falls through
                                let pb = cx.blk();
                                let end = cx.ld(addr, 16);
                                cx.brif(cx.icmp(IntCC::Equal, end, cx.c(i as i64)),
                                        pb, next);
                                cx.at(pb);
                            }
                            cx.st(cx.sym("sp"), 0, sp2);
                            let saved = cx.ld(addr, 0);
                            let site = cx.ld(addr, 8);
                            // unit frames carry a bind site: BY REFERENCE
                            // arguments copy back into the caller's fields
                            let cb = cx.blk();
                            let plain = cx.blk();
                            cx.brif(cx.icmp(IntCC::SignedGreaterThanOrEqual,
                                            site, cx.c(0)), cb, plain);
                            cx.at(cb);
                            // one case per CALL site: its BY REFERENCE
                            // arguments copy back, converted to the
                            // caller's fields
                            let mut sw = Switch::new();
                            let mut cases = Vec::new();
                            for (soff, binds) in &unit_sites {
                                let blk = cx.blk();
                                sw.set_entry(*soff as u128, blk);
                                cases.push((blk, binds));
                            }
                            sw.emit(&mut cx.fb.borrow_mut(), site, plain);
                            for (blk, binds) in cases {
                                cx.at(blk);
                                for b in binds.iter().filter(|b| b.writeback) {
                                    copy_slot(&cx, &vars, b.dst, b.src);
                                }
                                cx.br(plain);
                            }
                            cx.at(plain);
                            cx.ret_dispatch(saved, &ret_table, bh[exit]);
                        }
                        Ins::DisplayVar(v) => {
                            let sl = &vars[*v];
                            let a = cx.iadd(cx.sym("vars"), cx.c(sl.off as i64));
                            if sl.alnum {
                                // the whole field, trailing spaces included
                                cx.call("rt_print_bytes",
                                        &[a, cx.c(sl.len as i64)]);
                            } else {
                                let x = ld_num(&cx, sl, a);
                                display_num(&cx, x, sl);
                            }
                            cx.br(next);
                        }
                        Ins::DisplayVarS(base, count, dep) => {
                            let sub = cx.pop_int();
                            let lo = cx.icmp(IntCC::SignedLessThan, sub, cx.c(1));
                            let bound = if *dep == usize::MAX {
                                   cx.c(*count as i64)
                               } else {
                                   whole_of(&cx, &vars, *dep)
                               };
                               let hi = cx.icmp(IntCC::SignedGreaterThan, sub, bound);
                            let bad = cx.bor(lo, hi);
                            // fresh single-predecessor OK block: the popped raw
                            // operand values must stay dominated
                            let okb = cx.blk();
                            let errb = cx.blk();
                            cx.brif(bad, errb, okb);
                            cx.at(errb);
                            cx.call("rt_err",
                                &[cx.iadd(cx.sym("strs"), cx.c(strs[0].0 as i64)),
                                  cx.c(strs[0].1 as i64),
                                  cx.c(comp.lines.get(i).copied().unwrap_or(0) as i64)]);
                            cx.retn(cx.c(1));
                            cx.at(okb);
                            let sl = &vars[*base];
                            let stride = elem_stride(&vars, *base, *count);
                            let a = cx.iadd(cx.iadd(cx.sym("vars"), cx.c(sl.off as i64)),
                                            cx.imul(cx.isub(sub, cx.c(1)), cx.c(stride)));
                            if sl.alnum {
                                // the whole field, trailing spaces included
                                cx.call("rt_print_bytes",
                                        &[a, cx.c(sl.len as i64)]);
                            } else {
                                let x = ld_num(&cx, sl, a);
                                display_num(&cx, x, sl);
                            }
                            cx.br(next);
                        }
                        Ins::DisplayStr(k) => {
                            let (off, len) = strs[*k];
                            let a = cx.iadd(cx.sym("strs"), cx.c(off as i64));
                            cx.call("rt_print_bytes", &[a, cx.c(len as i64)]);
                            cx.br(next);
                        }
                        Ins::DisplayNum(v) => {
                            cx.call("rt_print_int", &[cx.c(*v)]);
                            cx.br(next);
                        }
                        Ins::Newline => {
                            cx.call("rt_putc", &[cx.c(10)]);
                            cx.call("rt_flush", &[]);
                            cx.br(next);
                        }
                        Ins::LoadRef { base, count, dep, sub, len } => {
                            let line = comp.lines.get(i).copied().unwrap_or(0) as i64;
                            // a literal length (the PushNum just before, in
                            // the same block) gives the slice a static length,
                            // so compares and moves of it can be inlined
                            let klen = match comp.ins.get(i.wrapping_sub(1)) {
                                Some(Ins::PushNum(k)) if *len && i > 0 && !forced[i]
                                    && *k > 0 => Some(*k as usize),
                                _ => None,
                            };
                            let (a, n) = refmod_at(cx, &vars, &strs, *base, *count, *dep,
                                                   *sub, *len, line);
                            match klen {
                                Some(k) => cx.push_str(a, k),
                                None => cx.push_dyn(a, n),
                            }
                            cx.br(next);
                        }
                        Ins::StoreRef { base, count, dep, sub, len } => {
                            let line = comp.lines.get(i).copied().unwrap_or(0) as i64;
                            let (a, n) = refmod_at(cx, &vars, &strs, *base, *count, *dep,
                                                   *sub, *len, line);
                            let (val, sty) = cx.pop();
                            // a number goes in as its digits, as on the VM
                            let (src, slen) = match sty {
                                StTy::Num | StTy::Int(_) => {
                                    let w = cx.call("rt_format_num",
                                        &[cx.sym("tmpbuf"), val, cx.c(0), cx.c(0), cx.c(200)]).unwrap();
                                    (cx.sym("tmpbuf"), w)
                                }
                                _ => (val, cx.str_len(sty)),
                            };
                            let m = cx.sel(cx.icmp(IntCC::SignedLessThan, slen, n), slen, n);
                            cx.call("rt_copy", &[a, src, m]);
                            cx.call("rt_pad", &[cx.iadd(a, m), cx.isub(n, m)]);
                            cx.br(next);
                        }
                        Ins::DisplayPop => {
                            let (val, sty) = cx.pop();
                            match sty {
                                StTy::Num | StTy::Int(_) => {
                                    let w = cx.call("rt_format_num",
                                        &[cx.sym("tmpbuf"), val, cx.c(0), cx.c(0), cx.c(200)]).unwrap();
                                    cx.call("rt_print_bytes", &[cx.sym("tmpbuf"), w]);
                                }
                                _ => {
                                    let n = cx.str_len(sty);
                                    cx.call("rt_print_bytes", &[val, n]);
                                }
                            }
                            cx.br(next);
                        }
                        Ins::PushAddr { base, count, dep, sub, refmod, len } => {
                            let line = comp.lines.get(i).copied().unwrap_or(0) as i64;
                            let a = if *refmod {
                                refmod_at(cx, &vars, &strs, *base, *count, *dep, *sub, *len, line).0
                            } else {
                                elem_at(cx, &vars, &strs, *base, *count, *dep, *sub, line)
                            };
                            cx.push_num(a);
                            cx.br(next);
                        }
                        Ins::CCall { name, nargs, refs, wide } => {
                            let mut args = Vec::new();
                            for k in (0..*nargs).rev() {
                                args.push(if refs & (1 << k) != 0 {
                                    cx.pop_raw().0
                                } else {
                                    cx.pop_int()
                                });
                            }
                            args.reverse();
                            // the C function's output may interleave with ours
                            // (and a fork must not copy pending output)
                            cx.call("rt_flush", &[]);
                            let fname = format!("c:{}", comp.strs[*name]);
                            let r = cx.call(&fname, &args).unwrap();
                            let r = if *wide { r } else { cx.sext(cx.ireduce(I32, r)) };
                            cx.push_int(r, Whole { max: i64::MAX, kept: false });
                            cx.br(next);
                        }
                        Ins::Halt => {
                            cx.br(tgt[n]);
                        }
                        Ins::Raise(si) => {
                            cx.call("rt_err",
                                &[cx.iadd(cx.sym("strs"), cx.c(strs[*si].0 as i64)),
                                  cx.c(strs[*si].1 as i64),
                                  cx.c(comp.lines.get(i).copied().unwrap_or(0) as i64)]);
                            cx.retn(cx.c(1));
                        }
                        Ins::Cond88(ci) => {
                            let d = &comp.cond88[*ci];
                            if d.any {
                                cx.push_num(cx.c(1));
                            } else if let Some(si) = d.sval {
                                let sl = &vars[d.parent];
                                let a = cx.iadd(cx.sym("vars"),
                                                cx.c(sl.off as i64));
                                let (soff, slen) = strs[si];
                                let b = cx.iadd(cx.sym("strs"),
                                                cx.c(soff as i64));
                                let r = cx.call("rt_str_cmp",
                                    &[a, cx.c(sl.len as i64),
                                      b, cx.c(slen as i64)]).unwrap();
                                let eq = cx.icmp(IntCC::Equal, r, cx.c(0));
                                cx.push_num(cx.sel(eq, cx.c(1), cx.c(0)));
                            } else {
                                let x = ld_var(&cx, &vars, d.parent);
                                let ge = cx.icmp(
                                    IntCC::SignedGreaterThanOrEqual,
                                    x, cx.c(d.lo));
                                let le = cx.icmp(
                                    IntCC::SignedLessThanOrEqual,
                                    x, cx.c(d.hi));
                                let both = cx.band(ge, le);
                                cx.push_num(cx.sel(both, cx.c(1), cx.c(0)));
                            }
                            cx.br(next);
                        }
                        Ins::OpenFile { name, fidx, mode, st } => {
                            let (off, len) = strs[*name];
                            let fname = cx.iadd(cx.sym("strs"), cx.c(off as i64));
                            let access = match *mode {
                                0 => cx.c32(0x8000_0000u32 as i32), // GENERIC_READ
                                2 => cx.c32(0x0000_0004), // FILE_APPEND_DATA
                                _ => cx.c32(0x4000_0000u32 as i32), // GENERIC_WRITE
                            };
                            let share = cx.c32(if *mode == 0 { 1 } else { 0 });
                            // OPEN_EXISTING(3) for input, CREATE_ALWAYS(2) for
                            // output, OPEN_ALWAYS(4) for extend
                            let disp = cx.c32(match *mode { 0 => 3, 2 => 4, _ => 2 });
                            let nul = cx.c(0);
                            let h = cx.call("createfile",
                                &[fname, access, share, nul, disp, cx.c32(0), nul])
                                .unwrap();
                            let sa = if *st != NO_STATUS {
                                let sl = &vars[*st];
                                Some(cx.iadd(cx.sym("vars"), cx.c(sl.off as i64)))
                            } else { None };
                            let bad = cx.icmp(IntCC::Equal, h, cx.c(-1));
                            let okb = cx.blk();
                            let errb = cx.blk();
                            let doneb = cx.blk();
                            cx.brif(bad, errb, okb);
                            cx.at(errb);
                            match sa {
                                // STATUS area present: record "35" (not found)
                                Some(a) => cx.st2(a, b'3', b'5'),
                                // otherwise report the file name and exit(1)
                                None => {
                                    cx.call("rt_err", &[fname, cx.c(len as i64),
                                        cx.c(comp.lines.get(i).copied().unwrap_or(0) as i64)]);
                                }
                            }
                            cx.br(doneb);
                            cx.at(okb);
                            if let Some(a) = sa { cx.st2(a, b'0', b'0'); }
                            cx.st(cx.sym("files"), (*fidx * 8) as i32, h);
                            cx.br(doneb);
                            cx.at(doneb);
                            cx.br(next);
                        }
                        Ins::WriteRec { fidx, rec, len, st } => {
                            let sl = &vars[*rec];
                            let addr = cx.iadd(cx.sym("vars"), cx.c(sl.off as i64));
                            let h = cx.ld(cx.sym("files"), (*fidx * 8) as i32);
                            let okv = if comp.line_files.get(*fidx).copied().unwrap_or(false) {
                                let r = cx.call("rt_write_line", &[h, addr, cx.c(*len as i64)]).unwrap();
                                Some(cx.ireduce(I32, r))
                            } else if let Some(dep) = comp.var_files.get(*fidx).copied().flatten() {
                                let n = whole_of(&cx, &vars, dep);
                                let r = cx.call("rt_write_var", &[h, addr, cx.c(*len as i64), n]).unwrap();
                                Some(cx.ireduce(I32, r))
                            } else {
                                let n32 = cx.ireduce(I32, cx.c(*len as i64));
                                cx.call("writefile", &[h, addr, n32, cx.sym("written"), cx.c(0)])
                            };
                            if *st != NO_STATUS {
                                let sls = &vars[*st];
                                let a = cx.iadd(cx.sym("vars"), cx.c(sls.off as i64));
                                // handle 0/-1 (never opened) -> "35";
                                // WriteFile returning FALSE -> "30"; else "00"
                                let badh = cx.bor(
                                    cx.icmp(IntCC::Equal, h, cx.c(0)),
                                    cx.icmp(IntCC::Equal, h, cx.c(-1)));
                                let wok = match okv {
                                    Some(v) => cx.icmp(IntCC::NotEqual, v, cx.c32(0)),
                                    None => cx.c(1),
                                };
                                let okb = cx.blk();
                                let b35b = cx.blk();
                                let doneb = cx.blk();
                                cx.brif(badh, b35b, okb);
                                cx.at(okb);
                                let failb = cx.blk();
                                cx.brif(wok, doneb, failb);
                                cx.at(failb);
                                cx.st2(a, b'3', b'0');
                                cx.br(doneb);
                                cx.at(b35b);
                                cx.st2(a, b'3', b'5');
                                cx.br(doneb);
                                cx.at(doneb);
                            }
                            cx.br(next);
                        }
                        Ins::ReadRec { fidx, rec, len, st } => {
                            let sl = &vars[*rec];
                            let addr = cx.iadd(cx.sym("vars"), cx.c(sl.off as i64));
                            let h = cx.ld(cx.sym("files"), (*fidx * 8) as i32);
                            let (okv, got) = if comp.line_files.get(*fidx).copied().unwrap_or(false) {
                                // bytes of the line, 0 at the end, -1 failed
                                let r = cx.call("rt_read_line", &[h, addr, cx.c(*len as i64)]).unwrap();
                                let ok = cx.uext32(cx.icmp(IntCC::NotEqual, r, cx.c(-1)));
                                (Some(ok), cx.sel(cx.icmp(IntCC::SignedLessThan, r, cx.c(0)), cx.c(0), r))
                            } else if let Some(dep) = comp.var_files.get(*fidx).copied().flatten() {
                                // the length, -1 at the end, -2 failed; the
                                // DEPENDING ON item gets the length
                                let r = cx.call("rt_read_var", &[h, addr, cx.c(*len as i64)]).unwrap();
                                let ok = cx.uext32(cx.icmp(IntCC::NotEqual, r, cx.c(-2)));
                                let set = cx.blk(); let after = cx.blk();
                                cx.brif(cx.icmp(IntCC::SignedGreaterThanOrEqual, r, cx.c(0)), set, after);
                                cx.at(set);
                                let dd = &vars[dep];
                                let v = cx.imul(r, cx.c(crate::ast::pow10(dd.dec.max(0))));
                                st_var(&cx, &vars, dep, fit_num(&cx, v, dd.int, dd.dec));
                                cx.br(after);
                                cx.at(after);
                                (Some(ok), cx.sel(cx.icmp(IntCC::SignedLessThan, r, cx.c(0)), cx.c(0), cx.c(1)))
                            } else {
                                let n32 = cx.ireduce(I32, cx.c(*len as i64));
                                cx.st(cx.sym("nread"), 0, cx.c(0));
                                let okv = cx.call("readfile",
                                    &[h, addr, n32, cx.sym("nread"), cx.c(0)]);
                                (okv, cx.ld(cx.sym("nread"), 0))
                            };
                            let eof = cx.icmp(IntCC::Equal, got, cx.c(0));
                            // success flag for the AT END branch
                            let nok = match okv {
                                Some(v) => cx.icmp(IntCC::Equal, v, cx.c32(0)),
                                None => cx.c(0),
                            };
                            let badh = cx.bor(
                                cx.icmp(IntCC::Equal, h, cx.c(0)),
                                cx.icmp(IntCC::Equal, h, cx.c(-1)));
                            let fail = cx.bor(badh, nok);
                            // AT END branch flag: 1 = record read, 0 = eof/error
                            cx.push_num(cx.sel(eof, cx.c(0), cx.c(1)));
                            if *st != NO_STATUS {
                                let sls = &vars[*st];
                                let a = cx.iadd(cx.sym("vars"), cx.c(sls.off as i64));
                                // fail -> handle bad? "35" : read error "30";
                                // ok but 0 bytes -> "10" (end of file); else "00"
                                let okb = cx.blk();
                                let failb = cx.blk();
                                let b35b = cx.blk();
                                let b30b = cx.blk();
                                let eob = cx.blk();
                                let doneb = cx.blk();
                                cx.brif(fail, failb, okb);
                                cx.at(okb);
                                cx.brif(eof, eob, doneb);
                                cx.at(eob);
                                cx.st2(a, b'1', b'0');
                                cx.br(doneb);
                                cx.at(failb);
                                cx.brif(badh, b35b, b30b);
                                cx.at(b35b);
                                cx.st2(a, b'3', b'5');
                                cx.br(doneb);
                                cx.at(b30b);
                                cx.st2(a, b'3', b'0');
                                cx.br(doneb);
                                cx.at(doneb);
                            }
                            cx.br(next);
                        }
                        Ins::CloseFile { fidx } => {
                            let h = cx.ld(cx.sym("files"), (*fidx * 8) as i32);
                            cx.call("closehandle", &[h]);
                            cx.st(cx.sym("files"), (*fidx * 8) as i32, cx.c(0));
                            cx.br(next);
                        }
                        Ins::Round(m) => {
                            // round top to a multiple of m, half away from zero
                            let (a, _) = cx.pop();
                            let mm = cx.c(*m);
                            let q = cx.sdiv(a, mm);
                            let r = cx.srem(a, mm);
                            let r2 = cx.iadd(r, r);
                            let negm = cx.isub(cx.c(0), mm);
                            let up = cx.icmp(IntCC::SignedGreaterThanOrEqual, r2, mm);
                            let dn = cx.icmp(IntCC::SignedLessThanOrEqual, r2, negm);
                            let tie = cx.bor(up, dn);
                            let nega = cx.icmp(IntCC::SignedLessThan, a, cx.c(0));
                            let delta = cx.sel(nega, cx.c(-1), cx.c(1));
                            let bumped = cx.iadd(q, delta);
                            let res = cx.imul(cx.sel(tie, bumped, q), mm);
                            cx.push_num(res);
                            cx.br(next);
                        }
                        // REDEFINES partners share their bytes in the VM
                        // layout, so there is nothing to keep in sync
                        Ins::AliasCopy { .. } | Ins::ByteSync { .. } => {
                            cx.br(next);
                        }
                        Ins::StrCat { .. } | Ins::StrSplit { .. }
                        | Ins::InspectCount { .. } | Ins::InspectReplace { .. } => {
                            let k = site_k[&i];
                            let sname = format!("__site_{}", k);
                            cx.call(&sname, &[]);
                            cx.br(next);
                        }
                    }
                }
                // final block: flush and return 0
                cx.at(bh[exit]);
                cx.call("rt_flush", &[]);
                // exit status: RETURN-CODE (the entry point's return value)
                let rc = match comp.return_code {
                    Some(r) => whole_of(&cx, &vars, r),
                    None => cx.c(0),
                };
                cx.retn(rc);
            })?;
        Ok(())
    }
}

/// DISPLAY a numeric field's value `x`: zero-padded to the PIC, with a
/// leading `+` for a signed field holding a value >= 0 (the `-` for a
/// negative one comes from rt_format_num).
fn display_num(cx: &Cx, x: ir::Value, sl: &VarSlot) {
    let sc = cx.sym("scratch");
    if !sl.signed {
        let len = cx.call("rt_format_num",
                &[sc, x, cx.c(sl.dec as i64), cx.c(sl.int as i64), cx.c(65536)]).unwrap();
        cx.call("rt_print_bytes", &[sc, len]);
        return;
    }
    cx.stb(sc, cx.c(43)); // '+'
    let len = cx.call("rt_format_num",
            &[cx.iadd(sc, cx.c(1)), x, cx.c(sl.dec as i64), cx.c(sl.int as i64),
              cx.c(65535)]).unwrap();
    let pos = cx.icmp(IntCC::SignedGreaterThanOrEqual, x, cx.c(0));
    let start = cx.sel(pos, sc, cx.iadd(sc, cx.c(1)));
    let n = cx.sel(pos, cx.iadd(len, cx.c(1)), len);
    cx.call("rt_print_bytes", &[start, n]);
}
