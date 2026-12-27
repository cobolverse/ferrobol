use std::collections::HashMap;

use crate::ast::*;

// ============================== Bytecode ==============================

#[derive(Debug, Clone)]
pub enum Ins {
    /// Push a number: an integer whose scale (decimal places) the code
    /// generator knows. Every number on the value stack is such an
    /// integer; a field loads as its digits, at its own decimal places.
    PushNum(i64),
    PushStr(usize),    // string constant pool index
    LoadVar(usize),
    StoreVar(usize),
    LoadVarS(usize, usize, usize),  // (base var id, count): subscripted load, 1-based
    StoreVarS(usize, usize, usize), // (base var id, count): subscripted store
    /// Integer arithmetic. Div truncates toward zero (the code generator
    /// scales the dividend up first, for the quotient's decimal places).
    Add,
    Sub,
    Mul,
    Div,
    /// Scale the top number by 10^k: multiply for k > 0, divide (toward
    /// zero) for k < 0.
    Scale(i32),
    Cmp(CmpOp),        // pop two, push Num(1)/Num(0)
    Jmp(usize),
    JmpT(usize),       // jump if popped != 0
    JmpF(usize),       // jump if popped == 0
    /// Pop two Num(0/1) values, push their logical AND / OR as Num(0/1).
    LAnd,
    LOr,
    /// Intrinsic functions (COMPUTE expressions)
    FnLen,
    Numval,
    FnInt,
    FnMax,
    FnMin,
    Call(usize),       // paragraph call
    Ret,               // return if called, else fall through
    DisplayVar(usize),
    DisplayVarS(usize, usize, usize), // (base var id, count): subscripted display; index on stack
    DisplayStr(usize),
    DisplayNum(i64),
    Newline,
    Halt,
    /// Print the strs message and exit(1) — runtime error
    Raise(usize),
    Cond88(usize),    // index into Compiled::cond88; pushes Num(1)/Num(0)
    StrCat { parts: Vec<StrPartDesc>, dst: usize },
    StrSplit {
        src: StrSrc,
        default_delim: StrDelim,
        dests: Vec<(usize, Option<StrDelim>)>,
        tally: Option<usize>,
        /// DELIMITED BY ALL: a run of the delimiter is one delimiter.
        all: bool,
    },
    // mode: 0 = ALL, 1 = LEADING, 2 = TRAILING
    InspectCount { v: usize, tally: usize, mode: u8, target: StrSrc },
    InspectReplace { v: usize, mode: u8, from: StrSrc, to: StrSrc },
    // ---- file I/O ----
    // `st` is the variable slot of the FD's `STATUS IS` area, or NO_STATUS
    // when the FD declared none. Runtimes store a two-char code there:
    // "00" ok, "10" end of file, "35" file not found, "30" other I/O error.
    /// Open file whose name lives at strs index `name`; handle stored in
    /// the runtime's file table slot `fidx`. mode: 0 = input, 1 = output,
    /// 2 = extend (append, creating the file if it is missing).
    OpenFile { name: usize, fidx: usize, mode: u8, st: usize },
    /// Write the `len` bytes of record variable `rec` to file slot `fidx`.
    WriteRec { fidx: usize, rec: usize, len: usize, st: usize },
    /// Read up to `len` bytes into record variable `rec` from file slot
    /// `fidx`. Pushes Num(1) on success, Num(0) at end-of-file.
    ReadRec { fidx: usize, rec: usize, len: usize, st: usize },
    CloseFile { fidx: usize },
    /// Round the top Num to a multiple of the given step (10 or 100),
    /// half away from zero — the ROUNDED clause, to the receiving field's
    /// decimal places.
    Round(i64),
    /// Copy var slot `src` into slot `dst`, converting between numeric and
    /// alphanumeric views as the declarations require. Used to keep REDEFINES
    /// overlays in sync after either alias is stored to.
    AliasCopy { src: usize, dst: usize },
    /// Byte-level REDEFINES sync: a mixed numeric/alphanumeric overlay pair
    /// shares true storage bytes (zoned or packed per the numeric member's
    /// PIC) held in the alnum member's buffer. `stored` is the slot just
    /// written: when it is the numeric member, re-encode its value into the
    /// buffer; when it is the alnum member, decode the buffer into it.
    ByteSync { g: usize, stored: usize },
    /// Reference modification: the bytes `start..start+len-1` (1-based) of
    /// a slot. The stack holds, pushed in this order, the table subscript
    /// when `sub`, the start, and the length when `len` (else to the end).
    /// LoadRef pushes the bytes as text; StoreRef pops the value below
    /// them and writes it as text, space-padded or cut to the length.
    LoadRef { base: usize, count: usize, dep: usize, sub: bool, len: bool },
    StoreRef { base: usize, count: usize, dep: usize, sub: bool, len: bool },
    /// Pop a value and DISPLAY it (no newline).
    DisplayPop,
    /// Push the address of a slot's bytes, as a raw (unscaled) Num. With
    /// `refmod` the stack holds what LoadRef takes and the address is that
    /// of the slice; else with `sub` it holds the table subscript.
    PushAddr { base: usize, count: usize, dep: usize, sub: bool, refmod: bool, len: bool },
    /// Call the C function named by strs index `name` with `nargs` 64-bit
    /// arguments popped off the stack (pushed first to last). Bit k of
    /// `refs` set: argument k is a raw address from PushAddr; else it is a
    /// scaled Num whose integer part is passed. Pushes the result as a Num;
    /// unless `wide` the result is the low 32 bits, sign-extended (an int).
    CCall { name: usize, nargs: usize, refs: u64, wide: bool },
    /// Rewrite alphanumeric slot `v` in place for an intrinsic function's
    /// result (`StrFnKind::code`): 0 = drop leading spaces and pad on the
    /// right (TRIM), 1 = upper case, 2 = lower case (ASCII letters).
    StrFn { v: usize, f: u8 },
    /// DISPLAY slot `v` without its trailing spaces (a FUNCTION TRIM result).
    DisplayTrim(usize),
    /// Pop an alphanumeric value, push its length without trailing spaces
    /// (FUNCTION STORED-CHAR-LENGTH, LENGTH of a TRIM result), scaled.
    FnTrimLen,
    /// Static call to another program unit in the same file. `target` is
    /// the first instruction of the callee (resolved at link time); `binds`
    /// pair caller slots with the callee's LINKAGE slots, positionally.
    /// Copy-in happens here; copy-back (for by-reference binds) happens at
    /// the matching Ret, which finds the binds via the shadow call frame.
    CallUnit { target: usize, binds: Vec<CallBind> },
}

/// One CALL ... USING argument binding: caller slot `src`, callee LINKAGE
/// slot `dst`. `bytes` = copy as a byte string of `len` characters instead
/// of an 8-byte numeric; `writeback` = BY REFERENCE (copy back on return)
/// vs BY CONTENT / BY VALUE (copy in only).
#[derive(Debug, Clone)]
pub struct CallBind {
    pub src: usize,
    pub dst: usize,
    pub bytes: bool,
    pub len: i64,
    pub writeback: bool,
}

/// Sentinel for "this FD has no STATUS area".
pub const NO_STATUS: usize = usize::MAX;

/// A STRING/UNSTRING/INSPECT source: a variable or a literal (strs pool index).
#[derive(Debug, Clone)]
pub enum StrSrc {
    Var(usize),
    Lit(usize),
}

/// A delimiter: SIZE (whole field), SPACE (up to first space), or a literal.
#[derive(Debug, Clone)]
pub enum StrDelim {
    Size,
    Space,
    Lit(usize), // strs pool index
}

#[derive(Debug, Clone)]
pub struct StrPartDesc {
    pub src: StrSrc,
    pub delim: Option<StrDelim>,
    /// Drop the source's trailing spaces before delimiting (a FUNCTION
    /// TRIM result).
    pub trim: bool,
}

/// Definition of an 88-level condition name.
#[derive(Debug, Clone)]
pub struct Cond88Def {
    pub parent: usize,          // variable index of the parent field
    pub any: bool,              // VALUE ANY -> always true
    pub lo: i64,                // numeric lower bound (scaled)
    pub hi: i64,                // numeric upper bound (scaled)
    pub sval: Option<usize>,    // string equality value (strs pool index)
}

#[derive(Debug, Clone)]
pub struct VarDecl {
    pub name: String,
    pub alnum: bool,
    pub int_digits: i32,
    pub len: i32,
    pub dec_digits: i32,
    pub init: Option<Item>,
    /// REDEFINES partner slot (set on both sides of the pair).
    pub link: Option<usize>,
    /// PIC carried a leading S — drives negative overpunch encoding.
    pub signed: bool,
    /// USAGE COMP-3 / PACKED-DECIMAL.
    pub comp3: bool,
    /// Byte-group index (into `Compiled::byte_groups`) when this slot is a
    /// member of a mixed numeric/alphanumeric REDEFINES overlay.
    pub bgroup: Option<usize>,
    /// Where the slot's bytes are in the VM's storage, and how many.
    pub off: usize,
    pub size: usize,
    /// How a numeric slot's value is laid out in those bytes.
    pub usage: Usage,
    /// Storage bytes a binary USAGE fixes (0: from the digits).
    pub bin_bytes: i32,
    /// A group item: an alphanumeric view of its subordinate items' bytes.
    pub group: bool,
    /// An element of a table whose OCCURS is on a group above it (a table
    /// of records).
    pub in_record_table: bool,
    /// The item, or a group above it, REDEFINES another: its bytes are
    /// that item's, so it takes no initial value of its own.
    pub redef: bool,
    /// A hidden FUNCTION TRIM result: DISPLAY, STRING and LENGTH see it
    /// without its trailing spaces.
    pub rtrim: bool,
    /// A Display or Packed item kept as a machine integer in the machine's
    /// byte order, because nothing looks at its digits (`crate::keep`).
    pub kept: bool,
}

/// A byte-level REDEFINES group: a numeric member and an alphanumeric
/// member overlaying the same storage. The numeric member's value lives in
/// the alnum member's buffer as true bytes — zoned decimal (ASCII digits,
/// negative overpunch) or packed decimal (COMP-3 nibbles) per the numeric
/// member's PIC. The two stay in sync via `Ins::ByteSync` after stores.
#[derive(Debug, Clone)]
pub struct ByteGroup {
    pub num: usize,
    pub alnum: usize,
    /// total PIC digits of the numeric member (integer + decimal places)
    pub ndigits: i32,
    pub dec: i32,
    pub signed: bool,
    pub comp3: bool,
    /// buffer size in bytes: max of the encoding's byte length and the alnum field's length
    pub buf_len: i32,
}

impl ByteGroup {
    pub fn spec(&self) -> crate::bytes::NumSpec {
        crate::bytes::NumSpec { ndigits: self.ndigits, dec: self.dec, signed: self.signed, comp3: self.comp3 }
    }
}

impl VarDecl {
    /// Numeric encoding parameters for this slot (meaningful on numeric
    /// members of byte-level REDEFINES groups).
    pub fn spec(&self) -> crate::bytes::NumSpec {
        crate::bytes::NumSpec { ndigits: self.int_digits + self.dec_digits,
                                dec: self.dec_digits, signed: self.signed, comp3: self.comp3 }
    }

    /// A slot that no storage layout has placed (hidden counters): its own
    /// bytes at the end of storage, sized by `CG::add_hidden_var`.
    pub fn hidden(name: String, int_digits: i32) -> VarDecl {
        VarDecl {
            name,
            alnum: false,
            int_digits,
            dec_digits: 0,
            len: int_digits + 2,
            init: None,
            link: None,
            signed: false,
            comp3: false,
            bgroup: None,
            off: 0,
            size: int_digits.max(1) as usize,
            usage: Usage::Display,
            bin_bytes: 0,
            group: false,
            in_record_table: false,
            redef: false,
            rtrim: false,
            kept: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Compiled {
    pub ins: Vec<Ins>,
    /// Source line for each instruction (parallel to `ins`); 0 = unknown.
    pub lines: Vec<u32>,
    pub strs: Vec<String>,
    pub vars: Vec<VarDecl>,
    pub cond88: Vec<Cond88Def>,
    /// Byte-level REDEFINES groups (mixed numeric/alnum overlays).
    pub byte_groups: Vec<ByteGroup>,
    /// Var slot of the entry unit's RETURN-CODE: its value at the end of
    /// the run is the process exit status.
    pub return_code: Option<usize>,
    /// strs-pool indices holding true raw bytes (hex literals X'..'): the VM
    /// travels them as chars-as-bytes; native stores them raw in the pool.
    pub hexstrs: HashMap<usize, Vec<u8>>,
    /// Bytes of storage every slot's `off`/`size` falls within (the VM's).
    pub mem_size: usize,
    /// Why the native backend can't compile this program yet, if it can't:
    /// it keeps one value per slot, so group items and tables of records,
    /// which share bytes, run on the VM only.
    pub native_blocker: Option<String>,
    /// Per file slot: ORGANIZATION IS LINE SEQUENTIAL. Such a file's
    /// record is a line: written without its trailing spaces and ended by
    /// a line feed, read up to one (a carriage return before it dropped)
    /// and padded with spaces.
    pub line_files: Vec<bool>,
    /// Per file slot: the slot of its `RECORD VARYING ... DEPENDING ON`
    /// item. Such a file's record goes after a 4-byte length (2 bytes,
    /// big-endian, then 2 zero bytes) and is as long as the item says; a
    /// READ sets the item to the record's length.
    pub var_files: Vec<Option<usize>>,
    /// PROGRAM COLLATING SEQUENCE: the weight of each byte when text is
    /// compared for order (equal text is equal either way).
    pub collate: Option<Vec<u8>>,
    /// Per instruction: for a `Call` or `CallUnit`, the index of the `Ret`
    /// that ends what it runs: the performed paragraph's last `Ret` (the
    /// THRU paragraph's for PERFORM ... THRU), or a CALLed unit's last
    /// paragraph's. `NO_END` elsewhere, and where that `Ret` can't be
    /// reached (the code never returns that way).
    pub ends_at: Vec<usize>,
    /// Per instruction: this `Ret` ends a paragraph. It returns only when
    /// the innermost active PERFORM or CALL ends here (`ends_at` of its
    /// target); otherwise control falls through into the next paragraph,
    /// as after a GO TO out of a performed paragraph. A `Ret` that is not
    /// a paragraph end (GOBACK, EXIT PROGRAM) returns from whatever is
    /// innermost.
    pub is_end: Vec<bool>,
}

/// `Compiled::ends_at` of an instruction no call starts at.
pub const NO_END: usize = usize::MAX;

#[derive(Debug, Clone)]
enum Target { Label(usize), Para(String), Unit(usize) }

struct CG {
    pub strs: Vec<String>,
    /// raw bytes for hex-literal pool entries (parallel to `strs`)
    hexstrs: HashMap<usize, Vec<u8>>,
    /// PROGRAM-ID of every unit in the file (for CALL name resolution).
    unit_ids: Vec<String>,
    /// LINKAGE parameter slots of every unit, in declaration order.
    unit_linkage: Vec<Vec<usize>>,
    /// true while codegenning the entry unit: GOBACK there ends the run,
    /// in any other unit it returns to the caller
    in_entry: bool,
    var_index: HashMap<String, usize>,
    /// Bytes of storage laid out so far (hidden slots go after the data).
    mem_size: usize,
    groups: HashMap<String, (usize, usize, usize, Vec<usize>)>, // OCCURS name -> (base var id, total count, dep var, dims)
    cond_index: HashMap<String, usize>,
    cond88_defs: Vec<Cond88Def>,
    var_decls: Vec<VarDecl>,
    para_map: HashMap<String, usize>,
    file_index: HashMap<String, usize>,  // FD name -> file table slot
    rec_file: HashMap<String, usize>,    // record name -> owning file slot
    file_status: HashMap<usize, usize>,  // file slot -> STATUS area var slot
    file_path: HashMap<usize, String>,   // file slot -> ASSIGN TO name
    // current paragraph being generated
    pub ins: Vec<Ins>,
    /// Parallel to `ins`: source line recorded at emit time.
    pub lines: Vec<u32>,
    /// Line of the statement currently being generated.
    pub cur_line: u32,
    fixups: Vec<(usize, Target)>,          // (local ins index, target)
    label_defs: HashMap<usize, (usize, usize)>, // label -> (para idx, local pos)
    cur_par: usize,
    next_label: usize,
    /// Label of the current paragraph's trailing Ret, allocated by the
    /// first `EXIT PARAGRAPH` in it and placed when the paragraph ends.
    para_exit: Option<usize>,
    /// Enclosing inline PERFORM loops, innermost last:
    /// (next-iteration label, loop-end label) for EXIT PERFORM [CYCLE].
    loop_stack: Vec<(usize, usize)>,
    // completed paragraphs: (ins, lines, fixups)
    done: Vec<(Vec<Ins>, Vec<u32>, Vec<(usize, Target)>)>, // fixup: (par, local, target)
    /// PERFORM ... THRU calls in the current paragraph: (local index of the
    /// Call, last paragraph); `done_thru` per completed paragraph.
    thru: Vec<(usize, String)>,
    done_thru: Vec<Vec<(usize, String)>>,
}

/// A numeric literal as DISPLAY shows it: its digits, a point before its
/// decimal places, a leading `-` when negative.
fn dec_text(d: Dec) -> String {
    let a = d.m.unsigned_abs().to_string();
    let s = d.s.max(0) as usize;
    let a = if a.len() <= s { format!("{}{}", "0".repeat(s + 1 - a.len()), a) } else { a };
    let (ip, fp) = a.split_at(a.len() - s);
    let sign = if d.m < 0 { "-" } else { "" };
    if s == 0 { format!("{}{}", sign, ip) } else { format!("{}{}.{}", sign, ip, fp) }
}

/// The digits a number on the value stack can have, at most.
pub const MAX_DIGITS: i32 = 18;
/// Decimal places FUNCTION NUMVAL gives (`Ins::Numval`).
pub const NUMVAL_PLACES: i32 = 6;

/// What the code generator knows of a number it pushes: its integer
/// digits (at most) and its decimal places (exactly).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NT {
    pub i: i32,
    pub s: i32,
}

impl NT {
    const WHOLE: NT = NT { i: MAX_DIGITS, s: 0 };
    fn of(d: &VarDecl) -> NT {
        NT { i: d.int_digits.clamp(0, MAX_DIGITS), s: d.dec_digits.max(0) }
    }
    fn lit(d: Dec) -> NT {
        NT { i: d.int_digits(), s: d.s }
    }
}

impl CG {
    /// Bring the number on top of the stack from scale `from` to `to`.
    fn rescale(&mut self, from: i32, to: i32) {
        if from != to {
            self.emit(Ins::Scale(to - from));
        }
    }

    fn push_dec(&mut self, d: Dec) -> NT {
        self.emit(Ins::PushNum(d.m));
        NT::lit(d)
    }

    /// The type `gen_expr(e)` gives, without generating anything.
    fn expr_nt(&self, e: &Expr) -> Result<NT, String> {
        Ok(match e {
            Expr::Num(d) => NT::lit(*d),
            Expr::Var(v) | Expr::Subscript { name: v, .. } => {
                let d = &self.var_decls[self.var_id(v)?];
                if d.alnum { NT::WHOLE } else { NT::of(d) }
            }
            Expr::Bin { op, lhs, rhs } => {
                let (a, b) = (self.expr_nt(lhs)?, self.expr_nt(rhs)?);
                bin_nt(*op, a, b).0
            }
            Expr::Call { name, args } => match name.as_str() {
                "NUMVAL" => NT { i: MAX_DIGITS - NUMVAL_PLACES, s: NUMVAL_PLACES },
                "LENGTH" | "STORED-CHAR-LENGTH" => NT { i: 9, s: 0 },
                "INTEGER" | "INTEGER-PART" => {
                    let a = self.expr_nt(args.first().ok_or("function needs an argument")?)?;
                    NT { i: a.i, s: 0 }
                }
                "ABS" | "MAX" | "MIN" => {
                    let mut t = NT { i: 0, s: 0 };
                    for a in args {
                        let x = self.expr_nt(a)?;
                        t = NT { i: t.i.max(x.i), s: t.s.max(x.s) };
                    }
                    t
                }
                // REM, MOD, SUM, MEAN are generated as expressions
                _ => self.expr_nt(&fn_expr(name, args)?)?,
            },
        })
    }

    /// Generate `e` at scale `s` (truncated, or zero-extended).
    fn gen_expr_at(&mut self, e: &Expr, s: i32) -> Result<(), String> {
        let t = self.gen_expr(e)?;
        self.rescale(t.s, s);
        Ok(())
    }

    /// Generate `e` as a whole number (a subscript, a count, a length).
    fn gen_int(&mut self, e: &Expr) -> Result<(), String> {
        self.gen_expr_at(e, 0)
    }

    /// The type `push_item(it)` gives; None for text.
    fn item_nt(&self, it: &Item) -> Option<NT> {
        match it {
            Item::Num(d) => Some(NT::lit(*d)),
            Item::Var(v) | Item::Sub(v, _) => {
                let d = &self.var_decls[*self.var_index.get(v.as_str())?];
                (!d.alnum).then(|| NT::of(d))
            }
            Item::Str(_) | Item::Hex(_) | Item::RefMod(_) => None,
        }
    }

    fn emit(&mut self, i: Ins) {
        self.ins.push(i);
        self.lines.push(self.cur_line);
    }
    fn here(&self) -> usize {
        self.ins.len()
    }
    fn new_label(&mut self) -> usize {
        let l = self.next_label;
        self.next_label += 1;
        self.label_defs.insert(l, (self.cur_par, self.here()));
        l
    }
    fn jmp(&mut self, t: Target) {
        let idx = self.here();
        self.emit(Ins::Jmp(0));
        self.fixups.push((idx, t));
    }
    fn jmp_op(&mut self, op: impl Fn(usize) -> Ins, t: Target) {
        let idx = self.here();
        self.emit(op(0));
        self.fixups.push((idx, t));
    }

    /// Emit code that pushes the flat 1-based index for a subscripted
    /// access. Single-dimension tables take the direct path; nested
    /// (multi-dimensional) tables get per-dimension bounds checks and a
    /// composite index `1 + sum_j (idx_j - 1) * stride_j`, all in the
    /// scaled x100 arithmetic the runtime uses. Returns the
    /// (base var id, total count, dep var) for the subscripted opcode.
    fn gen_subscript(
        &mut self,
        name: &str,
        indexes: &[Expr],
    ) -> Result<(usize, usize, usize), String> {
        let (base, count, dep, dims) = self
            .groups
            .get(name)
            .cloned()
            .ok_or_else(|| format!("'{}' is not an OCCURS table", name))?;
        if indexes.len() == 1 {
            self.gen_int(&indexes[0])?;
            return Ok((base, count, dep));
        }
        if dims.len() != indexes.len() {
            return Err(format!(
                "'{}' has {} OCCURS dimension(s) but {} subscript(s) given",
                name,
                dims.len(),
                indexes.len()
            ));
        }
        // per-dimension bounds checks: each subscript must be 1..=dim
        let mut patch: Vec<usize> = Vec::new();
        for j in 0..indexes.len() {
            self.gen_int(&indexes[j])?;
            self.emit(Ins::PushNum(1));
            self.emit(Ins::Sub); // idx - 1
            self.emit(Ins::PushNum(0));
            self.emit(Ins::Cmp(CmpOp::Lt));
            self.emit(Ins::JmpT(0));
            patch.push(self.here() - 1);
            self.gen_int(&indexes[j])?;
            self.emit(Ins::PushNum(dims[j] as i64));
            self.emit(Ins::Cmp(CmpOp::Gt));
            self.emit(Ins::JmpT(0));
            patch.push(self.here() - 1);
        }
        // composite flat index
        for j in 0..indexes.len() {
            let stride: i64 = dims[j + 1..].iter().map(|d| *d as i64).product();
            self.gen_int(&indexes[j])?;
            self.emit(Ins::PushNum(1));
            self.emit(Ins::Sub);
            if stride != 1 {
                self.emit(Ins::PushNum(stride));
                self.emit(Ins::Mul);
            }
            if j > 0 {
                self.emit(Ins::Add);
            }
        }
        self.emit(Ins::PushNum(1));
        self.emit(Ins::Add);
        let jmp = self.here();
        self.emit(Ins::Jmp(0));
        let err_label = self.new_label(); // records the Raise position
        self.emit(Ins::Raise(0)); // strs[0] = "subscript out of range"
        let cont_label = self.new_label(); // records the position after Raise
        self.fixups.push((jmp, Target::Label(cont_label)));
        for p in patch {
            self.fixups.push((p, Target::Label(err_label)));
        }
        Ok((base, count, dep))
    }

    fn var_id(&self, name: &str) -> Result<usize, String> {
        self.var_index
            .get(name)
            .copied()
            .ok_or_else(|| format!("undefined data item '{}'", name))
    }

    /// Seed for ADD/SUBTRACT chains: the TO/FROM variable, or zero for
    /// the bare GIVING form (`ADD a b GIVING c` => c = a + b).
    fn gen_arith_seed(&mut self, base: &Option<String>) -> Result<NT, String> {
        Ok(match base {
            Some(b) => {
                let bd = self.var_id(b)?;
                self.emit(Ins::LoadVar(bd));
                NT::of(&self.var_decls[bd])
            }
            None => self.push_dec(Dec::ZERO),
        })
    }

    /// An unsigned DISPLAY numeric item, plain and whole: its bytes are
    /// its digits, which is what it is as alphanumeric (moved to or
    /// compared with text).
    fn digits_item(&self, it: &Item) -> Option<usize> {
        let Item::Var(v) = it else { return None };
        let id = *self.var_index.get(v.as_str())?;
        let d = &self.var_decls[id];
        (!d.alnum && !d.group && !d.signed && d.usage == Usage::Display && !d.comp3
            && d.bgroup.is_none() && d.size > 0).then_some(id)
    }

    /// Push a numeric item's digits, as text.
    fn push_digits(&mut self, id: usize) {
        self.emit(Ins::PushNum(1));
        self.emit(Ins::LoadRef { base: id, count: 1, dep: usize::MAX, sub: false, len: false });
    }

    /// Is this an alphanumeric operand (a literal or an alphanumeric item)?
    fn is_text(&self, it: &Item) -> bool {
        match it {
            Item::Str(_) | Item::Hex(_) | Item::RefMod(_) => true,
            Item::Var(v) | Item::Sub(v, _) => self.var_index.get(v.as_str())
                .is_some_and(|&i| self.var_decls[i].alnum),
            Item::Num(_) => false,
        }
    }

    /// Push an operand: a number (of the type returned) or text (None).
    fn push_item(&mut self, it: &Item) -> Result<Option<NT>, String> {
        match it {
            Item::Num(n) => {
                self.push_dec(*n);
            }
            Item::Str(s) => {
                let idx = self.strs.len();
                self.strs.push(s.clone());
                self.emit(Ins::PushStr(idx));
            }
            Item::Hex(_) => {
                let idx = self.const_lit(it);
                self.emit(Ins::PushStr(idx));
            }
            Item::Var(v) => {
                let id = self.var_id(v)?;
                self.emit(Ins::LoadVar(id));
            }
            Item::Sub(name, indexes) => {
                let (base, count, dep) = self.gen_subscript(name, indexes)?;
                self.emit(Ins::LoadVarS(base, count, dep));
            }
            Item::RefMod(r) => {
                let (base, count, dep, sub, len) =
                    self.gen_refmod(&r.name, &r.subs, &r.start, &r.len)?;
                self.emit(Ins::LoadRef { base, count, dep, sub, len });
            }
        }
        Ok(self.item_nt(it))
    }

    /// Push an operand; a number at scale `s`.
    fn push_item_at(&mut self, it: &Item, s: i32) -> Result<(), String> {
        if let Some(t) = self.push_item(it)? {
            self.rescale(t.s, s);
        }
        Ok(())
    }

    /// Push what LoadRef/StoreRef take: the subscript (when the item is
    /// subscripted), the start and the length (when given).
    /// A CALL of a C function: push every argument, call, and store the
    /// result in the RETURNING item, or in RETURN-CODE without one.
    fn gen_ccall(
        &mut self,
        name: &str,
        cargs: &[CArg],
        returning: &Option<String>,
    ) -> Result<(), String> {
        if cargs.len() > 8 {
            return Err(format!("CALL '{}': a C function takes at most 8 arguments here", name));
        }
        let mut refs = 0u64;
        for (k, a) in cargs.iter().enumerate() {
            match a {
                CArg::Value(e) => self.gen_int(e)?,
                CArg::Ref { name: n, subs, refmod } => {
                    refs |= 1 << k;
                    match refmod {
                        Some((start, len)) => {
                            let (base, count, dep, sub, len) = self.gen_refmod(n, subs, start, len)?;
                            self.emit(Ins::PushAddr { base, count, dep, sub, refmod: true, len });
                        }
                        None => match subs {
                            Some(idxs) => {
                                let (base, count, dep) = self.gen_subscript(n, idxs)?;
                                self.emit(Ins::PushAddr { base, count, dep, sub: true, refmod: false, len: false });
                            }
                            None => {
                                let base = self.var_id(n)?;
                                self.emit(Ins::PushAddr { base, count: 1, dep: usize::MAX, sub: false, refmod: false, len: false });
                            }
                        },
                    }
                }
                CArg::Bad(e) => return Err(format!("CALL '{}': argument {}: {}", name, k + 1, e)),
            }
        }
        let dst = match returning {
            Some(r) => self.var_id(r)?,
            None => self.var_id("RETURN-CODE")?,
        };
        let d = &self.var_decls[dst];
        if d.alnum {
            return Err(format!("CALL '{}': RETURNING item {} must be numeric", name, d.name));
        }
        // an 8-byte binary item, or one with more than 9 digits, takes all
        // 64 bits of the result; anything else takes the C int
        let wide = returning.is_some() && (d.int_digits > 9 || (d.bin_bytes == 8));
        let idx = self.strs.len();
        self.strs.push(name.to_string());
        self.emit(Ins::CCall { name: idx, nargs: cargs.len(), refs, wide });
        self.emit_store(dst, false, Some(NT::WHOLE))?;
        Ok(())
    }

    fn gen_refmod(
        &mut self,
        name: &str,
        subs: &Option<Vec<Expr>>,
        start: &Expr,
        len: &Option<Expr>,
    ) -> Result<(usize, usize, usize, bool, bool), String> {
        let (base, count, dep, sub) = match subs {
            Some(idxs) => {
                let (b, c, d) = self.gen_subscript(name, idxs)?;
                (b, c, d, true)
            }
            None => (self.var_id(name)?, 1, usize::MAX, false),
        };
        self.gen_int(start)?;
        if let Some(l) = len {
            self.gen_int(l)?;
        }
        Ok((base, count, dep, sub, len.is_some()))
    }

    /// Generate `e`: push its value, as an integer of the type returned.
    fn gen_expr(&mut self, e: &Expr) -> Result<NT, String> {
        match e {
            Expr::Num(n) => Ok(self.push_dec(*n)),
            Expr::Subscript { name, indexes } => {
                let (base, count, dep) = self.gen_subscript(name, indexes)?;
                self.emit(Ins::LoadVarS(base, count, dep));
                self.expr_nt(e)
            }
            Expr::Var(v) => {
                let id = self.var_id(v)?;
                self.emit(Ins::LoadVar(id));
                self.expr_nt(e)
            }
            Expr::Call { name, args } => {
                let one = |args: &[Expr]| -> Result<Expr, String> {
                    match args {
                        [a] => Ok(a.clone()),
                        _ => Err(format!("{} takes exactly 1 argument", name)),
                    }
                };
                match name.as_str() {
                    "NUMVAL" => {
                        self.gen_expr(&one(args)?)?;
                        self.emit(Ins::Numval);
                    }
                    "INTEGER-PART" => {
                        let t = self.gen_expr(&one(args)?)?;
                        self.rescale(t.s, 0);
                    }
                    "INTEGER" => {
                        // the greatest integer not above x: q = INTEGER-PART(x),
                        // less 1 when x is below q (negative with a fraction)
                        let x = one(args)?;
                        let t = self.gen_expr(&x)?;
                        self.rescale(t.s, 0);
                        self.gen_expr(&x)?;
                        self.gen_expr(&x)?;
                        self.rescale(t.s, 0);
                        self.rescale(0, t.s);
                        self.emit(Ins::Cmp(CmpOp::Lt));
                        self.emit(Ins::Sub);
                    }
                    "LENGTH" | "STORED-CHAR-LENGTH" => {
                        let a = one(args)?;
                        self.gen_expr(&a)?;
                        // LENGTH of a FUNCTION TRIM result is its length
                        // without the padding of its hidden item
                        let trimmed = matches!(&a, Expr::Var(v)
                            if self.var_index.get(v).is_some_and(|&i| self.var_decls[i].rtrim));
                        self.emit(if name == "LENGTH" && !trimmed { Ins::FnLen } else { Ins::FnTrimLen });
                    }
                    "ABS" => {
                        // ABS(x) = MAX(x, 0 - x)
                        let x = one(args)?;
                        let neg = Expr::Bin { op: '-', lhs: Box::new(Expr::Num(Dec::ZERO)), rhs: Box::new(x.clone()) };
                        let t = self.expr_nt(e)?;
                        self.gen_expr_at(&x, t.s)?;
                        self.gen_expr_at(&neg, t.s)?;
                        self.emit(Ins::FnMax);
                    }
                    "MAX" | "MIN" => {
                        if args.len() < 2 {
                            return Err(format!("{} takes at least 2 arguments", name));
                        }
                        let t = self.expr_nt(e)?;
                        self.gen_expr_at(&args[0], t.s)?;
                        for a in &args[1..] {
                            self.gen_expr_at(a, t.s)?;
                            self.emit(if name == "MAX" { Ins::FnMax } else { Ins::FnMin });
                        }
                    }
                    _ => return self.gen_expr(&fn_expr(name, args)?),
                }
                self.expr_nt(e)
            }
            Expr::Bin { op, lhs, rhs } => {
                let (a, b) = (self.expr_nt(lhs)?, self.expr_nt(rhs)?);
                let (t, sa, sb) = bin_nt(*op, a, b);
                self.gen_expr_at(lhs, sa)?;
                self.gen_expr_at(rhs, sb)?;
                match op {
                    '+' => self.emit(Ins::Add),
                    '-' => self.emit(Ins::Sub),
                    '*' => self.emit(Ins::Mul),
                    '/' => self.emit(Ins::Div),
                    _ => return Err(format!("bad operator {}", op)),
                };
                Ok(t)
            }
        }
    }

    fn gen_cond(&mut self, c: &Cond) -> Result<(), String> {
        match c {
            Cond::Cmp { lhs, op, rhs } => {
                // numbers compare at one scale; a number compared with
                // text compares as its digits
                let s = match (self.item_nt(lhs), self.item_nt(rhs)) {
                    (Some(a), Some(b)) => a.s.max(b.s),
                    _ => 0,
                };
                for (a, b) in [(lhs, rhs), (rhs, lhs)] {
                    match self.digits_item(a) {
                        Some(id) if self.is_text(b) => self.push_digits(id),
                        _ => self.push_item_at(a, s)?,
                    }
                }
                self.emit(Ins::Cmp(*op));
            }
            Cond::CmpExpr { lhs, op, rhs } => {
                let s = self.expr_nt(lhs)?.s.max(self.expr_nt(rhs)?.s);
                self.gen_expr_at(lhs, s)?;
                self.gen_expr_at(rhs, s)?;
                self.emit(Ins::Cmp(*op));
            }
            Cond::Test { item, not } => self.gen_test(item, *not)?,
            // Negate the 0/1 result: (inner == 0)
            Cond::Not(c) => {
                self.gen_cond(c)?;
                self.emit(Ins::PushNum(0));
                self.emit(Ins::Cmp(CmpOp::Eq));
            }
            // Both sides are evaluated and combined with a logic op. COBOL
            // conditions here are side-effect-free comparisons/truth tests,
            // so short-circuiting would only be an optimization; evaluating
            // both keeps the value stack depth uniform on every path, which
            // the native backend's linear stack model requires.
            Cond::And(a, b) => {
                self.gen_cond(a)?;
                self.gen_cond(b)?;
                self.emit(Ins::LAnd);
            }
            Cond::Or(a, b) => {
                self.gen_cond(a)?;
                self.gen_cond(b)?;
                self.emit(Ins::LOr);
            }
        }
        Ok(())
    }

    /// Emit code that pushes Num(1)/Num(0) truthiness of `item`.
    fn gen_test(&mut self, item: &Item, not: bool) -> Result<(), String> {
        match item {
            Item::Var(name) => {
                let idx = self
                    .cond_index
                    .get(name)
                    .copied()
                    .ok_or_else(|| format!("'{}' is not a condition name", name))?;
                self.emit(Ins::Cond88(idx));
            }
            Item::Num(n) => self.emit(Ins::PushNum(if n.m != 0 { 1 } else { 0 })),
            Item::Str(s) => {
                self.emit(Ins::PushNum(if !s.trim_end().is_empty() { 1 } else { 0 }))
            }
            Item::Hex(b) => {
                self.emit(Ins::PushNum(if b.iter().any(|&c| c != b' ') { 1 } else { 0 }))
            }
            Item::Sub(..) | Item::RefMod(_) => {
                return Err("subscripted item is not valid in a condition".into())
            }
        }
        if not {
            self.invert()?;
        }
        Ok(())
    }

    /// NOT the flag on top of the stack: NOT x  <=>  x == 0
    fn invert(&mut self) -> Result<(), String> {
        self.emit(Ins::PushNum(0));
        self.emit(Ins::Cmp(CmpOp::Eq));
        Ok(())
    }

    fn operand_nt(&self, op: &Operand) -> Result<NT, String> {
        Ok(match op {
            Operand::Num(n) => NT::lit(*n),
            Operand::Var(v) => NT::of(&self.var_decls[self.var_id(v)?]),
        })
    }

    /// Push an arithmetic operand at scale `s`.
    fn push_operand_at(&mut self, op: &Operand, s: i32) -> Result<(), String> {
        let t = match op {
            Operand::Num(n) => self.push_dec(*n),
            Operand::Var(v) => {
                let id = self.var_id(v)?;
                self.emit(Ins::LoadVar(id));
                NT::of(&self.var_decls[id])
            }
        };
        self.rescale(t.s, s);
        Ok(())
    }

    fn operand_expr(op: &Operand) -> Expr {
        match op {
            Operand::Num(n) => Expr::Num(*n),
            Operand::Var(v) => Expr::Var(v.clone()),
        }
    }

    fn str_src(&mut self, it: &Item) -> Result<StrSrc, String> {
        match it {
            Item::Var(v) => Ok(StrSrc::Var(self.var_id(v)?)),
            Item::Str(s) => {
                let idx = self.strs.len();
                self.strs.push(s.clone());
                Ok(StrSrc::Lit(idx))
            }
            Item::Hex(_) => Ok(StrSrc::Lit(self.const_lit(it))),
            Item::Num(_) | Item::Sub(..) => {
                Err("STRING/UNSTRING source must be alphanumeric".into())
            }
            Item::RefMod(_) => {
                Err("a reference-modified STRING/UNSTRING source is not supported".into())
            }
        }
    }

    fn delim_desc(&mut self, d: &Option<Delim>) -> Result<StrDelim, String> {
        match d {
            None | Some(Delim::Size) => Ok(StrDelim::Size),
            Some(Delim::Space) => Ok(StrDelim::Space),
            Some(Delim::Lit(s)) => {
                let idx = self.strs.len();
                self.strs.push(s.clone());
                Ok(StrDelim::Lit(idx))
            }
        }
    }

    fn gen_stmts(&mut self, stmts: &[Stmt], lines: &[u32]) -> Result<(), String> {
        for (k, s) in stmts.iter().enumerate() {
            if let Some(&ln) = lines.get(k) {
                self.cur_line = ln;
            }
            self.gen_stmt(s)?;
        }
        Ok(())
    }

    /// Register a literal (string, or hex bytes as chars-as-bytes) in the
    /// constant pool. Hex literals additionally record their raw bytes in
    /// `hexstrs` so both backends present the true storage bytes.
    fn const_lit(&mut self, it: &Item) -> usize {
        match it {
            Item::Str(s) => { let idx = self.strs.len(); self.strs.push(s.clone()); idx }
            Item::Hex(b) => {
                let s: String = b.iter().map(|&c| c as char).collect();
                let idx = self.strs.len();
                self.strs.push(s);
                self.hexstrs.insert(idx, b.clone());
                idx
            }
            _ => unreachable!("const_lit called with a non-literal item"),
        }
    }

    fn add_hidden_var(&mut self, mut decl: VarDecl) -> usize {
        let id = self.var_decls.len();
        decl.off = self.mem_size;
        self.mem_size += decl.size;
        self.var_index.insert(decl.name.clone(), id);
        self.var_decls.push(decl);
        id
    }

    /// Propagate a store into slot `slot` to its REDEFINES partner, if any.
    /// Byte-level overlay pairs sync through their shared storage bytes;
    /// same-kind pairs use a straight converting copy.
    fn emit_alias(&mut self, slot: usize) {
        if let Some(g) = self.var_decls[slot].bgroup {
            self.emit(Ins::ByteSync { g, stored: slot });
        } else if let Some(partner) = self.var_decls[slot].link {
            self.emit(Ins::AliasCopy { src: slot, dst: partner });
        }
    }

    /// Store the top-of-stack value into slot `d`. Applies ROUNDED first
    /// (round to a multiple of the receiving field's last decimal step,
    /// half away from zero) and keeps any REDEFINES partner slot in sync.
    /// Not applied to subscripted stores (REDEFINES on tables is rejected
    /// at compile time anyway).
    /// Store what is on top of the stack (of type `t`, None for text) in
    /// `name`, subscripted or not.
    fn store_to(&mut self, name: &str, sub: &Option<Vec<Expr>>, rounded: bool,
                t: Option<NT>) -> Result<(), String> {
        match sub {
            Some(idxs) => {
                let base = self.groups.get(name).map(|g| g.0)
                    .ok_or_else(|| format!("'{}' is not an OCCURS table", name))?;
                self.fit_to(base, rounded, t);
                let (base, count, dep) = self.gen_subscript(name, idxs)?;
                self.emit(Ins::StoreVarS(base, count, dep));
                Ok(())
            }
            None => {
                let d = self.var_id(name)?;
                self.emit_store(d, rounded, t)
            }
        }
    }

    fn emit_store(&mut self, d: usize, rounded: bool, t: Option<NT>) -> Result<(), String> {
        self.fit_to(d, rounded, t);
        self.emit(Ins::StoreVar(d));
        self.emit_alias(d);
        Ok(())
    }

    /// Bring a number of type `t` on top of the stack to what slot `d`
    /// stores: its decimal places (ROUNDED: half away from zero), or for an
    /// alphanumeric item its integer part. Text (None) goes as it is.
    fn fit_to(&mut self, d: usize, rounded: bool, t: Option<NT>) {
        let Some(t) = t else { return };
        let dd = &self.var_decls[d];
        let dec = if dd.alnum { 0 } else { dd.dec_digits.max(0) };
        if rounded && t.s > dec {
            self.emit(Ins::Round(pow10(t.s - dec)));
        }
        self.rescale(t.s, dec);
    }

    /// The COMPUTEs in `body`, each result checked against its item's
    /// PICTURE before it is stored; then ON SIZE ERROR (`on`) or NOT ON
    /// SIZE ERROR (`not_on`).
    fn gen_size_checked(&mut self, body: &[Stmt], on: &[Stmt], not_on: &[Stmt]) -> Result<(), String> {
        let mut fd = VarDecl::hidden(format!("__sze{}", self.var_decls.len()), 1);
        fd.len = 1;
        let flag = self.add_hidden_var(fd);
        self.emit(Ins::PushNum(0));
        self.emit(Ins::StoreVar(flag));
        for st in body {
            let Stmt::Compute { var, sub, expr, rounded } = st else {
                self.gen_stmts(std::slice::from_ref(st), &[])?;
                continue;
            };
            let d = self.var_id(var)?;
            let dd = self.var_decls[d].clone();
            let (int, dec) = (dd.int_digits.max(0), dd.dec_digits.max(0));
            if dd.alnum || int + dec >= MAX_DIGITS {
                // nothing an 18-digit result holds is too large for it
                self.gen_stmts(std::slice::from_ref(st), &[])?;
                continue;
            }
            let mut td = VarDecl::hidden(format!("__szt{}", self.var_decls.len()), MAX_DIGITS - dec);
            td.dec_digits = dec;
            td.signed = true;
            td.len = MAX_DIGITS;
            td.size = MAX_DIGITS as usize;
            let tv = self.add_hidden_var(td.clone());
            let t = self.gen_expr(expr)?;
            self.emit_store(tv, *rounded, Some(t))?;
            // |t| >= 10^int doesn't fit
            let lim = pow10(int + dec);
            let big = Cond::Or(
                Box::new(Cond::Cmp { lhs: Item::Var(td.name.clone()), op: CmpOp::Ge,
                                     rhs: Item::Num(Dec { m: lim, s: dec }) }),
                Box::new(Cond::Cmp { lhs: Item::Var(td.name.clone()), op: CmpOp::Le,
                                     rhs: Item::Num(Dec { m: -lim, s: dec }) }));
            self.gen_cond(&big)?;
            let lok = self.next_label;
            self.next_label += 1;
            let lnext = self.next_label;
            self.next_label += 1;
            self.jmp_op(Ins::JmpF, Target::Label(lok));
            self.emit(Ins::PushNum(1));
            self.emit(Ins::StoreVar(flag));
            self.jmp(Target::Label(lnext));
            self.label_defs.insert(lok, (self.cur_par, self.here()));
            self.emit(Ins::LoadVar(tv));
            self.store_to(var, sub, false, Some(NT { i: MAX_DIGITS - dec, s: dec }))?;
            self.label_defs.insert(lnext, (self.cur_par, self.here()));
        }
        let fname = self.var_decls[flag].name.clone();
        self.gen_stmts(&[Stmt::If {
            cond: Cond::Cmp { lhs: Item::Var(fname), op: CmpOp::Eq, rhs: Item::Num(Dec::int(1)) },
            then_body: on.to_vec(),
            else_body: not_on.to_vec(),
        }], &[])?;
        Ok(())
    }

    /// `dst = e` rounded by `mode` to dst's decimal places: the value t, at
    /// k more places than dst has, is q = t truncated to dst's places,
    /// adjusted by one of dst's units the way the mode says.
    fn gen_round_store(&mut self, e: &Expr, dst: &str, mode: RoundMode) -> Result<(), String> {
        let d = self.var_id(dst)?;
        let dec = self.var_decls[d].dec_digits.max(0);
        let t = self.expr_nt(e)?;
        if t.s <= dec || mode == RoundMode::Truncation {
            let t = self.gen_expr(e)?;
            return self.emit_store(d, false, Some(t));
        }
        let k = t.s - dec;
        let mut td = VarDecl::hidden(format!("__rnd{}", self.var_decls.len()), t.i);
        td.dec_digits = t.s;
        td.signed = true;
        td.len = t.i + t.s;
        td.size = (t.i + t.s).max(1) as usize;
        let tv = self.add_hidden_var(td);
        let t = self.gen_expr(e)?;
        self.emit(Ins::StoreVar(tv));
        let half = 5 * pow10(k - 1);
        // pushes: q (dst units); t; the fraction t - q (at t's scale)
        let q = |cg: &mut CG| { cg.emit(Ins::LoadVar(tv)); cg.emit(Ins::Scale(-k)); };
        let tt = |cg: &mut CG| cg.emit(Ins::LoadVar(tv));
        let frac = |cg: &mut CG| { tt(cg); q(cg); cg.emit(Ins::Scale(k)); cg.emit(Ins::Sub); };
        // a comparison's 1 or 0
        let b = |cg: &mut CG, a: &dyn Fn(&mut CG), op: CmpOp, c: i64| {
            a(cg);
            cg.emit(Ins::PushNum(c));
            cg.emit(Ins::Cmp(op));
        };
        q(self);
        match mode {
            RoundMode::AwayFromZero => {
                b(self, &frac, CmpOp::Gt, 0); self.emit(Ins::Add);
                b(self, &frac, CmpOp::Lt, 0); self.emit(Ins::Sub);
            }
            RoundMode::TowardGreater => {
                b(self, &frac, CmpOp::Gt, 0); self.emit(Ins::Add);
            }
            RoundMode::TowardLesser => {
                b(self, &frac, CmpOp::Lt, 0); self.emit(Ins::Sub);
            }
            RoundMode::NearestAwayFromZero => {
                b(self, &frac, CmpOp::Ge, half); self.emit(Ins::Add);
                b(self, &frac, CmpOp::Le, -half); self.emit(Ins::Sub);
            }
            RoundMode::NearestTowardZero | RoundMode::NearestEven => {
                b(self, &frac, CmpOp::Gt, half); self.emit(Ins::Add);
                b(self, &frac, CmpOp::Lt, -half); self.emit(Ins::Sub);
                if mode == RoundMode::NearestEven {
                    // a half goes to the even neighbour: away from zero
                    // when q is odd (q - 2 * (q / 2) is not 0)
                    let odd = |cg: &mut CG| {
                        q(cg);
                        q(cg); cg.emit(Ins::PushNum(2)); cg.emit(Ins::Div);
                        cg.emit(Ins::PushNum(2)); cg.emit(Ins::Mul);
                        cg.emit(Ins::Cmp(CmpOp::Ne));
                    };
                    odd(self);
                    b(self, &frac, CmpOp::Eq, half);
                    self.emit(Ins::Mul);
                    self.emit(Ins::Add);
                    odd(self);
                    b(self, &frac, CmpOp::Eq, -half);
                    self.emit(Ins::Mul);
                    self.emit(Ins::Sub);
                }
            }
            RoundMode::Truncation => unreachable!(),
        }
        self.emit_store(d, false, Some(NT { i: t.i, s: dec }))
    }

    fn gen_stmt(&mut self, s: &Stmt) -> Result<(), String> {
        match s {
            Stmt::StopRun => self.emit(Ins::Halt),

            Stmt::GoBack => {
                // GOBACK ends the run in the entry unit; in a called unit
                // it returns to the caller (the paragraph's trailing Ret
                // copies BY REFERENCE arguments back first).
                if self.in_entry {
                    self.emit(Ins::Halt);
                } else {
                    self.emit(Ins::Ret);
                }
            }

            Stmt::Display(items) => {
                for it in items {
                    match it {
                        Item::Num(n) => {
                            let idx = self.strs.len();
                            self.strs.push(dec_text(*n));
                            self.emit(Ins::DisplayStr(idx));
                        }
                        Item::Str(t) => {
                            let idx = self.strs.len();
                            self.strs.push(t.clone());
                            self.emit(Ins::DisplayStr(idx));
                        }
                        Item::Hex(_) => {
                            let idx = self.const_lit(it);
                            self.emit(Ins::DisplayStr(idx));
                        }
                        Item::Var(v) => {
                            let id = self.var_id(v)?;
                            if self.var_decls[id].rtrim {
                                self.emit(Ins::DisplayTrim(id));
                            } else {
                                self.emit(Ins::DisplayVar(id));
                            }
                        }
                        Item::Sub(name, indexes) => {
                            let (base, count, dep) = self.gen_subscript(name, indexes)?;
                            self.emit(Ins::DisplayVarS(base, count, dep));
                        }
                        Item::RefMod(_) => {
                            self.push_item(it)?;
                            self.emit(Ins::DisplayPop);
                        }
                    }
                }
                self.emit(Ins::Newline);
            }

            Stmt::Move { src, sub, dst, refmod: Some((start, len)) } => {
                // into bytes: a number goes as its integer part
                if let Some(t) = self.push_item(src)? {
                    self.rescale(t.s, 0);
                }
                let (base, count, dep, sub, len) = self.gen_refmod(dst, sub, start, len)?;
                self.emit(Ins::StoreRef { base, count, dep, sub, len });
            }

            Stmt::Move { src, sub, dst, refmod: None } => {
                // a number moved to an alphanumeric item goes as its digits
                let to_text = self.var_index.get(dst.as_str())
                    .is_some_and(|&i| self.var_decls[i].alnum && !self.var_decls[i].group);
                let t = match self.digits_item(src) {
                    Some(id) if to_text => {
                        self.push_digits(id);
                        None
                    }
                    _ => self.push_item(src)?,
                };
                self.store_to(dst, sub, false, t)?;
            }

            Stmt::Add { operands, base, into, rounded }
            | Stmt::Subtract { operands, base, into, rounded } => {
                // one scale for all: the most decimal places any has
                let seed = match base {
                    Some(b) => NT::of(&self.var_decls[self.var_id(b)?]),
                    None => NT { i: 1, s: 0 },
                };
                let mut t = seed;
                for op in operands {
                    let o = self.operand_nt(op)?;
                    t = NT { i: (t.i.max(o.i) + 1).min(MAX_DIGITS), s: t.s.max(o.s) };
                }
                let seed = self.gen_arith_seed(base)?;
                self.rescale(seed.s, t.s);
                let add = matches!(s, Stmt::Add { .. });
                for op in operands {
                    self.push_operand_at(op, t.s)?;
                    self.emit(if add { Ins::Add } else { Ins::Sub });
                }
                let d = self.var_id(into)?;
                self.emit_store(d, *rounded, Some(t))?;
            }

            Stmt::Compute { var, sub, expr, rounded } => {
                // a numeric FUNCTION's hidden result keeps the decimal
                // places its expression has
                if var.starts_with("__FN") && sub.is_none() {
                    let t = self.expr_nt(expr)?;
                    let id = self.var_id(var)?;
                    let d = &mut self.var_decls[id];
                    if !d.alnum && d.dec_digits > 0 {
                        let total = d.int_digits + d.dec_digits;
                        d.dec_digits = t.s.clamp(0, total);
                        d.int_digits = total - d.dec_digits;
                    }
                }
                let t = self.gen_expr(expr)?;
                self.store_to(var, sub, *rounded, Some(t))?;
            }

            Stmt::If { cond, then_body, else_body } => {
                self.gen_cond(cond)?;
                if else_body.is_empty() {
                    // reserve a label id; register its position AFTER the then-body
                    let lend = self.next_label;
                    self.next_label += 1;
                    self.jmp_op(Ins::JmpF, Target::Label(lend));
                    self.gen_stmts(then_body, &[])?;
                    self.label_defs.insert(lend, (self.cur_par, self.here()));
                } else {
                    let lelse = self.new_label();
                    let lend = self.new_label();
                    self.jmp_op(Ins::JmpF, Target::Label(lelse));
                    self.gen_stmts(then_body, &[])?;
                    self.jmp(Target::Label(lend));
                    self.label_defs.insert(lelse, (self.cur_par, self.here()));
                    self.gen_stmts(else_body, &[])?;
                    self.label_defs.insert(lend, (self.cur_par, self.here()));
                }
            }

            Stmt::SetTrue(name) => {
                let idx = self
                    .cond_index
                    .get(name)
                    .copied()
                    .ok_or_else(|| format!("SET {} TO TRUE: '{}' is not a condition name", name, name))?;
                let c = self.cond88_defs[idx].clone();
                if c.any {
                    return Err(format!("SET {} TO TRUE: the condition has no single value", name));
                }
                let t = match c.sval {
                    Some(si) => {
                        self.emit(Ins::PushStr(si));
                        None
                    }
                    None => {
                        // lo is at the parent's scale already
                        self.emit(Ins::PushNum(c.lo));
                        Some(NT::of(&self.var_decls[c.parent]))
                    }
                };
                self.emit_store(c.parent, false, t)?;
            }

            Stmt::Continue | Stmt::Exit => {}

            Stmt::ExitParagraph => {
                let l = match self.para_exit {
                    Some(l) => l,
                    None => {
                        let l = self.new_label();
                        self.para_exit = Some(l);
                        l
                    }
                };
                self.jmp(Target::Label(l));
            }

            Stmt::ExitPerform { cycle } => {
                let (next, end) = match self.loop_stack.last() {
                    Some(&p) => p,
                    None => {
                        return Err(format!(
                            "EXIT PERFORM{} outside an inline PERFORM (line {})",
                            if *cycle { " CYCLE" } else { "" },
                            self.cur_line
                        ))
                    }
                };
                self.jmp(Target::Label(if *cycle { next } else { end }));
            }

            Stmt::ExitProgram => {
                // Standard COBOL: EXIT PROGRAM in a program that was not
                // called is ignored; in a called unit it is GOBACK.
                if !self.in_entry {
                    self.emit(Ins::Ret);
                }
            }

            Stmt::Open { file, mode } => {
                let fidx = *self.file_index.get(file.as_str()).ok_or_else(|| {
                    format!("OPEN of '{}' which has no FD in FILE SECTION", file)
                })?;
                let sidx = self.strs.len();
                self.strs.push(self.file_path.get(&fidx).cloned().unwrap_or_else(|| file.clone()));
                let st = *self.file_status.get(&fidx).unwrap_or(&NO_STATUS);
                self.emit(Ins::OpenFile {
                    name: sidx,
                    fidx,
                    mode: match mode {
                        FileMode::Input => 0,
                        FileMode::Output => 1,
                        FileMode::Extend => 2,
                    },
                    st,
                });
            }

            Stmt::Write { record } => {
                let rec = self.var_id(record)?;
                let fidx = *self.rec_file.get(record.as_str()).ok_or_else(|| {
                    format!("WRITE '{}' is not a file record", record)
                })?;
                let len = self.var_decls[rec].len as usize;
                let st = *self.file_status.get(&fidx).unwrap_or(&NO_STATUS);
                self.emit(Ins::WriteRec { fidx, rec, len, st });
            }

            Stmt::Read { file, into, at_end, not_at_end } => {
                let fidx = *self.file_index.get(file.as_str()).ok_or_else(|| {
                    format!("READ of '{}' which has no FD in FILE SECTION", file)
                })?;
                let rec = match into {
                    Some(i) => self.var_id(i)?,
                    // no INTO: the FD's own (single) record
                    None => {
                        let rname = self.rec_file.iter()
                            .find(|(_, f)| **f == fidx)
                            .map(|(r, _)| r.clone())
                            .ok_or_else(|| format!("file '{}' has no record", file))?;
                        self.var_id(&rname)?
                    }
                };
                let len = self.var_decls[rec].len as usize;
                let st = *self.file_status.get(&fidx).unwrap_or(&NO_STATUS);
                self.emit(Ins::ReadRec { fidx, rec, len, st });
                self.emit_alias(rec);
                if !not_at_end.is_empty() {
                    // ReadRec pushed 1 (ok) / 0 (EOF): ok runs NOT AT END,
                    // EOF runs AT END
                    let lok = self.next_label;
                    let lend = self.next_label + 1;
                    self.next_label += 2;
                    self.jmp_op(Ins::JmpT, Target::Label(lok));
                    self.gen_stmts(at_end, &[])?;
                    self.jmp(Target::Label(lend));
                    self.label_defs.insert(lok, (self.cur_par, self.here()));
                    self.gen_stmts(not_at_end, &[])?;
                    self.label_defs.insert(lend, (self.cur_par, self.here()));
                } else if at_end.is_empty() {
                    // discard the success flag: jump to the next instruction
                    // either way
                    let lnext = self.next_label;
                    self.next_label += 1;
                    self.jmp_op(Ins::JmpT, Target::Label(lnext));
                    self.label_defs.insert(lnext, (self.cur_par, self.here()));
                } else {
                    // ReadRec pushed 1 (ok) / 0 (EOF): jump OVER the AT END
                    // body when the read succeeded
                    let lend = self.next_label;
                    self.next_label += 1;
                    self.jmp_op(Ins::JmpT, Target::Label(lend));
                    self.gen_stmts(at_end, &[])?;
                    self.label_defs.insert(lend, (self.cur_par, self.here()));
                }
            }

            Stmt::Close { file } => {
                let fidx = *self.file_index.get(file.as_str()).ok_or_else(|| {
                    format!("CLOSE of '{}' which has no FD in FILE SECTION", file)
                })?;
                self.emit(Ins::CloseFile { fidx });
            }

            Stmt::Multiply { a, b, by: _, giving, rounded } => {
                let target = match giving {
                    Some(g) => self.var_id(g)?,
                    None => match b {
                        Operand::Var(v) => self.var_id(v)?,
                        Operand::Num(_) => {
                            return Err("MULTIPLY ... BY <literal> requires GIVING".into())
                        }
                    },
                };
                let e = Expr::Bin { op: '*', lhs: Box::new(Self::operand_expr(a)),
                                    rhs: Box::new(Self::operand_expr(b)) };
                let t = self.gen_expr(&e)?;
                self.emit_store(target, *rounded, Some(t))?;
            }

            Stmt::Divide { a, b, by, giving, rounded } => {
                // Div computes dividend / divisor (push dividend, then divisor).
                // DIVIDE a BY b    -> a / b ; DIVIDE a INTO b -> b / a
                let (target, dividend, divisor) = if *by {
                    let tgt = match giving {
                        Some(g) => self.var_id(g)?,
                        None => match a {
                            Operand::Var(v) => self.var_id(v)?,
                            Operand::Num(_) => {
                                return Err("DIVIDE ... BY <literal> requires GIVING".into())
                            }
                        },
                    };
                    (tgt, a, b)
                } else {
                    let tgt = match giving {
                        Some(g) => self.var_id(g)?,
                        None => match b {
                            Operand::Var(v) => self.var_id(v)?,
                            Operand::Num(_) => {
                                return Err("DIVIDE ... INTO <literal> requires GIVING".into())
                            }
                        },
                    };
                    (tgt, b, a)
                };
                let e = Expr::Bin { op: '/', lhs: Box::new(Self::operand_expr(dividend)),
                                    rhs: Box::new(Self::operand_expr(divisor)) };
                let t = self.gen_expr(&e)?;
                self.emit_store(target, *rounded, Some(t))?;
            }

            Stmt::Evaluate { subject, whens, other } => {
                let lend = self.new_label();
                let mut when_labs: Vec<usize> = Vec::new();
                for (w, _) in whens {
                    let lw = self.new_label();
                    when_labs.push(lw);
                    match w {
                        EvalWhen::Values { items } => {
                            let sub = subject
                                .as_ref()
                                .ok_or("EVALUATE without subject: WHEN expects conditions")?;
                            for it in items {
                                let sc = match (self.item_nt(sub), self.item_nt(it)) {
                                    (Some(a), Some(b)) => a.s.max(b.s),
                                    _ => 0,
                                };
                                self.push_item_at(sub, sc)?;
                                self.push_item_at(it, sc)?;
                                self.emit(Ins::Cmp(CmpOp::Eq));
                                self.jmp_op(Ins::JmpT, Target::Label(lw));
                            }
                        }
                        EvalWhen::Cond { pairs } => {
                            if subject.is_some() {
                                return Err("EVALUATE with subject: WHEN expects values".into());
                            }
                            for (not, lhs, op, rhs) in pairs {
                                self.gen_cond(&Cond::Cmp {
                                    lhs: lhs.clone(),
                                    op: *op,
                                    rhs: rhs.clone(),
                                })?;
                                if *not {
                                    self.invert()?;
                                }
                                self.jmp_op(Ins::JmpT, Target::Label(lw));
                            }
                        }
                        EvalWhen::Full(c) => {
                            // (with a subject, lowering put it in the condition)
                            self.gen_cond(c)?;
                            self.jmp_op(Ins::JmpT, Target::Label(lw));
                        }
                        EvalWhen::Test { items } => {
                            if subject.is_some() {
                                return Err("EVALUATE with subject: WHEN expects values".into());
                            }
                            for (it, not) in items {
                                self.gen_test(it, *not)?;
                                self.jmp_op(Ins::JmpT, Target::Label(lw));
                            }
                        }
                    }
                }
                // nothing matched: fall into OTHER (if any), then end
                self.gen_stmts(other, &[])?;
                self.jmp(Target::Label(lend));
                for (lw, (_, body)) in when_labs.iter().zip(whens.iter()) {
                    self.label_defs.insert(*lw, (self.cur_par, self.here()));
                    self.gen_stmts(body, &[])?;
                    self.jmp(Target::Label(lend));
                }
                self.label_defs.insert(lend, (self.cur_par, self.here()));
            }

            Stmt::StringConcat { parts, into } => {
                let dst = self.var_id(into)?;
                let mut desc_parts = Vec::new();
                for p in parts {
                    let ssrc = self.str_src(&p.src)?;
                    let delim = self.delim_desc(&p.delim)?;
                    let trim = matches!(ssrc, StrSrc::Var(v) if self.var_decls[v].rtrim);
                    desc_parts.push(StrPartDesc { src: ssrc, delim: Some(delim), trim });
                }
                self.emit(Ins::StrCat { parts: desc_parts, dst });
                self.emit_alias(dst);
            }

            Stmt::Unstring { src, default_delim, dests, tally, all } => {
                let ssrc = self.str_src(src)?;
                let dflt = self.delim_desc(&default_delim)?;
                let mut ddesc = Vec::new();
                for (name, d) in dests {
                    let vid = self.var_id(name)?;
                    let dd = if let Some(delim) = d { Some(self.delim_desc(&Some(delim.clone()))?) } else { None };
                    ddesc.push((vid, dd));
                }
                let t = match tally {
                    Some(n) => Some(self.var_id(n)?),
                    None => None,
                };
                self.emit(Ins::StrSplit { src: ssrc, default_delim: dflt, dests: ddesc, tally: t, all: *all });
            }

            Stmt::Inspect { v, tally, replace } => {
                let vid = self.var_id(v)?;
                if let Some(f) = tally {
                    let tid = self.var_id(&f.var)?;
                    let target = match &f.target {
                        InspectTarget::Lit(s) => {
                            let idx = self.strs.len();
                            self.strs.push(s.clone());
                            StrSrc::Lit(idx)
                        }
                        InspectTarget::Spaces => {
                            let idx = self.strs.len();
                            self.strs.push(" ".to_string());
                            StrSrc::Lit(idx)
                        }
                    };
                    let mode = match f.mode {
                        InspectMode::All => 0,
                        InspectMode::Leading => 1,
                        InspectMode::Trailing => 2,
                    };
                    // TALLYING adds to the counter: count into a hidden
                    // slot, then add that to it
                    let cnt = self.add_hidden_var(VarDecl::hidden(
                        format!("__tally{}", self.var_decls.len()),
                        9,
                    ));
                    self.emit(Ins::InspectCount { v: vid, tally: cnt, mode, target });
                    let tt = NT::of(&self.var_decls[tid]);
                    self.emit(Ins::LoadVar(tid));
                    self.emit(Ins::LoadVar(cnt));
                    self.rescale(0, tt.s);
                    self.emit(Ins::Add);
                    self.emit_store(tid, false, Some(tt))?;
                }
                if let Some(r) = replace {
                    let from = {
                        let idx = self.strs.len();
                        self.strs.push(r.from.clone());
                        StrSrc::Lit(idx)
                    };
                    let to = {
                        let idx = self.strs.len();
                        self.strs.push(r.to.clone());
                        StrSrc::Lit(idx)
                    };
                    let mode = match r.mode {
                        InspectMode::All => 0,
                        InspectMode::Leading => 1,
                        InspectMode::Trailing => 2,
                    };
                    self.emit(Ins::InspectReplace { v: vid, mode, from, to });
                }
            }

            Stmt::Call { name, args, returning, cargs, unit_err } => {
                let Some(tu) = self
                    .unit_ids
                    .iter()
                    .position(|id| id.eq_ignore_ascii_case(name))
                else {
                    return self.gen_ccall(name, cargs, returning);
                };
                if let Some(e) = unit_err {
                    return Err(format!("CALL '{}': {}", name, e));
                }
                let callee: Vec<usize> = self.unit_linkage[tu].clone();
                let mut pairs: Vec<(String, bool)> =
                    args.iter().map(|(a, p)| (a.clone(), matches!(p, Pass::Ref))).collect();
                if let Some(r) = returning {
                    pairs.push((r.clone(), true));
                }
                if pairs.len() != callee.len() {
                    return Err(format!(
                        "CALL '{}': program declares {} LINKAGE parameter(s) \
                         but {} argument(s) given",
                        name,
                        callee.len(),
                        pairs.len()
                    ));
                }
                let mut binds = Vec::new();
                for (k, ((aname, wb), &cslot)) in pairs.iter().zip(callee.iter()).enumerate() {
                    let aslot = *self.var_index.get(aname.as_str()).ok_or_else(|| {
                        format!("CALL '{}': undefined argument '{}'", name, aname)
                    })?;
                    let (ad, cd) = (&self.var_decls[aslot], &self.var_decls[cslot]);
                    if ad.alnum != cd.alnum {
                        return Err(format!(
                            "CALL '{}': argument {} ('{}') is {} but the \
                             callee's LINKAGE parameter is {} — \
                             numeric/alphanumeric mismatch",
                            name,
                            k + 1,
                            aname,
                            if ad.alnum { "alphanumeric" } else { "numeric" },
                            if cd.alnum { "alphanumeric" } else { "numeric" }
                        ));
                    }
                    binds.push(CallBind {
                        src: aslot,
                        dst: cslot,
                        bytes: ad.alnum,
                        len: if ad.alnum { ad.len.min(cd.len) as i64 } else { 0 },
                        writeback: *wb,
                    });
                }
                let idx = self.here();
                self.emit(Ins::CallUnit { target: usize::MAX, binds });
                self.fixups.push((idx, Target::Unit(tu)));
            }

            Stmt::StrFn { var, f } => {
                let v = self.var_id(var)?;
                if !self.var_decls[v].alnum {
                    return Err(format!("'{}' is not alphanumeric", var));
                }
                self.emit(Ins::StrFn { v, f: f.code() });
                self.emit_alias(v);
            }

            Stmt::GoTo(p) => self.jmp(Target::Para(p.clone())),

            Stmt::PerformPara(p) => self.jmp_op(Ins::Call, Target::Para(p.clone())),
            Stmt::RoundStore { expr, dst, mode } => self.gen_round_store(expr, dst, *mode)?,
            Stmt::SizeChecked { body, on, not_on } => self.gen_size_checked(body, on, not_on)?,
            Stmt::PerformThru(p, last) => {
                if !self.para_map.contains_key(last.as_str()) {
                    return Err(format!("undefined paragraph '{}'", last));
                }
                self.thru.push((self.here(), last.clone()));
                self.jmp_op(Ins::Call, Target::Para(p.clone()))
            }

            Stmt::PerformTimes { count, body } => {
                let ctr = self.add_hidden_var(VarDecl::hidden(
                    format!("__ctr{}", self.var_decls.len()),
                    9,
                ));
                self.emit(Ins::PushNum(0));
                self.emit(Ins::StoreVar(ctr));
                let lstart = self.new_label();
                self.label_defs.insert(lstart, (self.cur_par, self.here()));
                self.emit(Ins::LoadVar(ctr));
                self.emit(Ins::PushNum(*count));
                self.emit(Ins::Cmp(CmpOp::Lt));
                let lend = self.new_label();
                self.jmp_op(Ins::JmpF, Target::Label(lend));
                let lnext = self.new_label();
                self.loop_stack.push((lnext, lend));
                let r = self.gen_stmts(body, &[]);
                self.loop_stack.pop();
                r?;
                self.label_defs.insert(lnext, (self.cur_par, self.here()));
                self.emit(Ins::LoadVar(ctr));
                self.emit(Ins::PushNum(1));
                self.emit(Ins::Add);
                self.emit(Ins::StoreVar(ctr));
                self.jmp(Target::Label(lstart));
                self.label_defs.insert(lend, (self.cur_par, self.here()));
            }

            Stmt::PerformUntil { cond, body, step } => {
                let lstart = self.new_label();
                self.label_defs.insert(lstart, (self.cur_par, self.here()));
                self.gen_cond(cond)?;
                let lend = self.new_label();
                self.jmp_op(Ins::JmpT, Target::Label(lend));
                // EXIT PERFORM CYCLE goes to the step (a VARYING increment)
                // when there is one, straight back to the test otherwise
                let lnext = if step.is_empty() {
                    lstart
                } else {
                    let l = self.next_label;
                    self.next_label += 1;
                    l
                };
                self.loop_stack.push((lnext, lend));
                let r = self.gen_stmts(body, &[]);
                self.loop_stack.pop();
                r?;
                if !step.is_empty() {
                    self.label_defs.insert(lnext, (self.cur_par, self.here()));
                    self.gen_stmts(step, &[])?;
                }
                self.jmp(Target::Label(lstart));
                self.label_defs.insert(lend, (self.cur_par, self.here()));
            }
        }
        Ok(())
    }

}


// ============================== Codegen driver ==============================

/// Try to fold `x op y` for two constant operands. Mirrors the exact
/// semantics of the VM/native arithmetic (values scaled by 100).
/// `Ins::Scale(k)` of `v`, unless it overflows.
pub fn scale_checked(v: i64, k: i32) -> Option<i64> {
    if k >= 0 {
        10i64.checked_pow(k as u32).and_then(|p| v.checked_mul(p))
    } else {
        Some(10i64.checked_pow((-k) as u32).map_or(0, |p| v / p))
    }
}

fn try_fold_num(x: i64, y: i64, op: &Ins) -> Option<i64> {
    match op {
        Ins::Add => x.checked_add(y),
        Ins::Sub => x.checked_sub(y),
        Ins::Mul => x.checked_mul(y),
        // Div keeps its runtime divide-by-zero check: never fold y == 0
        Ins::Div if y != 0 => x.checked_div(y),
        _ => None,
    }
}

/// Constant folding pass. Folds runs of constant operands with the
/// arithmetic ops that combine them, cascading over whole chains of
/// literal arithmetic (e.g. `2*3 + 4*5 - 10/2` becomes one constant).
/// Jump/call targets are remapped because instructions are removed.
fn fold_constants(ins: &mut Vec<Ins>, lines: &mut Vec<u32>) -> Vec<usize> {
    let snap = ins.clone();
    let n = snap.len();
    let mut map = vec![0usize; n]; // old index -> new index
    let mut out: Vec<Ins> = Vec::with_capacity(n);
    // Trailing run of pushed constants at the end of `out`: (old_pos, value).
    // Reset whenever a non-constant instruction is emitted, so constants
    // are never folded across intervening values.
    let mut run: Vec<(usize, i64)> = Vec::new();
    let mut i = 0;
    while i < n {
        let cur = &snap[i];
        match cur {
            Ins::PushNum(v) => {
                map[i] = out.len();
                out.push(Ins::PushNum(*v));
                run.push((i, *v));
            }
            Ins::Scale(k) if !run.is_empty() && scale_checked(run[run.len() - 1].1, *k).is_some() => {
                let v = scale_checked(run[run.len() - 1].1, *k).unwrap();
                out.pop();
                let np = out.len();
                out.push(Ins::PushNum(v));
                let last = run.len() - 1;
                run[last] = (i, v);
                map[i] = np;
            }
            op if matches!(op, Ins::Add | Ins::Sub | Ins::Mul | Ins::Div)
                && run.len() >= 2 =>
            {
                let (ypos, y) = run.pop().unwrap();
                let x = run[run.len() - 1].1;
                if let Some(v) = try_fold_num(x, y, op) {
                    // The trailing two constants in `out` become one folded
                    // constant at the position the first one occupied.
                    out.truncate(out.len() - 2);
                    let np = out.len();
                    out.push(Ins::PushNum(v));
                    let last = run.len() - 1;
                    let xpos = run[last].0;
                    run[last] = (i, v);
                    map[xpos] = np;
                    map[ypos] = np;
                    map[i] = np;
                } else {
                    // not foldable (e.g. division by zero): emit the op,
                    // preserving the runtime check, and break the run
                    map[i] = out.len();
                    out.push(op.clone());
                    run.clear();
                }
            }
            _ => {
                map[i] = out.len();
                out.push(snap[i].clone());
                run.clear();
            }
        }
        i += 1;
    }
    // carry the line table through: the first old instruction that lands
    // on a new slot claims its line
    let mut nl = vec![0u32; out.len()];
    for (oi, &m) in map.iter().enumerate() {
        if m < nl.len() && nl[m] == 0 {
            nl[m] = lines[oi];
        }
    }
    *lines = nl;
    *ins = out;
    // remap instruction-index operands (jumps, paragraph and unit calls)
    for j in ins.iter_mut() {
        let t = match *j {
            Ins::Jmp(t) | Ins::JmpT(t) | Ins::JmpF(t) | Ins::Call(t) => t,
            Ins::CallUnit { target, .. } => target,
            _ => continue,
        };
        let nt = map.get(t).copied().unwrap_or(t);
        match j {
            Ins::Jmp(_) => *j = Ins::Jmp(nt),
            Ins::JmpT(_) => *j = Ins::JmpT(nt),
            Ins::JmpF(_) => *j = Ins::JmpF(nt),
            Ins::Call(_) => *j = Ins::Call(nt),
            Ins::CallUnit { binds, .. } => {
                let b = binds.clone();
                *j = Ins::CallUnit { target: nt, binds: b };
            }
            _ => {}
        }
    }
    map
}

pub fn compile(prog: &Program) -> Result<Compiled, String> {
    compile_units(std::slice::from_ref(prog), 0)
}

/// The argument names (USING, then RETURNING) of every CALL to `callee`
/// in `body`, nested statements included.
fn calls_to(body: &[Stmt], callee: &str, out: &mut Vec<Vec<String>>) {
    for s in body {
        match s {
            Stmt::Call { name, args, returning, .. } if name.eq_ignore_ascii_case(callee) => {
                let mut v: Vec<String> = args.iter().map(|(a, _)| a.clone()).collect();
                v.extend(returning.iter().cloned());
                out.push(v);
            }
            Stmt::If { then_body, else_body, .. } => {
                calls_to(then_body, callee, out);
                calls_to(else_body, callee, out);
            }
            Stmt::PerformTimes { body, .. } => calls_to(body, callee, out),
            Stmt::PerformUntil { body, step, .. } => {
                calls_to(body, callee, out);
                calls_to(step, callee, out);
            }
            Stmt::Evaluate { whens, other, .. } => {
                for (_, b) in whens {
                    calls_to(b, callee, out);
                }
                calls_to(other, callee, out);
            }
            Stmt::Read { at_end, not_at_end, .. } => {
                calls_to(at_end, callee, out);
                calls_to(not_at_end, callee, out);
            }
            Stmt::SizeChecked { body, on, not_on } => {
                calls_to(body, callee, out);
                calls_to(on, callee, out);
                calls_to(not_on, callee, out);
            }
            _ => {}
        }
    }
}

/// Compile every program unit in one source file into a single flat
/// instruction stream. `entry` selects the unit that starts execution
/// (normally the one whose PROGRAM-ID matches the file name); it is laid
/// out first, followed by the remaining units in file order. Each non-final
/// unit ends with a `Halt` barrier so that falling off the end of one unit
/// can never run into the next unit's code.
///
/// Name scopes are per unit: WORKING-STORAGE/LINKAGE items, paragraphs,
/// OCCURS tables, 88-level condition names and FDs resolve only inside
/// their own unit, so two units may reuse names freely. `CALL 'name'`
/// binds positionally to the callee's LINKAGE SECTION parameters.
pub fn compile_units(progs: &[Program], entry: usize) -> Result<Compiled, String> {
    compile_units_opt(progs, entry, true)
}

/// `compile_units`, with the bytecode optimizer on or off (`-O1`, `-O0`). Both
/// must behave alike: crustsmith's level fuzzing compares them.
pub fn compile_units_opt(progs: &[Program], entry: usize, optimize: bool) -> Result<Compiled, String> {
    if progs.is_empty() {
        return Err("no program unit in source".into());
    }
    if entry >= progs.len() {
        return Err("entry program out of range".into());
    }
    let mut order: Vec<usize> = vec![entry];
    for i in 0..progs.len() {
        if i != entry {
            order.push(i);
        }
    }

    // ---- pass 1: one flat variable table across all units ----
    let mut var_decls: Vec<VarDecl> = Vec::new();
    let mut unit_var: Vec<HashMap<String, usize>> = Vec::new();
    let mut unit_groups: Vec<HashMap<String, (usize, usize, usize, Vec<usize>)>> = Vec::new();
    let mut unit_linkage: Vec<Vec<usize>> = Vec::new();
    // Storage is laid out as GnuCOBOL lays it out: each unit's items one
    // after another, a group's subordinate items inside it, a REDEFINES
    // over the item it names, a table's elements one stride apart.
    let mut mem_size = 0usize;
    // EXTERNAL items: the first unit to declare a record allocates its
    // slots; every later declaration maps its names onto them. Keyed by the
    // record's name and the item's place in it, with the declaration's shape
    // (checked to match) and its table entry.
    type Shape = (String, bool, i32, i32, i32, Vec<i32>, Usage, i32, bool);
    let mut externals: HashMap<(String, usize), (usize, Shape, Option<(usize, usize, usize, Vec<usize>)>)> =
        HashMap::new();
    for prog in progs {
        let mut var_index: HashMap<String, usize> = HashMap::new();
        let mut groups: HashMap<String, (usize, usize, usize, Vec<usize>)> = HashMap::new();
        let parents = layout_parents(&prog.data);
        // per item: storage offset of its first element, and the (count,
        // stride) of every OCCURS on it or on a group above it, outermost first
        let mut base: Vec<usize> = vec![0; prog.data.len()];
        let mut elems: Vec<Vec<(usize, usize)>> = vec![Vec::new(); prog.data.len()];
        let mut cursor: Vec<usize> = vec![0; prog.data.len()];
        let mut by_name: HashMap<&str, usize> = HashMap::new();
        let mut redef_under: Vec<bool> = vec![false; prog.data.len()];
        for (k, d) in prog.data.iter().enumerate() {
            if d.cond88.is_some() || d.level == 88 {
                continue;
            }
            redef_under[k] = d.redefines.is_some()
                || parents[k].map(|p| redef_under[p]).unwrap_or(false);
            let size = d.elem_size();
            let total = size * d.own_count();
            let redef = d.redefines.as_deref().and_then(|r| by_name.get(r).copied());
            // a REDEFINES starts where the item it names starts, and may
            // run past that item's end
            match parents[k] {
                None => {
                    base[k] = match redef {
                        Some(t) => base[t],
                        None => mem_size,
                    };
                    mem_size = mem_size.max(base[k] + total);
                }
                Some(p) => {
                    base[k] = match redef {
                        Some(t) => base[t],
                        None => base[p] + cursor[p],
                    };
                    cursor[p] = cursor[p].max(base[k] - base[p] + total);
                    elems[k] = elems[p].clone();
                }
            }
            // the item's own OCCURS, innermost last
            let own: Vec<usize> = d.occurs.iter().map(|n| (*n).max(1) as usize).collect();
            for j in 0..own.len() {
                let stride: usize = size * own[j + 1..].iter().product::<usize>();
                elems[k].push((own[j], stride));
            }
            by_name.entry(d.name.as_str()).or_insert(k);
        }
        for (k, d) in prog.data.iter().enumerate() {
            if d.cond88.is_some() || d.level == 88 {
                continue;
            }
            let inherited = elems[k].len() > d.occurs.len();
            if inherited && d.odo.is_some() {
                return Err(format!(
                    "'{}': DEPENDING ON inside a table of records is not supported", d.name));
            }
            if inherited && parents[k].map(|p| prog.data[p].odo.is_some()).unwrap_or(false) {
                return Err(format!(
                    "'{}': a table of records with DEPENDING ON is not supported", d.name));
            }
            let dep = match &d.odo {
                Some(n) => *var_index
                    .get(n.as_str())
                    .ok_or_else(|| format!("DEPENDING ON '{}' is not a defined variable", n))?,
                None => usize::MAX,
            };
            let dims: Vec<usize> = elems[k].iter().map(|(n, _)| *n).collect();
            let n: usize = if dims.is_empty() { 1 } else { dims.iter().product() };
            let shape: Shape = (d.name.clone(), d.alnum, d.int_digits, d.dec_digits, d.len,
                                d.occurs.clone(), d.usage, d.bin_bytes, d.signed);
            let mut rec = k;
            while let Some(p) = parents[rec] {
                rec = p;
            }
            let ext_key = (prog.data[rec].name.clone(), k - rec);
            if d.external {
                if let Some((slot, first, table)) = externals.get(&ext_key) {
                    if *first != shape {
                        return Err(format!(
                            "EXTERNAL '{}' is declared differently in two programs",
                            d.name));
                    }
                    var_index.insert(d.name.clone(), *slot);
                    if let Some(t) = table {
                        groups.insert(d.name.clone(), t.clone());
                    }
                    continue; // shared storage: no slots of its own
                }
            }
            if n > 1 {
                groups.insert(d.name.clone(), (var_decls.len(), n, dep, dims.clone()));
            }
            let size = d.elem_size();
            for flat in 0..n {
                if flat == 0 {
                    var_index.insert(d.name.clone(), var_decls.len());
                }
                // element offset: the flat index in row-major order, one
                // stride per dimension
                let mut off = base[k];
                let mut rest = flat;
                for (j, (cnt, stride)) in elems[k].iter().enumerate().rev() {
                    let _ = j;
                    off += (rest % cnt) * stride;
                    rest /= cnt;
                }
                var_decls.push(VarDecl {
                    name: d.name.clone(),
                    alnum: d.alnum,
                    int_digits: d.int_digits,
                    dec_digits: d.dec_digits,
                    len: d.len,
                    // a VALUE in an OCCURS entry is every element's
                    init: d.value.clone(),
                    link: None,
                    signed: d.signed,
                    comp3: d.comp3,
                    bgroup: None,
                    off,
                    size,
                    usage: d.usage,
                    bin_bytes: d.bin_bytes,
                    group: d.group,
                    in_record_table: inherited,
                    redef: redef_under[k],
                    rtrim: d.rtrim,
                    kept: false,
                });
            }
            if d.external {
                externals.insert(
                    ext_key,
                    (var_index[d.name.as_str()], shape, groups.get(&d.name).cloned()),
                );
            }
            // REDEFINES: link this item's slot with the original's, within
            // the unit (cross-unit overlays are not a thing).
            if let Some(orig) = &d.redefines {
                let os = *var_index.get(orig.as_str()).ok_or_else(|| {
                    format!("REDEFINES '{}': '{}' is not a defined data item", d.name, orig)
                })?;
                if var_decls[os].link.is_some() {
                    return Err(format!(
                        "REDEFINES '{}': '{}' is itself a REDEFINES (chaining not supported)",
                        d.name, orig));
                }
                let ns = *var_index.get(d.name.as_str()).ok_or_else(|| {
                    format!("REDEFINES '{}': internal error resolving own slot", d.name)
                })?;
                if let Some(&(ot, on, odep, _)) = groups.get(orig) {
                    // table redefines: both sides OCCURS with the same
                    // element count; element k of this table overlays
                    // element k of the target (per-element links, synced
                    // by the subscripted store paths in VM and native)
                    if d.odo.is_some() {
                        return Err(format!(
                            "REDEFINES '{}': cannot combine with DEPENDING ON", d.name));
                    }
                    if odep != usize::MAX {
                        return Err(format!(
                            "REDEFINES '{}': '{}' has a varying size (DEPENDING ON)",
                            d.name, orig));
                    }
                    if d.occurs.is_empty() {
                        return Err(format!(
                            "REDEFINES '{}': '{}' is an OCCURS table but this item is not (scalar overlaying tables not supported)",
                            d.name, orig));
                    }
                    let on_own: usize = d.occurs.iter().map(|n| *n as usize).product();
                    if on_own != on {
                        return Err(format!(
                            "REDEFINES '{}': target table has {} elements, this table has {}",
                            d.name, on, on_own));
                    }
                    for k in 0..on {
                        var_decls[ot + k].link = Some(ns + k);
                        var_decls[ns + k].link = Some(ot + k);
                    }
                } else {
                    if !d.occurs.is_empty() || d.odo.is_some() {
                        return Err(format!(
                            "REDEFINES '{}': cannot combine with OCCURS", d.name));
                    }
                    var_decls[os].link = Some(ns);
                    var_decls[ns].link = Some(os);
                }
            }
        }
        let mut link_slots = Vec::new();
        for n in &prog.linkage {
            let s = *var_index.get(n.as_str()).ok_or_else(|| {
                format!("LINKAGE parameter '{}' is not a defined data item", n)
            })?;
            link_slots.push(s);
        }
        unit_var.push(var_index);
        unit_groups.push(groups);
        unit_linkage.push(link_slots);
    }

    // ---- ANY LENGTH parameters take the length of their arguments ----
    // Calls are static, so the length is known at compile time: every call
    // site must pass an argument of the same length (else a compile error).
    // A parameter no call site reaches keeps its PICTURE's length.
    let mut any_len: HashMap<usize, (usize, String)> = HashMap::new();
    for (u, prog) in progs.iter().enumerate() {
        let any: Vec<&str> = prog
            .data
            .iter()
            .filter(|d| d.any_length)
            .map(|d| d.name.as_str())
            .collect();
        if any.is_empty() {
            continue;
        }
        for (k, pname) in prog.linkage.iter().enumerate() {
            if !any.contains(&pname.as_str()) {
                continue;
            }
            let pslot = unit_linkage[u][k];
            for (c, caller) in progs.iter().enumerate() {
                let mut sites: Vec<Vec<String>> = Vec::new();
                for (_, body, _) in &caller.paragraphs {
                    calls_to(body, &prog.program_id, &mut sites);
                }
                for site in sites {
                    let Some(arg) = site.get(k) else { continue };
                    let Some(&aslot) = unit_var[c].get(arg.as_str()) else { continue };
                    let alen = var_decls[aslot].len.max(0) as usize;
                    match any_len.get(&pslot) {
                        Some((l, first)) if *l != alen => {
                            return Err(format!(
                                "ANY LENGTH parameter '{}' of '{}' gets arguments of \
                                 different lengths ('{}' has {}, '{}' has {}); \
                                 ferrobol sizes it at compile time",
                                pname, prog.program_id, first, l, arg, alen
                            ));
                        }
                        Some(_) => {}
                        None => {
                            any_len.insert(pslot, (alen, arg.clone()));
                        }
                    }
                }
            }
        }
    }
    // storage was laid out before the length was known: give the parameter
    // its own bytes at the end (sorted, so the layout doesn't vary)
    let mut any_len: Vec<(usize, usize)> = any_len.into_iter().map(|(s, (l, _))| (s, l)).collect();
    any_len.sort_unstable();
    for (slot, l) in any_len {
        let d = &mut var_decls[slot];
        d.len = l as i32;
        d.int_digits = l as i32;
        d.off = mem_size;
        d.size = l;
        mem_size += l;
    }

    // ---- byte-level REDEFINES groups ----
    // A REDEFINES pair where exactly one member is alphanumeric shares true
    // storage bytes: the numeric member's value lives in the alnum member's
    // buffer as zoned decimal (plain PIC) or packed decimal (COMP-3). Same-kind
    // pairs keep the existing converting value-copy sync (AliasCopy).
    // Runs after pass 1 (links resolved) and BEFORE codegen, so emit_alias
    // sees bgroup and emits Ins::ByteSync for these pairs.
    let mut byte_groups: Vec<ByteGroup> = Vec::new();
    for i in 0..var_decls.len() {
        let link = match var_decls[i].link {
            Some(l) => l,
            None => continue,
        };
        if link > i {
            continue; // handle each pair once, at the higher slot
        }
        let (lo, hi) = (link, i);
        if var_decls[lo].alnum == var_decls[hi].alnum {
            continue; // same-kind pair: value-copy sync, not byte-level
        }
        let (num, aln) = if var_decls[lo].alnum { (hi, lo) } else { (lo, hi) };
        let nd = var_decls[num].int_digits + var_decls[num].dec_digits;
        let nb = if var_decls[num].comp3 {
            (nd + 2) / 2 // ceil((nd+1)/2): digit nibbles + sign nibble
        } else {
            nd.max(0)
        };
        let g = byte_groups.len();
        byte_groups.push(ByteGroup {
            num,
            alnum: aln,
            ndigits: nd,
            dec: var_decls[num].dec_digits,
            signed: var_decls[num].signed,
            comp3: var_decls[num].comp3,
            buf_len: nb.max(var_decls[aln].len.max(0)),
        });
        var_decls[num].bgroup = Some(g);
        var_decls[aln].bgroup = Some(g);
    }

    // ---- RETURN-CODE special register: one shared slot, PIC S9(9), for
    // every unit that doesn't declare its own; the entry unit's value is
    // the run's exit status ----
    let rc_slot = var_decls.len();
    var_decls.push(VarDecl {
        name: "RETURN-CODE".to_string(),
        alnum: false,
        int_digits: 9,
        len: 10,
        dec_digits: 0,
        init: None,
        link: None,
        signed: true,
        comp3: false,
        bgroup: None,
        off: mem_size,
        size: 9,
        usage: Usage::Display,
        bin_bytes: 0,
        group: false,
        in_record_table: false,
        redef: false,
        rtrim: false,
        kept: false,
    });
    mem_size += 9;
    for vi in unit_var.iter_mut() {
        vi.entry("RETURN-CODE".to_string()).or_insert(rc_slot);
    }
    let return_code = unit_var[entry].get("RETURN-CODE").copied();

    // ---- pass 2: file table (global slots, per-unit name maps) ----
    let mut unit_file_index: Vec<HashMap<String, usize>> = Vec::new();
    let mut unit_rec_file: Vec<HashMap<String, usize>> = Vec::new();
    let mut file_status: HashMap<usize, usize> = HashMap::new();
    let mut file_path: HashMap<usize, String> = HashMap::new();
    let mut line_files: Vec<bool> = Vec::new();
    let mut var_files: Vec<Option<usize>> = Vec::new();
    let mut file_slot = 0usize;
    for (u, prog) in progs.iter().enumerate() {
        let mut fi: HashMap<String, usize> = HashMap::new();
        let mut rf: HashMap<String, usize> = HashMap::new();
        for f in &prog.files {
            fi.insert(f.name.clone(), file_slot);
            rf.insert(f.record.clone(), file_slot);
            if let Some(sname) = &f.status {
                let slot = *unit_var[u].get(sname.as_str()).ok_or_else(|| {
                    format!("FILE STATUS '{}' of file '{}' is not a declared data item",
                            sname, f.name)
                })?;
                file_status.insert(file_slot, slot);
            }
            if let Some(p) = &f.path {
                file_path.insert(file_slot, p.clone());
            }
            line_files.push(f.line);
            var_files.push(match &f.depending {
                Some(n) if !f.line => Some(*unit_var[u].get(n.as_str()).ok_or_else(|| {
                    format!("DEPENDING ON '{}' of file '{}' is not a declared data item", n, f.name)
                })?),
                _ => None,
            });
            file_slot += 1;
        }
        unit_file_index.push(fi);
        unit_rec_file.push(rf);
    }

    // ---- pass 3: 88-level condition names (per-unit index, global defs) ----
    let mut strs0: Vec<String> = vec![
        "subscript out of range".to_string(),
        "division by zero".to_string(),
        "type mismatch in comparison".to_string(),
        "type mismatch in function".to_string(),
        "reference modification out of range".to_string(),
    ];
    let mut cond88_defs: Vec<Cond88Def> = Vec::new();
    let mut unit_cond: Vec<HashMap<String, usize>> = Vec::new();
    for (u, prog) in progs.iter().enumerate() {
        let mut ci: HashMap<String, usize> = HashMap::new();
        let mut last_plain: Option<String> = None;
        for d in &prog.data {
            match &d.cond88 {
                Some(spec) => {
                    let parent_name = last_plain.as_ref().ok_or_else(|| {
                        format!("88-level '{}' has no parent data item", d.name)
                    })?;
                    let parent = *unit_var[u].get(parent_name.as_str()).ok_or_else(|| {
                        format!("88-level '{}' parent '{}' is not a variable", d.name, parent_name)
                    })?;
                    let (any, lo, hi, sval) = if spec.any {
                        (true, 0, 0, None)
                    } else if let Some(s) = &spec.sval {
                        let idx = strs0.len();
                        strs0.push(s.clone());
                        (false, 0, 0, Some(idx))
                    } else {
                        // the bounds at the parent's scale: a bound between
                        // two of its values moves inward
                        let ps = var_decls[parent].dec_digits.max(0);
                        let lo = spec.lo.unwrap_or(Dec::ZERO);
                        let hi = spec.hi.unwrap_or(Dec::ZERO);
                        let mut l = lo.at(ps);
                        if ps < lo.s && rescale(l, ps, lo.s) < lo.m {
                            l += 1;
                        }
                        let mut h = hi.at(ps);
                        if ps < hi.s && rescale(h, ps, hi.s) > hi.m {
                            h -= 1;
                        }
                        (false, l, h, None)
                    };
                    ci.insert(d.name.clone(), cond88_defs.len());
                    cond88_defs.push(Cond88Def { parent, any, lo, hi, sval });
                }
                None => last_plain = Some(d.name.clone()),
            }
        }
        unit_cond.push(ci);
    }

    // ---- pass 4: paragraph indices (global) and per-unit para maps ----
    let mut unit_paras: Vec<Vec<usize>> = Vec::new();
    let mut unit_para_map: Vec<HashMap<String, usize>> = Vec::new();
    let mut unit_of_par: Vec<usize> = Vec::new();
    let mut total_paras = 0usize;
    for (u, prog) in progs.iter().enumerate() {
        let mut pm: HashMap<String, usize> = HashMap::new();
        let mut gpis: Vec<usize> = Vec::new();
        for (name, _, _) in &prog.paragraphs {
            pm.insert(name.clone(), total_paras);
            gpis.push(total_paras);
            unit_of_par.push(u);
            total_paras += 1;
        }
        unit_paras.push(gpis);
        unit_para_map.push(pm);
    }

    let mut cg = CG {
        strs: strs0,
        hexstrs: HashMap::new(),
        unit_ids: progs.iter().map(|p| p.program_id.clone()).collect(),
        unit_linkage: unit_linkage.clone(),
        in_entry: true,
        var_index: HashMap::new(),
        mem_size,
        groups: HashMap::new(),
        cond_index: HashMap::new(),
        cond88_defs,
        var_decls,
        para_map: HashMap::new(),
        file_index: HashMap::new(),
        rec_file: HashMap::new(),
        file_status,
        file_path,
        ins: Vec::new(),
        lines: Vec::new(),
        cur_line: 1,
        fixups: Vec::new(),
        label_defs: HashMap::new(),
        cur_par: 0,
        next_label: 0,
        para_exit: None,
        loop_stack: Vec::new(),
        done: Vec::new(),
        thru: Vec::new(),
        done_thru: Vec::new(),
    };

    // ---- pass 5: codegen each unit under its own name scopes ----
    let mut prologue: Vec<Option<(Vec<Ins>, Vec<u32>)>> = vec![None; progs.len()];
    for u in 0..progs.len() {
        cg.in_entry = u == entry;
        cg.var_index = unit_var[u].clone();
        if progs[u].initial && u != entry {
            cg.groups = unit_groups[u].clone();
            prologue[u] = Some(initial_prologue(&mut cg, &progs[u], &unit_var[u], &unit_linkage[u]));
        }
        cg.groups = unit_groups[u].clone();
        cg.para_map = unit_para_map[u].clone();
        cg.cond_index = unit_cond[u].clone();
        cg.file_index = unit_file_index[u].clone();
        cg.rec_file = unit_rec_file[u].clone();
        for (k, (name, body, body_lines)) in progs[u].paragraphs.iter().enumerate() {
            let gpi = unit_paras[u][k];
            cg.cur_par = gpi;
            cg.ins = Vec::new();
            cg.lines = Vec::new();
            cg.fixups = Vec::new();
            cg.cur_line = body_lines.first().copied().unwrap_or(1);
            cg.para_exit = None;
            cg.gen_stmts(body, body_lines)?;
            // EXIT PARAGRAPH lands on the paragraph's own Ret, so a PERFORM
            // returns to its caller and fall-through continues to the next
            // paragraph exactly as if the body had run to its end.
            if let Some(l) = cg.para_exit.take() {
                cg.label_defs.insert(l, (cg.cur_par, cg.here()));
            }
            cg.emit(Ins::Ret);
            let fixups_local: Vec<(usize, Target)> =
                cg.fixups.iter().map(|(i, t)| (*i, t.clone())).collect();
            let chunk_ins = std::mem::take(&mut cg.ins);
            let chunk_lines = std::mem::take(&mut cg.lines);
            cg.done.push((chunk_ins, chunk_lines, fixups_local));
            cg.done_thru.push(std::mem::take(&mut cg.thru));
            let _ = name;
        }
    }

    // ---- layout: entry unit first; Halt barrier between units ----
    let mut ins: Vec<Ins> = Vec::new();
    let mut lines: Vec<u32> = Vec::new();
    let mut par_base = vec![0usize; total_paras];
    let mut unit_base = vec![0usize; progs.len()];
    for (ui, &u) in order.iter().enumerate() {
        unit_base[u] = ins.len();
        // an INITIAL program sets its WORKING-STORAGE back on every CALL,
        // before its first paragraph (which a PERFORM may run without it)
        if let Some((pi, pl)) = &prologue[u] {
            ins.extend(pi.iter().cloned());
            lines.extend(pl.iter().copied());
        }
        for &gpi in &unit_paras[u] {
            par_base[gpi] = ins.len();
            let (ci, cl, _) = &cg.done[gpi];
            ins.extend(ci.iter().cloned());
            lines.extend(cl.iter().copied());
        }
        if ui + 1 < order.len() {
            // barrier: a unit that falls off its end halts cleanly instead
            // of running into the next unit's first paragraph
            ins.push(Ins::Halt);
            lines.push(0);
        }
    }

    // ---- where each paragraph and unit ends: its trailing Ret ----
    let par_end = |gpi: usize| par_base[gpi] + cg.done[gpi].0.len() - 1;
    let para_ends: Vec<usize> = (0..total_paras).map(par_end).collect();
    let unit_end: Vec<Option<usize>> = (0..progs.len())
        .map(|u| unit_paras[u].last().map(|&g| par_end(g)))
        .collect();
    // (call site, the Ret that ends what it runs)
    let mut call_ends: Vec<(usize, usize)> = Vec::new();
    for gpi in 0..total_paras {
        let unit = unit_of_par[gpi];
        for (local, target) in cg.done[gpi].2.iter() {
            let site = par_base[gpi] + *local;
            let end = match target {
                Target::Para(name) => {
                    let last = cg.done_thru[gpi].iter()
                        .find(|(l, _)| l == local).map(|(_, n)| n.as_str())
                        .unwrap_or(name.as_str());
                    match unit_para_map[unit].get(last) {
                        Some(&p) => para_ends[p],
                        None => continue, // reported when the fixup resolves
                    }
                }
                Target::Unit(u2) => match unit_end[*u2] {
                    Some(e) => e,
                    None => continue,
                },
                Target::Label(_) => continue,
            };
            call_ends.push((site, end));
        }
    }
    let mut para_ends = para_ends;

    // ---- resolve fixups ----
    for gpi in 0..total_paras {
        let unit = unit_of_par[gpi];
        for (local, target) in cg.done[gpi].2.iter() {
            let abs = par_base[gpi] + *local;
            let tgt = match target {
                Target::Label(l) => match cg.label_defs.get(l) {
                    Some((lp, pos)) => par_base[*lp] + *pos,
                    None => return Err(format!("internal: unresolved label {}", l)),
                },
                Target::Para(name) => match unit_para_map[unit].get(name.as_str()) {
                    Some(p) => par_base[*p],
                    None => return Err(format!("undefined paragraph '{}'", name)),
                },
                Target::Unit(u2) => unit_base[*u2],
            };
            ins[abs] = match &ins[abs] {
                Ins::Jmp(_) => Ins::Jmp(tgt),
                Ins::JmpT(_) => Ins::JmpT(tgt),
                Ins::JmpF(_) => Ins::JmpF(tgt),
                Ins::Call(_) => Ins::Call(tgt),
                Ins::CallUnit { binds, .. } => Ins::CallUnit { target: tgt, binds: binds.clone() },
                _ => return Err("internal: bad fixup slot".into()),
            };
        }
    }

    if optimize {
        // optimization: constant folding (semantics-preserving)
        let m1 = fold_constants(&mut ins, &mut lines);

        // optimization: dead code elimination (unreachable after Jmp/Halt)
        let m2 = dce(&mut ins, &mut lines);
        let remap = |x: usize| m2.get(m1[x]).copied().unwrap_or(NO_END);
        for ce in call_ends.iter_mut() {
            *ce = (remap(ce.0), remap(ce.1));
        }
        for e in para_ends.iter_mut() {
            *e = remap(*e);
        }
    }
    let mut ends_at = vec![NO_END; ins.len()];
    let mut is_end = vec![false; ins.len()];
    for &e in &para_ends {
        if e != NO_END {
            is_end[e] = true;
        }
    }
    for &(site, e) in &call_ends {
        if site != NO_END {
            ends_at[site] = e;
        }
    }

    let native_blocker = native_blocker(&ins);
    Ok(Compiled { ins, lines, strs: cg.strs, vars: cg.var_decls, cond88: cg.cond88_defs,
                  byte_groups, hexstrs: cg.hexstrs, return_code, mem_size: cg.mem_size,
                  native_blocker, ends_at, is_end, line_files, var_files,
                  collate: progs.iter().find_map(|p| p.collate.clone()) })
}

/// Stores that put an INITIAL program's WORKING-STORAGE back as the run
/// starts it (`vm::init_mem`): every elementary item to spaces or zero,
/// then each VALUE in slot order. LINKAGE, FILE SECTION and EXTERNAL items
/// keep what they hold.
fn initial_prologue(cg: &mut CG, prog: &Program, vars: &HashMap<String, usize>,
                    linkage: &[usize]) -> (Vec<Ins>, Vec<u32>) {
    let parents = layout_parents(&prog.data);
    let records: Vec<&str> = prog.files.iter().map(|f| f.record.as_str()).collect();
    let mut slots: Vec<usize> = Vec::new();
    for (k, d) in prog.data.iter().enumerate() {
        if d.level == 88 || d.external || d.name.starts_with("__") {
            continue;
        }
        let mut top = k;
        while let Some(p) = parents[top] {
            top = p;
        }
        let top = prog.data[top].name.as_str();
        if records.contains(&top) || prog.linkage.iter().any(|l| l == top) {
            continue;
        }
        let Some(&s) = vars.get(&d.name) else { continue };
        if linkage.contains(&s) {
            continue;
        }
        match cg.groups.get(&d.name) {
            Some(&(base, count, _, _)) => slots.extend(base..base + count),
            None => slots.push(s),
        }
    }
    slots.sort_unstable();
    slots.dedup();
    let saved = (std::mem::take(&mut cg.ins), std::mem::take(&mut cg.lines));
    cg.cur_line = 0;
    for &s in &slots {
        let d = &cg.var_decls[s];
        if d.group || d.redef {
            continue;
        }
        if d.alnum {
            let sp = " ".repeat(d.len.max(0) as usize);
            cg.push_item(&Item::Str(sp)).expect("a literal");
        } else {
            cg.emit(Ins::PushNum(0));
        }
        cg.emit(Ins::StoreVar(s));
    }
    for &s in &slots {
        let Some(init) = cg.var_decls[s].init.clone() else { continue };
        if !matches!(init, Item::Num(_) | Item::Str(_) | Item::Hex(_)) {
            continue;
        }
        let t = cg.push_item(&init).expect("a literal");
        cg.fit_to(s, false, t);
        cg.emit(Ins::StoreVar(s));
        cg.emit_alias(s);
    }
    let out = (std::mem::take(&mut cg.ins), std::mem::take(&mut cg.lines));
    (cg.ins, cg.lines) = saved;
    out
}

/// `a op b`: the result's type, and the scales to bring `a` and `b` to
/// before the operation (for `/`, the dividend's: it is scaled up so the
/// integer quotient has the result's decimal places). A result keeps at
/// most MAX_DIGITS digits: decimal places go first.
fn bin_nt(op: char, a: NT, b: NT) -> (NT, i32, i32) {
    match op {
        '+' | '-' => {
            let i = (a.i.max(b.i) + 1).min(MAX_DIGITS);
            let s = a.s.max(b.s).min((MAX_DIGITS - i).max(0));
            (NT { i, s }, s, s)
        }
        '*' => {
            let i = (a.i + b.i).min(MAX_DIGITS);
            let room = (MAX_DIGITS - a.i - b.i).max(0);
            // keep what decimal places fit, the larger side giving way
            let (mut sa, mut sb) = (a.s, b.s);
            while sa + sb > room {
                if sa >= sb { sa -= 1 } else { sb -= 1 }
            }
            (NT { i, s: sa + sb }, sa, sb)
        }
        _ => {
            // a / b at scale r: (a * 10^(r - a.s + b.s)) / b
            let i = (a.i + b.s).min(MAX_DIGITS);
            // every decimal place the 18 digits leave room for
            let r = (MAX_DIGITS - a.i - b.s).max(0);
            (NT { i, s: r }, r + b.s, b.s)
        }
    }
}

/// REM, MOD, SUM and MEAN as the expressions they are.
fn fn_expr(name: &str, args: &[Expr]) -> Result<Expr, String> {
    let bin = |op: char, a: Expr, b: Expr| Expr::Bin { op, lhs: Box::new(a), rhs: Box::new(b) };
    let call = |n: &str, a: Expr| Expr::Call { name: n.into(), args: vec![a] };
    // REM(a, b) = a - b * INTEGER-PART(a / b)
    let rem = |a: Expr, b: Expr| bin('-', a.clone(), bin('*', b.clone(), call("INTEGER-PART", bin('/', a, b))));
    Ok(match (name, args) {
        ("REM", [a, b]) => rem(a.clone(), b.clone()),
        // MOD takes the divisor's sign: REM(REM(a, b) + b, b)
        ("MOD", [a, b]) => rem(bin('+', rem(a.clone(), b.clone()), b.clone()), b.clone()),
        ("REM" | "MOD", _) => return Err(format!("{} takes exactly 2 arguments", name)),
        ("SUM" | "MEAN", [first, rest @ ..]) if !rest.is_empty() => {
            let mut e = first.clone();
            for a in rest {
                e = bin('+', e, a.clone());
            }
            if name == "MEAN" {
                e = bin('/', e, Expr::Num(Dec::int(args.len() as i64)));
            }
            e
        }
        ("SUM" | "MEAN", _) => return Err(format!("{} takes at least 2 arguments", name)),
        _ => return Err(format!("unknown function '{}'", name)),
    })
}

fn native_blocker(ins: &[Ins]) -> Option<String> {
    for i in ins {
        if !cfg!(target_os = "linux") && matches!(i, Ins::CCall { .. } | Ins::PushAddr { .. }) {
            return Some("CALL of a C function works on Linux only".to_string());
        }
    }
    None
}

// Dead-code elimination: keep instructions reachable from pc 0 or any
// Jmp/JmpT/JmpF/Call target, then remap branch immediates. Ret is
// treated as fall-through (conservative); Halt terminates.
fn dce(ins: &mut Vec<Ins>, lines: &mut Vec<u32>) -> Vec<usize> {
    let old = std::mem::take(ins);
    let old_lines = std::mem::take(lines);
    let n = old.len();
    let mut reach = vec![false; n];
    let mut stack = vec![0usize];
    reach[0] = true;
    while let Some(pc) = stack.pop() {
        let succs: Vec<usize> = match &old[pc] {
            Ins::Jmp(t) => vec![*t],
            Ins::JmpT(t) | Ins::JmpF(t) => vec![pc + 1, *t],
            Ins::Call(t) => vec![pc + 1, *t],
            Ins::CallUnit { target, .. } => vec![pc + 1, *target],
            Ins::Halt | Ins::Raise(_) => vec![],
            _ => vec![pc + 1],
        };
        for s in succs {
            if s < n && !reach[s] {
                reach[s] = true;
                stack.push(s);
            }
        }
    }
    let mut map = vec![0usize; n];
    let mut out: Vec<Ins> = Vec::with_capacity(n);
    let mut ol: Vec<u32> = Vec::with_capacity(n);
    for (i, it) in old.into_iter().enumerate() {
        if reach[i] {
            map[i] = out.len();
            out.push(it);
            ol.push(old_lines[i]);
        }
    }
    for it in out.iter_mut() {
        match it {
            Ins::Jmp(t) | Ins::JmpT(t) | Ins::JmpF(t) | Ins::Call(t) => *t = map[*t],
            Ins::CallUnit { target, .. } => *target = map[*target],
            _ => {}
        }
    }
    *ins = out;
    *lines = ol;
    // old index -> new index, NO_END for what was removed
    (0..n).map(|i| if reach[i] { map[i] } else { NO_END }).collect()
}

// ============================== Disassembler ==============================

pub fn disasm(comp: &Compiled) {
    for (pc, ins) in comp.ins.iter().enumerate() {
        print!("{:04}  ", pc);
        match ins {
            Ins::PushNum(n) => println!("PUSH {}", n),
            Ins::PushStr(i) => println!("PUSHSTR {:?}", comp.strs[*i]),
            Ins::LoadVar(i) => println!("LOAD {}", comp.vars[*i].name),
            Ins::LoadVarS(b, c, _dep) => println!("LOADS {}[1..{}]", comp.vars[*b].name, c),
            Ins::StoreVarS(b, c, _dep) => println!("STORS {}[1..{}]", comp.vars[*b].name, c),
            Ins::StoreVar(i) => println!("STORE {}", comp.vars[*i].name),
            Ins::LoadRef { base, sub, len, .. } => println!(
                "LOADREF {}{}(start{})", comp.vars[*base].name,
                if *sub { "(sub)" } else { "" }, if *len { ":len" } else { "" }),
            Ins::StoreRef { base, sub, len, .. } => println!(
                "STOREREF {}{}(start{})", comp.vars[*base].name,
                if *sub { "(sub)" } else { "" }, if *len { ":len" } else { "" }),
            Ins::DisplayPop => println!("DISPLAYPOP"),
            Ins::PushAddr { base, sub, refmod, .. } => println!(
                "PUSHADDR {}{}{}", comp.vars[*base].name,
                if *sub { "(sub)" } else { "" }, if *refmod { "(refmod)" } else { "" }),
            Ins::CCall { name, nargs, refs, wide } => println!(
                "CCALL {} args={} refs={:#b}{}", comp.strs[*name], nargs, refs,
                if *wide { " wide" } else { "" }),
            Ins::Add => println!("ADD"),
            Ins::Sub => println!("SUB"),
            Ins::Mul => println!("MUL"),
            Ins::Div => println!("DIV"),
            Ins::Cmp(op) => println!("CMP {:?}", op),
            Ins::Jmp(t) => println!("JMP {}", t),
            Ins::JmpT(t) => println!("JMPT {}", t),
            Ins::JmpF(t) => println!("JMPF {}", t),
            Ins::LAnd => println!("LAND"),
            Ins::LOr => println!("LOR"),
            Ins::FnLen => println!("FNLEN"),
            Ins::FnTrimLen => println!("FNTRIMLEN"),
            Ins::StrFn { v, f } => println!("STRFN {} f={}", comp.vars[*v].name, f),
            Ins::DisplayTrim(i) => println!("DISPTRIM {}", comp.vars[*i].name),
            Ins::Numval => println!("NUMVAL"),
            Ins::FnInt => println!("FNINT"),
            Ins::FnMax => println!("FNMAX"),
            Ins::FnMin => println!("FNMIN"),
            Ins::Call(t) => println!("CALL {}", t),
            Ins::CallUnit { target, binds } => {
                println!("CALLUNIT {} ({} binds)", target, binds.len());
                for b in binds {
                    println!("        bind {} -> {} {}{}",
                        b.src, b.dst,
                        if b.bytes { format!("bytes({}) ", b.len) } else { String::new() },
                        if b.writeback { "byref" } else { "bycontent" });
                }
            }
            Ins::Ret => println!("RET"),
            Ins::DisplayVar(i) => println!("DISPV {}", comp.vars[*i].name),
            Ins::DisplayVarS(b, c, _dep) => println!("DISPVS {}[1..{}]", comp.vars[*b].name, c),
            Ins::DisplayStr(i) => println!("DISPS {:?}", comp.strs[*i]),
            Ins::DisplayNum(n) => println!("DISPN {}", n),
            Ins::Newline => println!("NL"),
            Ins::Halt => println!("HALT"),
            Ins::Raise(i) => println!("RAISE {:?}", comp.strs[*i]),
            Ins::Cond88(i) => println!("COND88 #{} (parent {})", i, comp.cond88[*i].parent),
            Ins::OpenFile { name, fidx, mode, st } => println!(
                "OPENF {:?} slot={} mode={}{}",
                comp.strs[*name], fidx, mode,
                if *st != NO_STATUS { format!(" status={}", comp.vars[*st].name) } else { String::new() }),
            Ins::WriteRec { fidx, rec, len, st } => println!(
                "WRITER slot={} <- {} ({} bytes){}", fidx, comp.vars[*rec].name, len,
                if *st != NO_STATUS { format!(" status={}", comp.vars[*st].name) } else { String::new() }),
            Ins::ReadRec { fidx, rec, len, st } => println!(
                "READR slot={} -> {} ({} bytes){}", fidx, comp.vars[*rec].name, len,
                if *st != NO_STATUS { format!(" status={}", comp.vars[*st].name) } else { String::new() }),
            Ins::CloseFile { fidx } => println!("CLOSEF slot={}", fidx),
            Ins::Round(m) => println!("ROUND step={}", m),
            Ins::Scale(k) => println!("SCALE {}", k),
            Ins::AliasCopy { src, dst } => println!(
                "ALIAS {} := {}", comp.vars[*dst].name, comp.vars[*src].name),
            Ins::ByteSync { g, stored } => println!(
                "BYTESYNC g={} via {}", g, comp.vars[*stored].name),
            Ins::StrCat { parts, dst } => {
                println!("STRCAT -> {} ({} parts)", comp.vars[*dst].name, parts.len())
            }
            Ins::StrSplit { src, dests, tally, .. } => {
                println!(
                    "SPLIT -> {} dests, tally={:?}",
                    dests.len(),
                    tally.map(|t| comp.vars[t].name.clone())
                );
                let _ = src;
            }
            Ins::InspectCount { v, tally, mode, .. } => {
                println!("INSPECT-COUNT {} mode={} tally={}", comp.vars[*v].name, mode, comp.vars[*tally].name)
            }
            Ins::InspectReplace { v, mode, .. } => {
                println!("INSPECT-REPLACE {} mode={}", comp.vars[*v].name, mode)
            }
        }
    }
}

