// ============================== AST ==============================

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CmpOp { Eq, Ne, Lt, Le, Gt, Ge }

#[derive(Debug, Clone)]
pub enum Item {
    Num(Dec),
    Str(String),
    /// Hex literal `X'0123AB'`: true raw storage bytes. In the VM these
    /// travel as `Str` whose chars *are* the bytes (Latin-1 convention);
    /// the native backend's string pool stores them raw (see
    /// `Compiled::hexstrs`). Used for byte-level REDEFINES inspection and
    /// COMP-3 values.
    Hex(Vec<u8>),
    Var(String),
    /// `NAME(i)` / `NAME(i,j)` — subscripted reference into an OCCURS table
    Sub(String, Vec<Expr>),
    /// `NAME(start:len)` or `NAME(i)(start:len)`: bytes of an item, by
    /// reference modification (no length: to the item's end)
    RefMod(RefMod),
}

/// A reference-modified item: `name`, its subscripts if any, and the
/// 1-based start and optional length of the bytes.
#[derive(Debug, Clone)]
pub struct RefMod {
    pub name: String,
    pub subs: Option<Vec<Expr>>,
    pub start: Expr,
    pub len: Option<Expr>,
}

#[derive(Debug, Clone)]
pub enum Expr {
    Num(Dec),
    Var(String),
    Bin { op: char, lhs: Box<Expr>, rhs: Box<Expr> },
    /// Intrinsic function call: LENGTH, INTEGER, MAX, MIN, SUM, MEAN
    Call { name: String, args: Vec<Expr> },
    /// `NAME(index)` — subscripted reference into an OCCURS table (1-based)
    Subscript { name: String, indexes: Vec<Expr> },
}

#[derive(Debug, Clone)]
pub enum Operand { Num(Dec), Var(String) }

/// A numeric literal: `m` scaled by 10^`s`, so 12.50 is m 1250, s 2. A
/// value on the value stack is an integer like `m` too; its scale is known
/// when the bytecode is generated (a field's is its decimal places).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dec {
    pub m: i64,
    pub s: i32,
}

/// 10^k, saturating, for 0 <= k.
pub fn pow10(k: i32) -> i64 {
    10i64.checked_pow(k.max(0) as u32).unwrap_or(i64::MAX)
}

/// `m` scaled from 10^`from` to 10^`to`: multiplied (saturating) or
/// divided, truncating toward zero.
pub fn rescale(m: i64, from: i32, to: i32) -> i64 {
    if to >= from {
        m.saturating_mul(pow10(to - from))
    } else if from - to > 18 {
        0
    } else {
        m / pow10(from - to)
    }
}

impl Dec {
    pub const ZERO: Dec = Dec { m: 0, s: 0 };
    pub fn int(n: i64) -> Dec {
        Dec { m: n, s: 0 }
    }
    /// The value at scale `s`, truncated toward zero.
    pub fn at(self, s: i32) -> i64 {
        rescale(self.m, self.s, s)
    }
    /// The value, if it is a whole number.
    pub fn whole(self) -> Option<i64> {
        let w = self.at(0);
        (rescale(w, 0, self.s) == self.m).then_some(w)
    }
    /// Digits before the decimal point (at least 1).
    pub fn int_digits(self) -> i32 {
        let w = self.at(0).unsigned_abs();
        let mut n = 1;
        let mut x = w / 10;
        while x > 0 {
            n += 1;
            x /= 10;
        }
        n
    }
}

impl std::ops::Neg for Dec {
    type Output = Dec;
    fn neg(self) -> Dec {
        Dec { m: -self.m, s: self.s }
    }
}

#[derive(Debug, Clone)]
#[allow(dead_code)] // some variant fields (e.g. MULTIPLY/DIVIDE `by`) are
                    // parsed for completeness but not yet consumed
pub enum Stmt {
    Display(Vec<Item>),
    /// `refmod` = (start, length) of the receiving bytes, when the
    /// receiving item is reference-modified.
    Move { src: Item, dst: String, sub: Option<Vec<Expr>>, refmod: Option<(Expr, Option<Expr>)> },
    /// `base` is the TO/FROM operand (None for a bare GIVING form, which
    /// seeds from zero); `into` is the destination (the GIVING target when
    /// present, else `base`).
    Add { operands: Vec<Operand>, base: Option<String>, into: String, rounded: bool },
    Subtract { operands: Vec<Operand>, base: Option<String>, into: String, rounded: bool },
    Compute { var: String, sub: Option<Vec<Expr>>, expr: Expr, rounded: bool },
    /// Computes (`body`) checked for a size error: a result whose
    /// integer part doesn't fit its item leaves the item as it was. After
    /// them `on` runs if any result didn't fit, else `not_on`.
    SizeChecked { body: Vec<Stmt>, on: Vec<Stmt>, not_on: Vec<Stmt> },
    Multiply { a: Operand, b: Operand, by: bool, giving: Option<String>, rounded: bool },
    Divide { a: Operand, b: Operand, by: bool, giving: Option<String>, rounded: bool },
    If { cond: Cond, then_body: Vec<Stmt>, else_body: Vec<Stmt> },
    PerformPara(String),
    /// COMPUTE dst ROUNDED MODE IS mode = expr.
    RoundStore { expr: Expr, dst: String, mode: RoundMode },
    /// PERFORM a THRU b: run from a's start until b's end.
    PerformThru(String, String),
    PerformTimes { count: i64, body: Vec<Stmt> },
    /// `step` runs after each pass of `body`, before the test: the
    /// increment of a desugared PERFORM VARYING. EXIT PERFORM CYCLE lands
    /// on it, so a cycled pass still advances the loop variable.
    PerformUntil { cond: Cond, body: Vec<Stmt>, step: Vec<Stmt> },
    Evaluate { subject: Option<Item>, whens: Vec<(EvalWhen, Vec<Stmt>)>, other: Vec<Stmt> },
    StringConcat { parts: Vec<StringPart>, into: String },
    Unstring {
        src: Item,
        default_delim: Option<Delim>,
        dests: Vec<(String, Option<Delim>)>,
        tally: Option<String>,
        /// DELIMITED BY ALL: a run of the delimiter is one delimiter.
        all: bool,
    },
    Inspect { v: String, tally: Option<InspectFor>, replace: Option<InspectReplace> },
    GoTo(String),
    GoBack,
    StopRun,
    Continue,
    /// `SET cond TO TRUE`: store the condition name's first value into
    /// its parent item.
    SetTrue(String),
    /// Plain `EXIT` — a no-op that only marks the end of a paragraph.
    Exit,
    /// `EXIT PARAGRAPH` — jump to the end of the current paragraph (its
    /// implicit return), skipping the statements after it.
    ExitParagraph,
    /// `EXIT PERFORM` / `EXIT PERFORM CYCLE` inside an inline PERFORM:
    /// leave the loop, or skip to its next iteration.
    ExitPerform { cycle: bool },
    /// `EXIT PROGRAM` — GOBACK in a called unit; ignored in the entry unit.
    ExitProgram,
    /// Rewrite an alphanumeric item in place for an intrinsic function's
    /// result: left-justify it (TRIM), or change its case.
    StrFn { var: String, f: StrFnKind },
    /// `CALL 'name' USING [BY REFERENCE|BY CONTENT] arg, ... [RETURNING field]`
    /// — a static call to another program unit in the same source file.
    /// Each USING argument carries its passing mode; RETURNING is an extra
    /// by-reference argument bound to the callee's last LINKAGE parameter.
    ///
    /// When no unit of the file has that name, the CALL is a call of a C
    /// function instead (`cargs`), as `cobc -fstatic-call` makes it.
    /// `unit_err` says why `args` can't bind to a COBOL unit (an argument
    /// that isn't a plain data name), if so.
    Call {
        name: String,
        args: Vec<(String, Pass)>,
        returning: Option<String>,
        cargs: Vec<CArg>,
        unit_err: Option<String>,
    },
    // ---- file I/O ----
    Open { file: String, mode: FileMode },
    Write { record: String },
    /// `into` = None reads into the file's own record.
    Read { file: String, into: Option<String>, at_end: Vec<Stmt>, not_at_end: Vec<Stmt> },
    Close { file: String },
}

/// One argument of a call of a C function. Every argument travels as a
/// 64-bit integer: BY VALUE the item's integer value, BY REFERENCE the
/// address of its bytes (of the slice, when reference-modified).
#[derive(Debug, Clone)]
pub enum CArg {
    Value(Expr),
    Ref { name: String, subs: Option<Vec<Expr>>, refmod: Option<(Expr, Option<Expr>)> },
    /// An argument a C call can't take, with the reason.
    Bad(String),
}

/// What `Stmt::StrFn` does to its item.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StrFnKind {
    /// Drop the leading spaces, padding with spaces on the right.
    LeftJustify,
    Upper,
    Lower,
}

impl StrFnKind {
    pub fn code(self) -> u8 {
        match self {
            StrFnKind::LeftJustify => 0,
            StrFnKind::Upper => 1,
            StrFnKind::Lower => 2,
        }
    }
}

/// Argument passing mode for CALL ... USING.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pass {
    /// BY REFERENCE (the default): the callee sees the caller's field and
    /// writes propagate back on return.
    Ref,
    /// BY CONTENT / BY VALUE: copy in only; writes stay in the callee.
    Content,
}

/// ROUNDED MODE IS ... (plain ROUNDED is NEAREST-AWAY-FROM-ZERO).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RoundMode {
    AwayFromZero,
    NearestAwayFromZero,
    NearestEven,
    NearestTowardZero,
    TowardGreater,
    TowardLesser,
    Truncation,
}

/// File access mode for OPEN.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FileMode {
    Input,
    Output,
    /// OPEN EXTEND: write after what the file holds (create it if missing).
    Extend,
}

/// A FILE SECTION entry: `FD name.` with its 01-level record area.
#[derive(Debug, Clone)]
pub struct FileDecl {
    pub name: String,
    pub record: String,
    /// Optional `STATUS IS var` area (two characters) receiving I/O codes.
    pub status: Option<String>,
    /// The file's name on disk, from `SELECT ... ASSIGN TO "name"` (else
    /// the FD's name).
    pub path: Option<String>,
    /// ORGANIZATION IS LINE SEQUENTIAL: a record is a line of text.
    pub line: bool,
    /// `RECORD IS VARYING ... DEPENDING ON n`: each record is as long as
    /// `n` says, written after a 4-byte length (as GnuCOBOL writes it).
    pub depending: Option<String>,
}

/// A condition: either a relational comparison, a bare truth test
/// (88-level condition name, or a numeric/string literal), or an
/// AND/OR combination of those.
#[derive(Debug, Clone)]
pub enum Cond {
    Cmp { lhs: Item, op: CmpOp, rhs: Item },
    /// A comparison with arithmetic on a side (`IF BLEN + MV <= 1000`):
    /// both sides are numeric expressions.
    CmpExpr { lhs: Expr, op: CmpOp, rhs: Expr },
    Test { item: Item, not: bool },
    And(Box<Cond>, Box<Cond>),
    Or(Box<Cond>, Box<Cond>),
    /// Logical negation (from `NOT (...)` or `NOT` before a simple cond).
    Not(Box<Cond>),
}

/// The selector part of one WHEN clause of an EVALUATE.
#[derive(Debug, Clone)]
pub enum EvalWhen {
    /// `EVALUATE TRUE WHEN a > 1 AND b < 5` — conjunction of comparisons.
    Cond { pairs: Vec<(bool, Item, CmpOp, Item)> },
    /// `EVALUATE x WHEN 1, 2, "A"` — equality against any listed value.
    Values { items: Vec<Item> },
    /// `EVALUATE TRUE WHEN IS-OK AND NOT IS-BAD` — condition-name tests.
    Test { items: Vec<(Item, bool)> },
    /// `EVALUATE TRUE WHEN a > 1 AND b < 5`: any condition.
    Full(Cond),
}

/// Delimiter for STRING / UNSTRING.
#[derive(Debug, Clone)]
pub enum Delim {
    Size,
    Space,
    Lit(String),
}

#[derive(Debug, Clone)]
pub struct StringPart {
    pub src: Item,
    pub delim: Option<Delim>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InspectMode {
    All,
    Leading,
    Trailing,
}

#[derive(Debug, Clone)]
pub enum InspectTarget {
    Lit(String),
    Spaces,
}

#[derive(Debug, Clone)]
pub struct InspectFor {
    pub var: String,
    pub mode: InspectMode,
    pub target: InspectTarget,
}

#[derive(Debug, Clone)]
pub struct InspectReplace {
    pub mode: InspectMode,
    pub from: String,
    pub to: String,
}

/// Spec of an 88-level condition name: `VALUE n`, `VALUE lo THRU hi`,
/// `VALUE ANY`, or `VALUE "str"`.
#[derive(Debug, Clone)]
pub struct Cond88Spec {
    pub any: bool,
    pub lo: Option<Dec>,
    pub hi: Option<Dec>,
    pub sval: Option<String>,
}

#[derive(Debug, Clone)]
#[allow(dead_code)] // `level` is parsed for structure but not read downstream
pub struct DataItem {
    pub name: String,
    pub level: u8,
    pub alnum: bool,
    pub int_digits: i32,
    pub dec_digits: i32,
    pub len: i32, // total characters (for X fields)
    pub rtrim: bool, // hidden result of FUNCTION TRIM: DISPLAY, STRING and LENGTH see it without trailing spaces
    pub value: Option<Item>,
    pub cond88: Option<Cond88Spec>, // set when level == 88
    pub occurs: Vec<i32>, // OCCURS dimensions (empty = plain item; several = nested table)
    pub odo: Option<String>, // DEPENDING ON var name (None = fixed-length table)
    pub any_length: bool, // LINKAGE `PIC X ANY LENGTH`: sized by its callers' arguments
    pub redefines: Option<String>, // REDEFINES <name>: this item overlays that one
    pub comp3: bool, // USAGE COMP-3 / PACKED-DECIMAL: packed-decimal storage bytes (true nibble packing when overlaid by a REDEFINES X-field)
    pub signed: bool, // PIC carried a leading S: negative values get true storage sign (overpunch / D nibble)
    /// How a numeric item's value is laid out in storage.
    pub usage: Usage,
    /// Storage bytes when the USAGE fixes them (BINARY-CHAR 1, BINARY-SHORT
    /// 2, BINARY-LONG 4, BINARY-DOUBLE 8); 0 = derived from the PICTURE.
    pub bin_bytes: i32,
    /// A group item: no PICTURE, its storage is its subordinate items'.
    pub group: bool,
    pub external: bool, // EXTERNAL (or inside an EXTERNAL record): one storage shared by every unit declaring it
}

/// Storage layout of a numeric item, as GnuCOBOL lays it out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Usage {
    /// ASCII digits, the sign overpunched on the last one.
    Display,
    /// COMP-3 / PACKED-DECIMAL: two digits a byte, sign in the last nibble.
    Packed,
    /// BINARY / COMP / COMP-4: big-endian two's complement.
    BinBig,
    /// COMP-5 and BINARY-CHAR/SHORT/LONG/DOUBLE: the machine's byte order.
    BinNative,
}

#[derive(Debug)]
pub struct Program {
    pub program_id: String,
    pub data: Vec<DataItem>,
    pub files: Vec<FileDecl>,
    /// (paragraph name, statements, source line of each statement)
    pub paragraphs: Vec<(String, Vec<Stmt>, Vec<u32>)>,
    /// LINKAGE SECTION parameter names, in declaration order. A program
    /// unit reached by CALL binds its USING arguments (plus RETURNING) to
    /// these slots, positionally.
    pub linkage: Vec<String>,
    /// PROGRAM-ID ... IS INITIAL: its WORKING-STORAGE is back to its
    /// initial values each time it is called.
    pub initial: bool,
    /// PROGRAM COLLATING SEQUENCE: each byte's weight in comparisons of
    /// text (no two the same), when the program names an ALPHABET.
    pub collate: Option<Vec<u8>>,
}


impl DataItem {
    /// Storage bytes of one occurrence, as GnuCOBOL lays it out (binary
    /// items sized 1-2-4-8 by their digits). A group's comes from
    /// `layout_parents` / `assign_group_sizes`.
    pub fn elem_size(&self) -> usize {
        if self.level == 88 {
            return 0;
        }
        if self.group || self.alnum {
            return self.len.max(0) as usize;
        }
        let nd = (self.int_digits + self.dec_digits).max(1);
        match self.usage {
            Usage::Display => nd as usize,
            Usage::Packed => ((nd + 2) / 2) as usize,
            Usage::BinBig | Usage::BinNative => {
                if self.bin_bytes > 0 {
                    self.bin_bytes as usize
                } else if nd <= 2 {
                    1
                } else if nd <= 4 {
                    2
                } else if nd <= 9 {
                    4
                } else {
                    8
                }
            }
        }
    }

    /// Occurrences of this item under its own OCCURS clauses.
    pub fn own_count(&self) -> usize {
        self.occurs.iter().map(|n| (*n).max(1) as usize).product()
    }
}

/// The parent of each data item (index into `items`), by level numbers;
/// None for a level-01/77 item and for 88-level condition names.
pub fn layout_parents(items: &[DataItem]) -> Vec<Option<usize>> {
    let mut parents = vec![None; items.len()];
    let mut stack: Vec<usize> = Vec::new();
    for (k, it) in items.iter().enumerate() {
        if it.level == 88 {
            continue;
        }
        if it.level == 1 || it.level == 77 {
            stack.clear();
        }
        while let Some(&top) = stack.last() {
            if items[top].level >= it.level {
                stack.pop();
            } else {
                break;
            }
        }
        parents[k] = stack.last().copied();
        stack.push(k);
    }
    parents
}

/// Give every group item its length: its subordinate items' storage, each
/// times its OCCURS, a REDEFINES over an earlier item taking no storage of
/// its own unless it runs past that item's end.
pub fn assign_group_sizes(items: &mut [DataItem]) {
    let parents = layout_parents(items);
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); items.len()];
    for (k, p) in parents.iter().enumerate() {
        if let Some(p) = p {
            children[*p].push(k);
        }
    }
    fn size_of(k: usize, items: &mut [DataItem], children: &[Vec<usize>]) -> usize {
        if items[k].group {
            let mut cur = 0usize;
            let mut start: std::collections::HashMap<String, usize> = Default::default();
            for &c in &children[k] {
                let total = size_of(c, items, children) * items[c].own_count();
                let at = match items[c].redefines.as_ref().and_then(|r| start.get(r)) {
                    Some(&s) => s,
                    None => {
                        let s = cur;
                        start.insert(items[c].name.clone(), s);
                        s
                    }
                };
                cur = cur.max(at + total);
            }
            items[k].len = cur as i32;
            items[k].int_digits = cur as i32;
        }
        items[k].elem_size()
    }
    for k in 0..items.len() {
        if parents[k].is_none() && items[k].level != 88 {
            size_of(k, items, &children);
        }
    }
}
