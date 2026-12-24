//! WebAssembly encoding: code buffers with symbolic calls, an assembler
//! for the run-time routines in `rt.wat`, and the module writer.

use std::collections::{BTreeMap, HashMap};

/// The WebAssembly value types ferrobol uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ty {
    I32,
    I64,
}

impl Ty {
    pub fn byte(self) -> u8 {
        match self {
            Ty::I32 => 0x7F,
            Ty::I64 => 0x7E,
        }
    }
    fn parse(s: &str) -> Ty {
        match s {
            "i32" => Ty::I32,
            "i64" => Ty::I64,
            _ => panic!("rt.wat: type {}", s),
        }
    }
}

/// A function's parameter and result types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sig {
    pub params: Vec<Ty>,
    pub results: Vec<Ty>,
}

pub fn uleb(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7F) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

pub fn sleb(out: &mut Vec<u8>, mut v: i64) {
    loop {
        let b = (v & 0x7F) as u8;
        v >>= 7;
        if (v == 0 && b & 0x40 == 0) || (v == -1 && b & 0x40 != 0) {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

/// Instructions, with calls by name: a function's index is known only once
/// every function the module needs is.
#[derive(Debug, Clone, Default)]
pub struct Code {
    pub bytes: Vec<u8>,
    calls: Vec<(usize, String)>,
}

/// Opcodes the code generator emits directly.
pub mod op {
    pub const UNREACHABLE: u8 = 0x00;
    pub const BLOCK: u8 = 0x02;
    pub const LOOP: u8 = 0x03;
    pub const IF: u8 = 0x04;
    pub const ELSE: u8 = 0x05;
    pub const END: u8 = 0x0B;
    pub const BR: u8 = 0x0C;
    pub const BR_IF: u8 = 0x0D;
    pub const BR_TABLE: u8 = 0x0E;
    pub const RETURN: u8 = 0x0F;
    pub const DROP: u8 = 0x1A;
    pub const LOCAL_GET: u8 = 0x20;
    pub const LOCAL_SET: u8 = 0x21;
    pub const LOCAL_TEE: u8 = 0x22;
    pub const GLOBAL_GET: u8 = 0x23;
    pub const GLOBAL_SET: u8 = 0x24;
    pub const I32_LOAD: u8 = 0x28;
    pub const I64_LOAD: u8 = 0x29;
    pub const I32_LOAD8_U: u8 = 0x2D;
    pub const I64_LOAD8_S: u8 = 0x30;
    pub const I64_LOAD8_U: u8 = 0x31;
    pub const I64_LOAD16_S: u8 = 0x32;
    pub const I64_LOAD16_U: u8 = 0x33;
    pub const I64_LOAD32_S: u8 = 0x34;
    pub const I64_LOAD32_U: u8 = 0x35;
    pub const I64_STORE: u8 = 0x37;
    pub const I32_STORE8: u8 = 0x3A;
    pub const I64_STORE8: u8 = 0x3C;
    pub const I64_STORE16: u8 = 0x3D;
    pub const I64_STORE32: u8 = 0x3E;
    pub const I32_EQZ: u8 = 0x45;
    pub const I32_EQ: u8 = 0x46;
    pub const I32_NE: u8 = 0x47;
    pub const I32_LT_S: u8 = 0x48;

    pub const I32_GT_S: u8 = 0x4A;
    pub const I32_LE_S: u8 = 0x4C;
    pub const I32_GE_S: u8 = 0x4E;
    pub const I64_EQZ: u8 = 0x50;
    pub const I64_EQ: u8 = 0x51;
    pub const I64_NE: u8 = 0x52;
    pub const I64_LT_S: u8 = 0x53;
    pub const I64_GT_S: u8 = 0x55;
    pub const I64_LE_S: u8 = 0x57;
    pub const I64_GE_S: u8 = 0x59;
    pub const I32_ADD: u8 = 0x6A;
    pub const I32_SUB: u8 = 0x6B;
    pub const I32_MUL: u8 = 0x6C;
    pub const I32_AND: u8 = 0x71;
    pub const I32_OR: u8 = 0x72;
    pub const I32_SHL: u8 = 0x74;
    pub const I64_ADD: u8 = 0x7C;
    pub const I64_SUB: u8 = 0x7D;
    pub const I64_MUL: u8 = 0x7E;
    pub const I64_DIV_S: u8 = 0x7F;
    pub const I64_REM_S: u8 = 0x81;
    pub const I64_AND: u8 = 0x83;
    pub const I32_WRAP_I64: u8 = 0xA7;
    pub const I64_EXTEND_I32_S: u8 = 0xAC;
    pub const I64_EXTEND_I32_U: u8 = 0xAD;
}

impl Code {
    pub fn new() -> Code {
        Code::default()
    }
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
    /// Only an `i32.const`.
    pub fn is_const(&self) -> bool {
        self.bytes.len() > 1 && self.bytes[0] == 0x41
            && self.bytes[1..].iter().position(|b| b & 0x80 == 0) == Some(self.bytes.len() - 2)
    }
    pub fn op(&mut self, b: u8) -> &mut Code {
        self.bytes.push(b);
        self
    }
    /// An instruction with one unsigned immediate (a local, a label, ...).
    pub fn op_u(&mut self, b: u8, n: usize) -> &mut Code {
        self.bytes.push(b);
        uleb(&mut self.bytes, n as u64);
        self
    }
    pub fn i32c(&mut self, n: i64) -> &mut Code {
        self.bytes.push(0x41);
        sleb(&mut self.bytes, n as i32 as i64);
        self
    }
    pub fn i64c(&mut self, n: i64) -> &mut Code {
        self.bytes.push(0x42);
        sleb(&mut self.bytes, n);
        self
    }
    /// A load or store; unaligned accesses are allowed, so the alignment
    /// hint is always 1 byte.
    pub fn mem(&mut self, b: u8, offset: usize) -> &mut Code {
        self.bytes.push(b);
        self.bytes.push(0);
        uleb(&mut self.bytes, offset as u64);
        self
    }
    /// `block`, `loop` or `if` without a result.
    pub fn open(&mut self, b: u8) -> &mut Code {
        self.bytes.push(b);
        self.bytes.push(0x40);
        self
    }
    pub fn call(&mut self, f: &str) -> &mut Code {
        self.bytes.push(0x10);
        self.calls.push((self.bytes.len(), f.to_string()));
        self
    }
    pub fn add(&mut self, c: &Code) -> &mut Code {
        let at = self.bytes.len();
        self.bytes.extend_from_slice(&c.bytes);
        self.calls.extend(c.calls.iter().map(|(p, f)| (p + at, f.clone())));
        self
    }
    /// `memory.fill`: address, byte and count are on the stack.
    pub fn fill(&mut self) -> &mut Code {
        self.bytes.extend_from_slice(&[0xFC, 11, 0]);
        self
    }
    fn link(&self, index: &HashMap<String, usize>) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.bytes.len() + self.calls.len());
        let mut at = 0;
        for (p, f) in &self.calls {
            out.extend_from_slice(&self.bytes[at..*p]);
            uleb(&mut out, *index.get(f).unwrap_or_else(|| panic!("no function ${}", f)) as u64);
            at = *p;
        }
        out.extend_from_slice(&self.bytes[at..]);
        out
    }
}

/// A function's locals (after its parameters) and code.
#[derive(Debug, Clone)]
pub struct Func {
    pub name: String,
    pub sig: Sig,
    pub locals: Vec<Ty>,
    pub code: Code,
}

// ============================== rt.wat ==============================

/// One node of the text format: a word, or a parenthesized list.
#[derive(Debug, Clone)]
enum Node {
    Word(String),
    List(Vec<Node>),
}

impl Node {
    fn word(&self) -> &str {
        match self {
            Node::Word(w) => w,
            Node::List(_) => panic!("rt.wat: a word was expected, not {:?}", self),
        }
    }
    fn list(&self) -> &[Node] {
        match self {
            Node::List(l) => l,
            Node::Word(w) => panic!("rt.wat: a list was expected, not {}", w),
        }
    }
    fn head(&self) -> &str {
        match self {
            Node::List(l) if !l.is_empty() => l[0].word(),
            _ => "",
        }
    }
}

fn read_nodes(text: &str) -> Vec<Node> {
    let mut stack: Vec<Vec<Node>> = vec![Vec::new()];
    for line in text.lines() {
        let line = line.split(";;").next().unwrap_or("");
        let mut word = String::new();
        for c in line.chars().chain(" ".chars()) {
            if c == '(' || c == ')' || c.is_whitespace() {
                if !word.is_empty() {
                    let w = Node::Word(std::mem::take(&mut word));
                    stack.last_mut().expect("rt.wat: unbalanced )").push(w);
                }
                if c == '(' {
                    stack.push(Vec::new());
                } else if c == ')' {
                    let l = stack.pop().expect("rt.wat: unbalanced )");
                    stack.last_mut().expect("rt.wat: unbalanced )").push(Node::List(l));
                }
            } else {
                word.push(c);
            }
        }
    }
    assert_eq!(stack.len(), 1, "rt.wat: unbalanced (");
    stack.pop().unwrap()
}

/// The run-time routines, read but not yet assembled.
pub struct Runtime {
    funcs: HashMap<String, Vec<Node>>,
}

/// What the routines' `$NAMES` stand for. Asked only for what an assembled
/// routine uses, so unused texts and globals stay out of the module.
pub trait Env {
    fn constant(&mut self, name: &str) -> i64;
    fn global(&mut self, name: &str) -> usize;
}

struct FuncAsm<'a> {
    locals: HashMap<String, usize>,
    labels: Vec<String>,
    env: &'a mut dyn Env,
    code: Code,
}

impl Default for Runtime {
    fn default() -> Self {
        Runtime::new()
    }
}

impl Runtime {
    pub fn new() -> Runtime {
        let mut funcs = HashMap::new();
        for n in read_nodes(include_str!("rt.wat")) {
            let l = n.list();
            assert_eq!(l[0].word(), "func");
            funcs.insert(l[1].word()[1..].to_string(), l[2..].to_vec());
        }
        Runtime { funcs }
    }

    pub fn has(&self, name: &str) -> bool {
        self.funcs.contains_key(name)
    }

    /// Assemble routine `name` with the given addresses and globals.
    pub fn assemble(&self, name: &str, env: &mut dyn Env) -> Func {
        let mut a = FuncAsm {
            locals: HashMap::new(),
            labels: Vec::new(),
            env,
            code: Code::new(),
        };
        let mut sig = Sig { params: Vec::new(), results: Vec::new() };
        let mut locals = Vec::new();
        for n in &self.funcs[name] {
            match n.head() {
                "param" | "local" => {
                    let l = n.list();
                    let ty = Ty::parse(l[2].word());
                    a.locals.insert(l[1].word().to_string(), a.locals.len());
                    if n.head() == "param" {
                        sig.params.push(ty);
                    } else {
                        locals.push(ty);
                    }
                }
                "result" => sig.results.push(Ty::parse(n.list()[1].word())),
                _ => a.expr(n),
            }
        }
        Func { name: name.to_string(), sig, locals, code: a.code }
    }
}

impl FuncAsm<'_> {
    fn number(&mut self, w: &str) -> i64 {
        if let Some(n) = w.strip_prefix('$') {
            return self.env.constant(n);
        }
        if let Some(c) = w.strip_prefix('\'') {
            return c.as_bytes()[0] as i64;
        }
        w.parse().unwrap_or_else(|_| panic!("rt.wat: number {}", w))
    }

    fn local(&self, w: &str) -> usize {
        *self.locals.get(w).unwrap_or_else(|| panic!("rt.wat: no local {}", w))
    }

    fn label(&self, w: &str) -> usize {
        self.labels.iter().rev().position(|l| l == w)
            .unwrap_or_else(|| panic!("rt.wat: no label {}", w))
    }

    fn body(&mut self, label: &str, nodes: &[Node]) {
        self.labels.push(label.to_string());
        for n in nodes {
            self.expr(n);
        }
        self.labels.pop();
    }

    fn expr(&mut self, n: &Node) {
        let l = n.list();
        let head = l[0].word().to_string();
        match head.as_str() {
            "block" | "loop" => {
                self.code.open(if head == "block" { op::BLOCK } else { op::LOOP });
                self.body(l[1].word(), &l[2..]);
                self.code.op(op::END);
            }
            "if" => {
                self.expr(&l[1]);
                self.code.open(op::IF);
                self.body("", &l[2].list()[1..]);
                if let Some(e) = l.get(3) {
                    self.code.op(op::ELSE);
                    self.body("", &e.list()[1..]);
                }
                self.code.op(op::END);
            }
            "br" | "br_if" => {
                for x in &l[2..] {
                    self.expr(x);
                }
                let d = self.label(l[1].word());
                self.code.op_u(if head == "br" { op::BR } else { op::BR_IF }, d);
            }
            "call" => {
                for x in &l[2..] {
                    self.expr(x);
                }
                self.code.call(&l[1].word()[1..]);
            }
            "local.get" => {
                let i = self.local(l[1].word());
                self.code.op_u(op::LOCAL_GET, i);
            }
            "local.set" => {
                self.expr(&l[2]);
                let i = self.local(l[1].word());
                self.code.op_u(op::LOCAL_SET, i);
            }
            "global.get" => {
                let i = self.env.global(&l[1].word()[1..]);
                self.code.op_u(op::GLOBAL_GET, i);
            }
            "global.set" => {
                self.expr(&l[2]);
                let i = self.env.global(&l[1].word()[1..]);
                self.code.op_u(op::GLOBAL_SET, i);
            }
            "i32.const" => {
                let v = self.number(l[1].word());
                self.code.i32c(v);
            }
            "i64.const" => {
                let v = self.number(l[1].word());
                self.code.i64c(v);
            }
            _ => {
                let mut offset = 0;
                for x in &l[1..] {
                    match x {
                        Node::Word(w) => {
                            let n = w.strip_prefix("offset=").expect("rt.wat: offset=");
                            offset = n.parse().expect("rt.wat: offset");
                        }
                        Node::List(_) => self.expr(x),
                    }
                }
                self.plain(&head, offset);
            }
        }
    }

    fn plain(&mut self, name: &str, offset: usize) {
        let loads = [
            ("i32.load", 0x28), ("i32.load8_u", 0x2D), ("i64.load8_s", 0x30), ("i64.load8_u", 0x31),
            ("i32.store", 0x36), ("i32.store8", 0x3A), ("i64.store8", 0x3C),
        ];
        if let Some((_, b)) = loads.iter().find(|(n, _)| *n == name) {
            self.code.mem(*b, offset);
            return;
        }
        let b = match name {
            "unreachable" => 0x00,
            "return" => 0x0F,
            "drop" => 0x1A,
            "select" => 0x1B,
            "i32.eqz" => 0x45,
            "i32.eq" => 0x46,
            "i32.ne" => 0x47,
            "i32.lt_s" => 0x48,
            "i32.lt_u" => 0x49,
            "i32.gt_u" => 0x4B,
            "i32.le_u" => 0x4D,
            "i32.ge_u" => 0x4F,
            "i64.lt_s" => 0x53,
            "i64.lt_u" => 0x54,
            "i64.gt_s" => 0x55,
            "i64.ge_s" => 0x59,
            "i32.add" => 0x6A,
            "i32.sub" => 0x6B,
            "i32.mul" => 0x6C,
            "i32.div_u" => 0x6E,
            "i32.rem_u" => 0x70,
            "i32.and" => 0x71,
            "i32.or" => 0x72,
            "i32.xor" => 0x73,
            "i32.shl" => 0x74,
            "i32.shr_u" => 0x76,
            "i64.add" => 0x7C,
            "i64.sub" => 0x7D,
            "i64.mul" => 0x7E,
            "i64.div_s" => 0x7F,
            "i64.div_u" => 0x80,
            "i64.rem_u" => 0x82,
            "i64.or" => 0x84,
            "i64.shl" => 0x86,
            "i64.shr_u" => 0x88,
            "i32.wrap_i64" => 0xA7,
            "i64.extend_i32_u" => 0xAD,
            "memory.copy" => {
                self.code.bytes.extend_from_slice(&[0xFC, 10, 0, 0]);
                return;
            }
            "memory.fill" => {
                self.code.fill();
                return;
            }
            _ => panic!("rt.wat: instruction {}", name),
        };
        self.code.op(b);
    }
}

// ============================== modules ==============================

/// Everything that goes into the module file.
pub struct Module {
    /// (module, name, signature); the name is also how code calls it.
    pub imports: Vec<(String, String, Sig)>,
    pub funcs: Vec<Func>,
    /// Initial values of the mutable globals.
    pub globals: Vec<(Ty, i64)>,
    pub pages: usize,
    /// Initial memory contents: (address, bytes).
    pub data: Vec<(usize, Vec<u8>)>,
    /// The function exported as `_start`.
    pub start: String,
}

fn section(out: &mut Vec<u8>, id: u8, count: usize, body: &[u8]) {
    if count == 0 {
        return;
    }
    let mut head = Vec::new();
    uleb(&mut head, count as u64);
    out.push(id);
    uleb(out, (head.len() + body.len()) as u64);
    out.extend_from_slice(&head);
    out.extend_from_slice(body);
}

fn name(out: &mut Vec<u8>, s: &str) {
    uleb(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

impl Module {
    /// The names of the functions `f` calls.
    pub fn callees(f: &Func) -> impl Iterator<Item = &str> {
        f.code.calls.iter().map(|(_, n)| n.as_str())
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut types: Vec<Sig> = Vec::new();
        let mut type_of = |s: &Sig| -> usize {
            types.iter().position(|t| t == s).unwrap_or_else(|| {
                types.push(s.clone());
                types.len() - 1
            })
        };
        let mut index: HashMap<String, usize> = HashMap::new();
        let mut imports = Vec::new();
        for (m, n, s) in &self.imports {
            index.insert(n.clone(), index.len());
            name(&mut imports, m);
            name(&mut imports, n.strip_prefix("env.").unwrap_or(n));
            imports.push(0);
            uleb(&mut imports, type_of(s) as u64);
        }
        let mut decls = Vec::new();
        for f in &self.funcs {
            index.insert(f.name.clone(), index.len());
            uleb(&mut decls, type_of(&f.sig) as u64);
        }
        let mut code = Vec::new();
        for f in &self.funcs {
            let mut runs: Vec<(usize, Ty)> = Vec::new();
            for t in &f.locals {
                match runs.last_mut() {
                    Some((n, u)) if u == t => *n += 1,
                    _ => runs.push((1, *t)),
                }
            }
            let mut body = Vec::new();
            uleb(&mut body, runs.len() as u64);
            for (n, t) in runs {
                uleb(&mut body, n as u64);
                body.push(t.byte());
            }
            body.extend_from_slice(&f.code.link(&index));
            body.push(op::END);
            uleb(&mut code, body.len() as u64);
            code.extend_from_slice(&body);
        }
        let mut tys = Vec::new();
        for t in &types {
            tys.push(0x60);
            for side in [&t.params, &t.results] {
                uleb(&mut tys, side.len() as u64);
                tys.extend(side.iter().map(|x| x.byte()));
            }
        }
        let mut globals = Vec::new();
        for (t, v) in &self.globals {
            globals.push(t.byte());
            globals.push(1);
            globals.push(if *t == Ty::I32 { 0x41 } else { 0x42 });
            sleb(&mut globals, *v);
            globals.push(op::END);
        }
        let mut memory = vec![0];
        uleb(&mut memory, self.pages as u64);
        let mut exports = Vec::new();
        name(&mut exports, "memory");
        exports.extend_from_slice(&[2, 0]);
        name(&mut exports, "_start");
        exports.push(0);
        uleb(&mut exports, index[&self.start] as u64);
        let mut data = Vec::new();
        for (at, b) in &self.data {
            data.push(0);
            data.push(0x41);
            sleb(&mut data, *at as i64);
            data.push(op::END);
            uleb(&mut data, b.len() as u64);
            data.extend_from_slice(b);
        }

        let mut out = b"\0asm\x01\0\0\0".to_vec();
        section(&mut out, 1, types.len(), &tys);
        section(&mut out, 2, self.imports.len(), &imports);
        section(&mut out, 3, self.funcs.len(), &decls);
        section(&mut out, 5, 1, &memory);
        section(&mut out, 6, self.globals.len(), &globals);
        section(&mut out, 7, 2, &exports);
        section(&mut out, 10, self.funcs.len(), &code);
        section(&mut out, 11, self.data.len(), &data);
        out
    }
}

/// Literal bytes the program needs in memory, each kept once.
#[derive(Default)]
pub struct Pool {
    pub bytes: Vec<u8>,
    seen: BTreeMap<Vec<u8>, usize>,
}

impl Pool {
    /// The offset of `b` in the pool, added if no literal contains it.
    pub fn add(&mut self, b: &[u8]) -> usize {
        if b.is_empty() {
            return 0;
        }
        if let Some(&at) = self.seen.get(b) {
            return at;
        }
        // small pools: also reuse the inside of another literal
        let at = if self.bytes.len() < 65536 {
            self.bytes.windows(b.len()).position(|w| w == b)
        } else {
            None
        };
        let at = at.unwrap_or_else(|| {
            self.bytes.extend_from_slice(b);
            self.bytes.len() - b.len()
        });
        self.seen.insert(b.to_vec(), at);
        at
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct AnyEnv;
    impl Env for AnyEnv {
        fn constant(&mut self, _: &str) -> i64 {
            0
        }
        fn global(&mut self, _: &str) -> usize {
            0
        }
    }

    /// Every routine is well-formed text and calls only routines that
    /// exist, whether or not a test program uses it.
    #[test]
    fn every_routine_assembles() {
        let rt = Runtime::new();
        let wasi = ["fd_write", "fd_read", "fd_close", "path_open", "proc_exit"];
        for name in rt.funcs.keys() {
            let f = rt.assemble(name, &mut AnyEnv);
            for c in Module::callees(&f) {
                assert!(rt.has(c) || wasi.contains(&c), "${} calls ${}", name, c);
            }
        }
    }

    #[test]
    fn leb128() {
        let enc = |v| {
            let mut o = Vec::new();
            sleb(&mut o, v);
            o
        };
        assert_eq!(enc(63), [63]);
        assert_eq!(enc(64), [0xC0, 0]);
        assert_eq!(enc(-64), [0x40]);
        assert_eq!(enc(-65), [0xBF, 0x7F]);
        let mut o = Vec::new();
        uleb(&mut o, 624485);
        assert_eq!(o, [0xE5, 0x8E, 0x26]);
    }

    #[test]
    fn pool_shares_bytes() {
        let mut p = Pool::default();
        let a = p.add(b"HELLO WORLD");
        assert_eq!(p.add(b"HELLO WORLD"), a);
        assert_eq!(p.add(b"WORLD"), a + 6);
        assert_eq!(p.bytes.len(), 11);
    }
}
