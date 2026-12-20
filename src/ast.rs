// ============================== AST ==============================

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CmpOp { Eq, Ne, Lt, Le, Gt, Ge }

#[derive(Debug, Clone)]
pub enum Item {
    Num(i64),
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
}

#[derive(Debug, Clone)]
pub enum Expr {
    Num(i64),
    Var(String),
    Bin { op: char, lhs: Box<Expr>, rhs: Box<Expr> },
    /// Intrinsic function call: LENGTH, INTEGER, MAX, MIN, SUM, MEAN
    Call { name: String, args: Vec<Expr> },
    /// `NAME(index)` — subscripted reference into an OCCURS table (1-based)
    Subscript { name: String, indexes: Vec<Expr> },
}

#[derive(Debug, Clone)]
pub enum Operand { Num(i64), Var(String) }

#[derive(Debug, Clone)]
#[allow(dead_code)] // some variant fields (e.g. MULTIPLY/DIVIDE `by`) are
                    // parsed for completeness but not yet consumed
pub enum Stmt {
    Display(Vec<Item>),
    Move { src: Item, dst: String, sub: Option<Vec<Expr>> },
    /// `base` is the TO/FROM operand (None for a bare GIVING form, which
    /// seeds from zero); `into` is the destination (the GIVING target when
    /// present, else `base`).
    Add { operands: Vec<Operand>, base: Option<String>, into: String, rounded: bool },
    Subtract { operands: Vec<Operand>, base: Option<String>, into: String, rounded: bool },
    Compute { var: String, sub: Option<Vec<Expr>>, expr: Expr, rounded: bool },
    Multiply { a: Operand, b: Operand, by: bool, giving: Option<String>, rounded: bool },
    Divide { a: Operand, b: Operand, by: bool, giving: Option<String>, rounded: bool },
    If { cond: Cond, then_body: Vec<Stmt>, else_body: Vec<Stmt> },
    PerformPara(String),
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
    },
    Inspect { v: String, tally: Option<InspectFor>, replace: Option<InspectReplace> },
    GoTo(String),
    GoBack,
    StopRun,
    Continue,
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
    Call { name: String, args: Vec<(String, Pass)>, returning: Option<String> },
    // ---- file I/O ----
    Open { file: String, mode: FileMode },
    Write { record: String },
    /// `into` = None reads into the file's own record.
    Read { file: String, into: Option<String>, at_end: Vec<Stmt>, not_at_end: Vec<Stmt> },
    Close { file: String },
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

/// File access mode for OPEN.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FileMode {
    Input,
    Output,
}

/// A FILE SECTION entry: `FD name.` with its 01-level record area.
#[derive(Debug, Clone)]
pub struct FileDecl {
    pub name: String,
    pub record: String,
    /// Optional `STATUS IS var` area (two characters) receiving I/O codes.
    pub status: Option<String>,
}

/// A condition: either a relational comparison, a bare truth test
/// (88-level condition name, or a numeric/string literal), or an
/// AND/OR combination of those.
#[derive(Debug, Clone)]
pub enum Cond {
    Cmp { lhs: Item, op: CmpOp, rhs: Item },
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
    pub lo: Option<i64>,
    pub hi: Option<i64>,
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
    pub external: bool, // EXTERNAL (or inside an EXTERNAL record): one storage shared by every unit declaring it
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
}

