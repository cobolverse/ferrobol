//! The AST. It describes what the source *says*, not what a back end makes
//! of it: names are uppercase, literals keep their text, abbreviated combined
//! relations (`A = 1 OR 2`) are already expanded into full relations, and
//! every statement has a position. Lowering (scaling, storage sizes, dialect
//! choices) is each compiler's business.

use crate::diag::Pos;

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

macro_rules! node {
    ($($item:item)*) => {
        $(
            #[derive(Debug, Clone, PartialEq)]
            #[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
            $item
        )*
    };
}

macro_rules! tagged {
    ($($item:item)*) => {
        $(
            #[derive(Debug, Clone, PartialEq)]
            #[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
            #[cfg_attr(feature = "serde", serde(tag = "type"))]
            $item
        )*
    };
}

macro_rules! plain_enum {
    ($($item:item)*) => {
        $(
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            #[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
            $item
        )*
    };
}

node! {
    /// Everything in one source file (after COPY): one or more programs.
    #[derive(Default)]
    pub struct SourceUnit {
        pub programs: Vec<Program>,
    }

    pub struct Program {
        pub name: String,
        /// `PROGRAM-ID. X AS "external-name"`.
        pub external_name: Option<String>,
        pub is_function: bool,
        pub attributes: Vec<String>, // INITIAL, RECURSIVE, COMMON
        pub pos: Pos,
        /// AUTHOR, DATE-WRITTEN, ...: (paragraph, comment entry).
        pub id_paragraphs: Vec<(String, String)>,
        pub environment: Environment,
        pub data: DataDivision,
        pub procedure: Option<ProcedureDivision>,
        /// Programs contained in this one (before its END PROGRAM).
        pub nested: Vec<Program>,
    }

    #[derive(Default)]
    pub struct Environment {
        pub source_computer: Option<String>,
        pub debugging_mode: bool,
        /// OBJECT-COMPUTER clauses as written (dialect-specific; a linter reads them).
        pub object_computer: Option<String>,
        pub special_names: SpecialNames,
        /// REPOSITORY paragraph as written; `FUNCTION ALL INTRINSIC` is also in `intrinsic_all`.
        pub repository: Option<String>,
        pub intrinsic_all: bool,
        pub files: Vec<SelectEntry>,
        pub io_control: Option<String>,
    }

    #[derive(Default)]
    pub struct SpecialNames {
        pub decimal_point_comma: bool,
        pub currency_sign: Option<String>,
        pub currency_picture_symbol: Option<String>,
        /// `CONSOLE IS CRT`, `C01 IS TOP-OF-PAGE`: (device or switch, mnemonic).
        pub mnemonics: Vec<(String, String)>,
        /// `SW1 ON STATUS IS SW-ON`: (device, condition name, on?).
        pub switch_conditions: Vec<(String, String, bool)>,
        pub classes: Vec<ClassDef>,
        pub crt_status: Option<String>,
        pub cursor: Option<String>,
        /// Anything else, as written (ALPHABET, SYMBOLIC CHARACTERS, LOCALE...).
        pub other: Vec<String>,
    }

    pub struct ClassDef {
        pub name: String,
        /// Literals, or (from, thru) ranges as literal text.
        pub ranges: Vec<(Literal, Option<Literal>)>,
    }

    pub struct SelectEntry {
        pub name: String,
        pub optional: bool,
        /// ASSIGN clause as written, each word or literal (`"data.txt"`, `DISK`, `WS-NAME`).
        pub assign: Vec<String>,
        pub organization: Organization,
        pub access: Access,
        pub record_key: Option<Ident>,
        pub alternate_keys: Vec<(Ident, bool)>, // (key, WITH DUPLICATES)
        pub relative_key: Option<Ident>,
        pub file_status: Option<Ident>,
        /// Clauses this parser keeps but does not interpret (LOCK MODE, RESERVE, SHARING...).
        pub other: Vec<String>,
        pub pos: Pos,
    }

    #[derive(Default)]
    pub struct DataDivision {
        pub files: Vec<FileDescription>,
        pub working_storage: Vec<DataItem>,
        pub local_storage: Vec<DataItem>,
        pub linkage: Vec<DataItem>,
        pub screen: Vec<DataItem>,
        /// REPORT and COMMUNICATION sections as written (not parsed).
        pub other_sections: Vec<(String, String)>,
    }

    pub struct FileDescription {
        pub name: String,
        /// FD or SD
        pub sort: bool,
        pub record_min: Option<u32>,
        pub record_max: Option<u32>,
        pub record_depending: Option<Ident>,
        pub block_contains: Option<String>,
        pub recording_mode: Option<String>,
        pub label_records: Option<String>,
        pub linage: Option<String>,
        /// Clauses kept as written (VALUE OF, DATA RECORDS, CODE-SET...).
        pub other: Vec<String>,
        /// Extension (`fd_status`): `FD f STATUS IS x`, the file status on the FD.
        #[cfg_attr(feature = "serde", serde(default))]
        pub file_status: Option<Ident>,
        pub records: Vec<DataItem>,
        pub pos: Pos,
    }

    /// A data description entry, with its subordinate entries as children
    /// (level 88 and 66 entries are children of the item they follow).
    pub struct DataItem {
        pub level: u8,
        /// None for FILLER and for an omitted name.
        pub name: Option<String>,
        pub redefines: Option<String>,
        pub picture: Option<Picture>,
        pub usage: Option<Usage>,
        pub sign: Option<SignClause>,
        pub occurs: Option<Occurs>,
        /// Extension (`repeated_occurs`): further OCCURS on the same entry,
        /// outermost first after `occurs` (`OCCURS 3 OCCURS 4`: 3 rows of 4).
        #[cfg_attr(feature = "serde", serde(default))]
        pub inner_occurs: Vec<Occurs>,
        pub value: Option<Value>,
        /// Level 88: the values and ranges.
        pub condition_values: Vec<CondValue>,
        /// Extension (`value_any`): `88 C VALUE ANY`, always true.
        #[cfg_attr(feature = "serde", serde(default))]
        pub condition_any: bool,
        /// Level 88 `WHEN SET TO FALSE IS literal`.
        pub false_value: Option<Value>,
        pub justified: bool,
        pub blank_when_zero: bool,
        pub synchronized: bool,
        pub external: bool,
        pub external_name: Option<String>,
        pub global: bool,
        pub based: bool,
        /// Level 66: RENAMES a [THRU b].
        pub renames: Option<(Ident, Option<Ident>)>,
        /// Level 78 (Micro Focus) and `CONSTANT AS`: the constant's value.
        pub constant: Option<Expr>,
        /// SCREEN SECTION and other clauses kept as written.
        pub other: Vec<String>,
        pub children: Vec<DataItem>,
        pub pos: Pos,
    }

    /// A PICTURE string and what it means.
    pub struct Picture {
        /// As written: `S9(5)V99`.
        pub text: String,
        /// Repetitions expanded: `S99999V99`.
        pub expanded: String,
        pub category: PicCategory,
        /// Character positions (display size before USAGE; S counts only if SIGN SEPARATE).
        pub size: u32,
        /// Digit positions (9 and P; in edited pictures also Z, *, and floating insertion characters).
        pub digits: u32,
        /// Digits right of the decimal point (negative with trailing P's).
        pub scale: i32,
        pub signed: bool,
    }

    pub struct SignClause {
        pub leading: bool,
        pub separate: bool,
    }

    pub struct Occurs {
        pub min: u32,
        pub max: u32,
        /// `OCCURS 1 TO 10 DEPENDING ON N`.
        pub depending_on: Option<Ident>,
        /// (ascending?, key names)
        pub keys: Vec<(bool, Vec<Ident>)>,
        pub indexed_by: Vec<String>,
    }

    pub struct CondValue {
        pub from: Value,
        pub thru: Option<Value>,
    }

    pub struct ProcedureDivision {
        pub using: Vec<UsingParam>,
        pub returning: Option<Ident>,
        pub declaratives: Vec<Section>,
        /// Paragraphs before the first SECTION header (or all of them, when
        /// there are no sections) are in a section with an empty name.
        pub sections: Vec<Section>,
        pub pos: Pos,
    }

    pub struct UsingParam {
        pub mode: PassMode,
        pub name: Ident,
        pub optional: bool,
    }

    pub struct Section {
        pub name: String,
        pub segment: Option<u32>,
        /// `USE ...` for a declarative section, as written.
        pub use_statement: Option<String>,
        pub paragraphs: Vec<Paragraph>,
        pub pos: Pos,
    }

    /// Sentences before the first paragraph header of a section are in a
    /// paragraph with an empty name.
    pub struct Paragraph {
        pub name: String,
        pub sentences: Vec<Sentence>,
        pub pos: Pos,
    }

    pub struct Sentence {
        pub statements: Vec<Statement>,
        pub pos: Pos,
    }

    pub struct Statement {
        pub pos: Pos,
        /// Where the statement's last token starts (its scope terminator, if it
        /// has one; the period that ends a sentence is not part of it).
        #[cfg_attr(feature = "serde", serde(default))]
        pub end: Pos,
        pub stmt: Stmt,
    }

    /// A data reference: `A OF B (I, J + 1) (2:3)`.
    pub struct Ident {
        pub name: String,
        pub qualifiers: Vec<String>,
        pub subscripts: Vec<Subscript>,
        pub refmod: Option<RefMod>,
        pub pos: Pos,
    }

    pub struct RefMod {
        pub start: Box<Expr>,
        pub length: Option<Box<Expr>>,
    }

    pub struct FunctionCall {
        pub name: String,
        pub args: Vec<Expr>,
        /// `TRAILING` in `FUNCTION TRIM(X TRAILING)`, `ANYCASE` in `NUMVAL-C(X ANYCASE)`.
        pub modifier: Option<String>,
        pub refmod: Option<RefMod>,
    }

    /// A target of a receiving operation, with its ROUNDED phrase.
    pub struct Target {
        pub ident: Ident,
        pub rounded: Option<Rounded>,
    }

    pub struct Rounded {
        /// `ROUNDED MODE IS NEAREST-EVEN`, or None for plain ROUNDED.
        pub mode: Option<String>,
    }

    pub struct Handler {
        pub kind: HandlerKind,
        /// `NOT ON SIZE ERROR`, `NOT AT END`...
        pub not: bool,
        pub body: Vec<Statement>,
    }

    pub struct CallArg {
        pub mode: PassMode,
        /// None for OMITTED.
        pub value: Option<Operand>,
    }

    pub struct WhenClause {
        /// One entry per WHEN line sharing the body; each has one object per subject.
        pub conditions: Vec<Vec<EvalObject>>,
        pub body: Vec<Statement>,
    }

    pub struct PerformTarget {
        pub from: String,
        pub thru: Option<String>,
    }

    pub struct VaryingClause {
        pub var: Ident,
        pub from: Expr,
        pub by: Expr,
        pub until: Cond,
    }

    pub struct StringSource {
        pub items: Vec<Operand>,
        /// None = DELIMITED BY SIZE.
        pub delimiter: Option<Operand>,
    }

    pub struct UnstringDelim {
        pub all: bool,
        /// None = DELIMITED BY SIZE (extension `unstring_by_size`): the whole source.
        pub value: Option<Operand>,
    }

    pub struct UnstringTarget {
        pub target: Ident,
        pub delimiter_in: Option<Ident>,
        pub count_in: Option<Ident>,
    }

    pub struct BeforeAfter {
        pub after: bool,
        pub value: Operand,
    }

    pub struct TallyFor {
        pub counter: Ident,
        pub items: Vec<TallyItem>,
    }

    pub struct TallyItem {
        pub mode: InspectMode,
        /// None for CHARACTERS.
        pub value: Option<Operand>,
        pub bounds: Vec<BeforeAfter>,
    }

    pub struct ReplaceItem {
        pub mode: InspectMode,
        /// None for CHARACTERS.
        pub from: Option<Operand>,
        pub to: Operand,
        pub bounds: Vec<BeforeAfter>,
    }

    pub struct Converting {
        pub from: Operand,
        pub to: Operand,
        pub bounds: Vec<BeforeAfter>,
    }

    pub struct OpenEntry {
        pub mode: OpenMode,
        pub files: Vec<String>,
    }

    pub struct Advancing {
        pub before: bool,
        pub how: AdvanceHow,
    }

    pub struct SortKey {
        pub ascending: bool,
        pub keys: Vec<Ident>,
    }

    pub struct InitReplacing {
        pub category: String,
        pub value: Operand,
    }

    pub struct SearchWhen {
        pub cond: Cond,
        /// None for NEXT SENTENCE.
        pub body: Option<Vec<Statement>>,
    }

    pub struct Literal {
        /// As written, prefix and quotes included: `X'4142'`, `"IT""S"`, `-12.5`.
        pub text: String,
        pub kind: LitKind,
        /// Content of an alphanumeric literal (doubled quotes undone,
        /// `&`-concatenation applied); the number for a numeric one.
        pub value: String,
    }
}

tagged! {
    pub enum Usage {
        Display,
        /// BINARY, COMP, COMPUTATIONAL, COMP-4 (digits from the PICTURE)
        Binary,
        /// COMP-5 / COMP-X / COMP-N: native binary
        NativeBinary { word: String },
        /// COMP-3, PACKED-DECIMAL
        Packed,
        /// COMP-6: unsigned packed
        PackedUnsigned,
        /// COMP-1 / FLOAT-SHORT, COMP-2 / FLOAT-LONG, FLOAT-EXTENDED, FLOAT-DECIMAL-n...
        Float { word: String },
        /// BINARY-CHAR, BINARY-SHORT, BINARY-LONG, BINARY-DOUBLE...: no PICTURE
        FixedBinary { word: String, signed: bool },
        Index,
        Pointer { word: String },
        National,
        Other { word: String },
    }

    pub enum Value {
        Literal { lit: Literal },
        Figurative { fig: Figurative, all: bool },
        /// `ALL "AB"`
        AllLiteral { lit: Literal },
    }

    pub enum Subscript {
        Expr { expr: Expr },
        /// `ALL` (in function arguments)
        All,
    }

    pub enum Operand {
        Ident { ident: Ident },
        Literal { lit: Literal },
        Figurative { fig: Figurative },
        AllLiteral { lit: Literal },
        Function { call: FunctionCall },
        LengthOf { ident: Ident },
        AddressOf { ident: Ident },
    }

    pub enum Expr {
        Operand { operand: Operand },
        Neg { expr: Box<Expr> },
        Plus { expr: Box<Expr> },
        Binary { op: BinOp, left: Box<Expr>, right: Box<Expr> },
    }

    pub enum Cond {
        Relation { left: Expr, op: RelOp, right: Expr },
        Class { operand: Expr, class: ClassTest, not: bool },
        Sign { operand: Expr, sign: SignTest, not: bool },
        /// An 88-level condition name (or switch status).
        Name { ident: Ident },
        Omitted { ident: Ident, not: bool },
        Not { cond: Box<Cond> },
        And { left: Box<Cond>, right: Box<Cond> },
        Or { left: Box<Cond>, right: Box<Cond> },
    }

    pub enum ClassTest {
        Numeric,
        Alphabetic,
        AlphabeticLower,
        AlphabeticUpper,
        /// A class from SPECIAL-NAMES.
        Named { name: String },
    }

    pub enum EvalSubject {
        True,
        False,
        Expr { expr: Expr },
        Cond { cond: Cond },
    }

    pub enum EvalObject {
        Any,
        True,
        False,
        Cond { cond: Cond },
        Value { not: bool, from: Expr, thru: Option<Expr> },
    }

    pub enum PerformKind {
        Once,
        Times { count: Operand },
        Until { test_after: bool, cond: Cond },
        Varying { test_after: bool, clauses: Vec<VaryingClause> },
        Forever,
    }

    pub enum AdvanceHow {
        Lines { count: Operand },
        Page,
        Mnemonic { name: String },
    }

    pub enum SortInput {
        Using { files: Vec<String> },
        Procedure { target: PerformTarget },
        None,
    }

    pub enum SortOutput {
        Giving { files: Vec<String> },
        Procedure { target: PerformTarget },
        None,
    }

    pub enum SetAction {
        To { value: Operand },
        ToTrue,
        ToFalse,
        ToOn,
        ToOff,
        ToNull,
        UpBy { value: Operand },
        DownBy { value: Operand },
        ToEntry { value: Operand },
        ToAddressOf { ident: Ident },
    }

    pub enum ExitKind {
        Plain,
        Program { returning: Option<Operand> },
        Perform { cycle: bool },
        Paragraph,
        Section,
        Function,
    }

    pub enum Branch {
        NextSentence,
        Statements { body: Vec<Statement> },
    }

    pub enum StopKind {
        Run { returning: Option<Operand> },
        Literal { value: Operand },
    }

    pub enum Stmt {
        Accept { target: Ident, from: Option<Vec<String>>, handlers: Vec<Handler> },
        Display { items: Vec<Operand>, upon: Option<String>, no_advancing: bool, handlers: Vec<Handler> },
        Move { corresponding: bool, from: Operand, to: Vec<Ident> },
        /// ADD/SUBTRACT: `operands` TO/FROM `to`, or GIVING (`to` then holds the
        /// TO/FROM operand, if any, as an unrounded Target). A SUBTRACT with an
        /// empty `from` (extension `subtract_without_from`) subtracts from 0.
        Add { corresponding: bool, operands: Vec<Operand>, to: Vec<Target>, giving: Vec<Target>, handlers: Vec<Handler> },
        Subtract { corresponding: bool, operands: Vec<Operand>, from: Vec<Target>, giving: Vec<Target>, handlers: Vec<Handler> },
        /// `MULTIPLY operand BY targets` (no GIVING), or `MULTIPLY operand BY by GIVING giving`.
        Multiply { operand: Operand, by: Vec<Target>, by_operand: Option<Operand>, giving: Vec<Target>, handlers: Vec<Handler> },
        /// `DIVIDE operand INTO targets`, `DIVIDE operand INTO|BY other GIVING giving [REMAINDER r]`.
        Divide { operand: Operand, into: bool, targets: Vec<Target>, other: Option<Operand>, giving: Vec<Target>, remainder: Option<Ident>, handlers: Vec<Handler> },
        Compute { targets: Vec<Target>, expr: Expr, handlers: Vec<Handler> },
        Initialize { targets: Vec<Ident>, with_filler: bool, to_value: Option<String>, replacing: Vec<InitReplacing>, to_default: bool },
        If { cond: Cond, then: Branch, otherwise: Option<Branch> },
        Evaluate { subjects: Vec<EvalSubject>, whens: Vec<WhenClause>, other: Option<Vec<Statement>> },
        Perform { target: Option<PerformTarget>, kind: PerformKind, body: Option<Vec<Statement>> },
        GoTo { targets: Vec<String>, depending: Option<Ident> },
        Alter { pairs: Vec<(String, String)> },
        Call { program: Operand, using: Vec<CallArg>, returning: Option<Ident>, handlers: Vec<Handler> },
        Cancel { programs: Vec<Operand> },
        Stop { kind: StopKind },
        GoBack { returning: Option<Operand> },
        Exit { kind: ExitKind },
        Continue,
        NextSentence,
        String { sources: Vec<StringSource>, into: Ident, pointer: Option<Ident>, handlers: Vec<Handler> },
        /// `counts`: extension `unstring_counts` (`COUNTS IN C1 C2`), empty otherwise.
        Unstring { source: Operand, delimiters: Vec<UnstringDelim>, into: Vec<UnstringTarget>, pointer: Option<Ident>, tallying: Option<Ident>, #[cfg_attr(feature = "serde", serde(default))] counts: Vec<Ident>, handlers: Vec<Handler> },
        Inspect { target: Operand, tallying: Vec<TallyFor>, replacing: Vec<ReplaceItem>, converting: Option<Converting> },
        Set { targets: Vec<Operand>, action: SetAction },
        Search { all: bool, table: Ident, varying: Option<Ident>, at_end: Option<Vec<Statement>>, whens: Vec<SearchWhen> },
        Open { entries: Vec<OpenEntry> },
        Close { files: Vec<String> },
        Read { file: String, next: bool, previous: bool, into: Option<Ident>, key: Option<Ident>, handlers: Vec<Handler> },
        Write { record: Ident, from: Option<Operand>, advancing: Option<Advancing>, handlers: Vec<Handler> },
        Rewrite { record: Ident, from: Option<Operand>, handlers: Vec<Handler> },
        Delete { file: String, handlers: Vec<Handler> },
        Start { file: String, key: Option<(RelOp, Ident)>, handlers: Vec<Handler> },
        Sort { file: Ident, keys: Vec<SortKey>, duplicates: bool, collating: Option<String>, input: SortInput, output: SortOutput },
        Merge { file: String, keys: Vec<SortKey>, collating: Option<String>, using: Vec<String>, output: SortOutput },
        Release { record: Ident, from: Option<Operand> },
        Return { file: String, into: Option<Ident>, handlers: Vec<Handler> },
        Allocate { target: Ident, initialized: bool, returning: Option<Ident> },
        Free { targets: Vec<Ident> },
        Entry { name: Literal, using: Vec<UsingParam> },
        Unlock { file: String },
        Commit,
        Rollback,
        /// `EXEC SQL ... END-EXEC`: language and body as written.
        Exec { language: String, body: String },
        /// A statement this parser could not read; an error diagnostic says why.
        Unparsed { verb: String, text: String },
    }
}

plain_enum! {
    pub enum Organization { Sequential, LineSequential, Relative, Indexed, Unspecified }
    pub enum Access { Sequential, Random, Dynamic, Unspecified }
    pub enum PicCategory { Alphabetic, Alphanumeric, AlphanumericEdited, Numeric, NumericEdited, National, NationalEdited, Boolean }
    pub enum Figurative { Zero, Space, HighValue, LowValue, Quote, Null }
    pub enum LitKind { Numeric, Float, Alphanumeric, Hex, National, NationalHex, NullTerminated, Boolean, BooleanHex }
    pub enum PassMode { Reference, Content, Value }
    pub enum BinOp { Add, Sub, Mul, Div, Pow }
    pub enum RelOp { Eq, Ne, Lt, Le, Gt, Ge }
    pub enum SignTest { Positive, Negative, Zero }
    pub enum HandlerKind { SizeError, AtEnd, InvalidKey, Overflow, Exception, EndOfPage }
    pub enum InspectMode { Characters, All, Leading, First, Trailing }
    pub enum OpenMode { Input, Output, InputOutput, Extend }
}

impl RelOp {
    pub fn negate(self) -> RelOp {
        match self {
            RelOp::Eq => RelOp::Ne,
            RelOp::Ne => RelOp::Eq,
            RelOp::Lt => RelOp::Ge,
            RelOp::Le => RelOp::Gt,
            RelOp::Gt => RelOp::Le,
            RelOp::Ge => RelOp::Lt,
        }
    }
    pub fn symbol(self) -> &'static str {
        match self {
            RelOp::Eq => "=",
            RelOp::Ne => "<>",
            RelOp::Lt => "<",
            RelOp::Le => "<=",
            RelOp::Gt => ">",
            RelOp::Ge => ">=",
        }
    }
}

impl BinOp {
    pub fn symbol(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Pow => "**",
        }
    }
}

impl Ident {
    pub fn simple(name: &str, pos: Pos) -> Ident {
        Ident {
            name: name.to_string(),
            qualifiers: vec![],
            subscripts: vec![],
            refmod: None,
            pos,
        }
    }
}

impl DataItem {
    pub fn new(level: u8, pos: Pos) -> DataItem {
        DataItem {
            level,
            name: None,
            redefines: None,
            picture: None,
            usage: None,
            sign: None,
            occurs: None,
            value: None,
            condition_values: vec![],
            condition_any: false,
            inner_occurs: vec![],
            false_value: None,
            justified: false,
            blank_when_zero: false,
            synchronized: false,
            external: false,
            external_name: None,
            global: false,
            based: false,
            renames: None,
            constant: None,
            other: vec![],
            children: vec![],
            pos,
        }
    }

    /// Depth-first walk of this item and everything under it.
    pub fn walk<'a>(&'a self, f: &mut dyn FnMut(&'a DataItem)) {
        f(self);
        for c in &self.children {
            c.walk(f);
        }
    }
}

impl Program {
    /// Every statement in the procedure division (and nested bodies), depth first.
    pub fn statements(&self) -> Vec<&Statement> {
        let mut out = vec![];
        if let Some(pd) = &self.procedure {
            for s in pd.declaratives.iter().chain(pd.sections.iter()) {
                for p in &s.paragraphs {
                    for se in &p.sentences {
                        for st in &se.statements {
                            collect_stmts(st, &mut out);
                        }
                    }
                }
            }
        }
        out
    }
}

fn collect_stmts<'a>(s: &'a Statement, out: &mut Vec<&'a Statement>) {
    out.push(s);
    let kids = |v: &'a Vec<Statement>, out: &mut Vec<&'a Statement>| {
        for k in v {
            collect_stmts(k, out);
        }
    };
    let handlers = |h: &'a Vec<Handler>, out: &mut Vec<&'a Statement>| {
        for x in h {
            for k in &x.body {
                collect_stmts(k, out);
            }
        }
    };
    match &s.stmt {
        Stmt::If { then, otherwise, .. } => {
            if let Branch::Statements { body } = then {
                kids(body, out);
            }
            if let Some(Branch::Statements { body }) = otherwise {
                kids(body, out);
            }
        }
        Stmt::Evaluate { whens, other, .. } => {
            for w in whens {
                kids(&w.body, out);
            }
            if let Some(o) = other {
                kids(o, out);
            }
        }
        Stmt::Perform { body: Some(b), .. } => kids(b, out),
        Stmt::Search { at_end, whens, .. } => {
            if let Some(a) = at_end {
                kids(a, out);
            }
            for w in whens {
                if let Some(b) = &w.body {
                    kids(b, out);
                }
            }
        }
        Stmt::Accept { handlers: h, .. }
        | Stmt::Display { handlers: h, .. }
        | Stmt::Add { handlers: h, .. }
        | Stmt::Subtract { handlers: h, .. }
        | Stmt::Multiply { handlers: h, .. }
        | Stmt::Divide { handlers: h, .. }
        | Stmt::Compute { handlers: h, .. }
        | Stmt::Call { handlers: h, .. }
        | Stmt::String { handlers: h, .. }
        | Stmt::Unstring { handlers: h, .. }
        | Stmt::Read { handlers: h, .. }
        | Stmt::Write { handlers: h, .. }
        | Stmt::Rewrite { handlers: h, .. }
        | Stmt::Delete { handlers: h, .. }
        | Stmt::Start { handlers: h, .. }
        | Stmt::Return { handlers: h, .. } => handlers(h, out),
        _ => {}
    }
}
