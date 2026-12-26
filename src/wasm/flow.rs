//! Control flow: from bytecode with jumps, paragraph calls and returns to
//! WebAssembly functions with structured blocks and loops.
//!
//! A `Ret` returns if a PERFORM or CALL is active and falls through to the
//! next paragraph if none is. Inside a performed paragraph one always is,
//! so what a `Call` target can reach up to its `Ret`s is exactly a
//! function; `main` is what the program's start can reach with `Ret`s
//! falling through.
//!
//! Each function's blocks are then nested by dominance, after Norman
//! Ramsey, "Beyond Relooper" (ICFP 2022). The rare tangle of GO TOs that
//! doesn't nest runs as a loop around a `br_table` instead.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::asm::{Code, Ty, op};
use crate::bytecode::{Ins, NO_END};

pub fn name(pc: usize) -> String {
    format!("p{}", pc)
}

/// What a block does, in order.
#[derive(Debug, Clone)]
pub enum Part {
    /// The instruction at this index (not a jump).
    Ins(usize),
    /// Run the paragraph that starts here, which has a function already.
    Perform(usize),
    /// End the run: control fell off the program's last paragraph outside
    /// main (after a GO TO out of a performed paragraph).
    Stop,
}

/// How a block ends; the numbers are blocks.
#[derive(Debug, Clone)]
pub enum End {
    Goto(usize),
    /// Taken on the condition the block computes: (true, false).
    If(usize, usize),
    Return,
    /// The run ends (in main).
    Exit,
    /// Never reached: the block's last instruction doesn't return.
    Never,
}

impl End {
    pub fn succs(&self) -> Vec<usize> {
        match self {
            End::Goto(a) => vec![*a],
            End::If(a, b) => vec![*a, *b],
            _ => vec![],
        }
    }
}

#[derive(Debug, Clone)]
pub struct Block {
    pub parts: Vec<Part>,
    pub end: End,
}

/// One function; block 0 is its entry.
pub struct Fun {
    /// Where the paragraph starts; None for main.
    pub entry: Option<usize>,
    pub blocks: Vec<Block>,
    /// The reachable blocks in reverse postorder.
    pub order: Vec<usize>,
}

pub struct Plan {
    /// main, then the performed paragraphs and called units.
    pub funcs: Vec<Fun>,
    /// Some paragraph or unit can perform or call itself.
    pub recursive: bool,
}

/// The generated code of a block, and of the condition it ends on.
#[derive(Clone, Default)]
pub struct Body {
    pub code: Code,
    pub cond: Option<Code>,
}

fn call_target(i: &Ins) -> Option<usize> {
    match i {
        Ins::Call(t) => Some(*t),
        Ins::CallUnit { target, .. } => Some(*target),
        _ => None,
    }
}

/// What the bytecode says about where paragraphs end (`Compiled::is_end`,
/// `ends_at`).
pub struct Ends<'a> {
    pub is_end: &'a [bool],
    pub ends_at: &'a [usize],
}

/// Does the `Ret` at `pc` return from a function whose own end is `own`
/// (None: main, where every `Ret` falls through)? A paragraph's end returns
/// only from the PERFORM or CALL that ends there: the function's own; a
/// GOBACK or EXIT PROGRAM returns from whatever is innermost.
fn returns(is_end: &[bool], pc: usize, own: Option<usize>) -> bool {
    match own {
        None => false,
        Some(e) => pc == e || !is_end[pc],
    }
}

/// Where control goes from `pc` inside one function (`own`: its end, None
/// for main).
fn next(ins: &[Ins], is_end: &[bool], pc: usize, own: Option<usize>) -> Vec<usize> {
    match &ins[pc] {
        Ins::Jmp(t) => vec![*t],
        Ins::JmpT(t) | Ins::JmpF(t) => vec![pc + 1, *t],
        Ins::Halt | Ins::Raise(_) => vec![],
        Ins::Ret if returns(is_end, pc, own) => vec![],
        _ => vec![pc + 1],
    }
}

struct Facts<'a> {
    ins: &'a [Ins],
    is_end: &'a [bool],
    /// Per target: the `Ret` that ends it (NO_END: none can be reached).
    own: HashMap<usize, usize>,
    /// Per target: every instruction its function can get to.
    body: HashMap<usize, HashSet<usize>>,
    targets: BTreeSet<usize>,
    /// Per target: the `Ret`s its function can end at.
    rets: HashMap<usize, Vec<usize>>,
    /// Per target: every target control can get to from it, through jumps
    /// or calls (itself only if it can come back to itself).
    reach: HashMap<usize, HashSet<usize>>,
}

impl Facts<'_> {
    /// Should a function that gets to `pc` call the paragraph there rather
    /// than hold a copy of it? Then Some(where it goes on afterwards;
    /// None: it returns).
    fn shared(&self, from: Option<usize>, pc: usize) -> Option<Option<usize>> {
        if !self.targets.contains(&pc) {
            return None;
        }
        match from {
            // main goes on after the paragraph's Ret, if it is always the same one
            None => match self.rets[&pc][..] {
                [r] => Some(Some(r + 1)),
                _ => None,
            },
            // a GO TO out of a performed paragraph: the performer runs the
            // other one and goes on after its end, which falls through
            // into the next paragraph. Only when that paragraph can end
            // nowhere else, can't get to the performer's own end, which
            // would return from the performer, and isn't in a circle,
            // which would nest calls without end.
            Some(f) => {
                let e = self.own[&pc];
                (f != pc && e != NO_END && self.rets[&pc][..] == [e]
                    && !self.body[&pc].contains(&self.own[&f])
                    && !self.reach[&pc].contains(&f) && !self.reach[&pc].contains(&pc))
                    .then_some(Some(e + 1))
            }
        }
    }
}

pub fn plan(ins: &[Ins], ends: &Ends) -> Result<Plan, String> {
    let targets: BTreeSet<usize> = ins.iter().filter_map(call_target).collect();
    // each target's own end: a paragraph's, or for a CALLed unit its last
    // paragraph's
    let mut own: HashMap<usize, usize> = HashMap::new();
    for (pc, i) in ins.iter().enumerate() {
        let Some(t) = call_target(i) else { continue };
        let e = ends.ends_at[pc];
        if *own.entry(t).or_insert(e) != e {
            return Err("a paragraph is performed to more than one end (PERFORM \
                        with and without THRU, or a program's first paragraph \
                        both PERFORMed and CALLed); the WebAssembly back end \
                        can't build that yet".into());
        }
    }
    let is_end = ends.is_end;
    let mut rets = HashMap::new();
    let mut body = HashMap::new();
    let mut direct: HashMap<usize, HashSet<usize>> = HashMap::new();
    let mut calls: HashMap<usize, HashSet<usize>> = HashMap::new();
    for &t in &targets {
        let mut seen = HashSet::from([t]);
        let mut todo = vec![t];
        let mut r = Vec::new();
        let (mut d, mut c) = (HashSet::new(), HashSet::new());
        while let Some(pc) = todo.pop() {
            if pc >= ins.len() {
                continue;
            }
            if matches!(ins[pc], Ins::Ret) && returns(is_end, pc, Some(own[&t])) {
                r.push(pc);
            }
            if let Some(x) = call_target(&ins[pc]) {
                d.insert(x);
                c.insert(x);
            }
            for n in next(ins, is_end, pc, Some(own[&t])) {
                if targets.contains(&n) {
                    d.insert(n);
                }
                if seen.insert(n) {
                    todo.push(n);
                }
            }
        }
        rets.insert(t, r);
        body.insert(t, seen);
        direct.insert(t, d);
        calls.insert(t, c);
    }
    let reach = closure(&direct);
    let recursive = closure(&calls).iter().any(|(t, r)| r.contains(t));
    let facts = Facts { ins, is_end, own, body, targets, rets, reach };

    // build main and whatever it (transitively) performs or calls
    let mut funcs = vec![build(&facts, None)];
    let mut have: HashSet<usize> = HashSet::new();
    let mut k = 0;
    while k < funcs.len() {
        let mut need = Vec::new();
        for &b in &funcs[k].order {
            for p in &funcs[k].blocks[b].parts {
                match p {
                    Part::Ins(pc) => need.extend(call_target(&ins[*pc])),
                    Part::Perform(t) => need.push(*t),
                    Part::Stop => {}
                }
            }
        }
        for t in need {
            if have.insert(t) {
                funcs.push(build(&facts, Some(t)));
            }
        }
        k += 1;
    }
    Ok(Plan { funcs, recursive })
}

fn closure(edges: &HashMap<usize, HashSet<usize>>) -> HashMap<usize, HashSet<usize>> {
    edges.keys().map(|&t| {
        let mut seen: HashSet<usize> = HashSet::new();
        let mut todo: Vec<usize> = edges[&t].iter().copied().collect();
        while let Some(x) = todo.pop() {
            if seen.insert(x) {
                todo.extend(edges[&x].iter().copied());
            }
        }
        (t, seen)
    }).collect()
}

fn build(f: &Facts, entry: Option<usize>) -> Fun {
    let ins = f.ins;
    let is_main = entry.is_none();
    let start = entry.unwrap_or(0);
    let own = entry.map(|t| f.own[&t]);

    // what the function reaches, and where its blocks start
    let mut leaders = BTreeSet::from([start]);
    let mut seen = HashSet::from([start]);
    let mut todo = vec![start];
    while let Some(pc) = todo.pop() {
        if pc >= ins.len() {
            continue;
        }
        let succ = if let Some(after) = shared_at(f, entry, start, pc) {
            leaders.insert(pc);
            leaders.extend(after);
            after.into_iter().collect()
        } else {
            let s = next(ins, f.is_end, pc, own);
            if matches!(ins[pc], Ins::Jmp(_) | Ins::JmpT(_) | Ins::JmpF(_)) {
                leaders.extend(s.iter().copied());
            }
            s
        };
        for n in succ {
            if seen.insert(n) {
                todo.push(n);
            }
        }
    }

    let ids: BTreeMap<usize, usize> = std::iter::once(start)
        .chain(leaders.iter().copied().filter(|&l| l != start))
        .enumerate().map(|(i, pc)| (pc, i)).collect();
    let mut blocks = vec![Block { parts: vec![], end: End::Exit }; ids.len()];
    for (&at, &id) in &ids {
        let b = &mut blocks[id];
        if at < ins.len()
            && let Some(after) = shared_at(f, entry, start, at) {
            b.parts.push(Part::Perform(at));
            b.end = match after {
                Some(a) => End::Goto(ids[&a]),
                None => End::Return,
            };
            continue;
        }
        let mut pc = at;
        b.end = loop {
            if pc >= ins.len() {
                if is_main {
                    break End::Exit;
                }
                b.parts.push(Part::Stop);
                break End::Never;
            }
            if pc != at && let Some(&n) = ids.get(&pc) {
                break End::Goto(n);
            }
            match &ins[pc] {
                Ins::Jmp(t) => break End::Goto(ids[t]),
                Ins::JmpT(t) => break End::If(ids[t], ids[&(pc + 1)]),
                Ins::JmpF(t) => break End::If(ids[&(pc + 1)], ids[t]),
                Ins::Ret if !returns(f.is_end, pc, own) => {}
                Ins::Ret => break End::Return,
                Ins::Halt => {
                    b.parts.push(Part::Ins(pc));
                    break if is_main { End::Exit } else { End::Never };
                }
                Ins::Raise(_) => {
                    b.parts.push(Part::Ins(pc));
                    break End::Never;
                }
                _ => b.parts.push(Part::Ins(pc)),
            }
            pc += 1;
        };
    }
    tidy(&mut blocks);
    let order = reverse_postorder(&blocks);
    Fun { entry, blocks, order }
}

/// `Facts::shared` for a place inside a function; its own entry is its
/// own code, and so is the program's first paragraph in main.
fn shared_at(f: &Facts, entry: Option<usize>, start: usize, pc: usize) -> Option<Option<usize>> {
    if entry.is_some() && pc == start { None } else { f.shared(entry, pc) }
}

/// Skip blocks that only jump on.
fn tidy(blocks: &mut [Block]) {
    let onward: Vec<usize> = (0..blocks.len()).map(|b| {
        let mut at = b;
        for _ in 0..blocks.len() {
            match (&blocks[at].parts[..], &blocks[at].end) {
                ([], End::Goto(n)) if *n != at => at = *n,
                _ => break,
            }
        }
        at
    }).collect();
    for b in blocks.iter_mut() {
        b.end = match b.end {
            End::Goto(a) => End::Goto(onward[a]),
            End::If(x, y) => End::If(onward[x], onward[y]),
            ref e => e.clone(),
        };
    }
}

fn reverse_postorder(blocks: &[Block]) -> Vec<usize> {
    let mut seen = vec![false; blocks.len()];
    let mut post = Vec::new();
    let mut stack = vec![(0, 0)];
    seen[0] = true;
    while let Some((b, k)) = stack.pop() {
        let s = blocks[b].end.succs();
        if k < s.len() {
            stack.push((b, k + 1));
            if !seen[s[k]] {
                seen[s[k]] = true;
                stack.push((s[k], 0));
            }
        } else {
            post.push(b);
        }
    }
    post.reverse();
    post
}

// ============================== structure ==============================

/// What a label stands for, innermost last.
#[derive(Clone, Copy, PartialEq)]
enum Frame {
    /// A `loop` whose start is this block.
    Loop(usize),
    /// A `block` that this block's code follows.
    Before(usize),
    If,
}

struct Shaper<'a> {
    f: &'a Fun,
    bodies: Vec<Body>,
    /// Position in reverse postorder.
    rank: Vec<usize>,
    children: Vec<Vec<usize>>,
    merge: Vec<bool>,
    header: Vec<bool>,
    frames: Vec<Frame>,
    out: Code,
}

/// Nest the blocks' code. In main the result sits in one more `block`,
/// which `End::Exit` leaves.
pub fn structure(f: &Fun, bodies: Vec<Body>, mut new_local: impl FnMut(Ty) -> usize) -> Code {
    let n = f.blocks.len();
    let mut rank = vec![usize::MAX; n];
    for (i, &b) in f.order.iter().enumerate() {
        rank[b] = i;
    }
    let mut preds = vec![Vec::new(); n];
    for &b in &f.order {
        for s in f.blocks[b].end.succs() {
            preds[s].push(b);
        }
    }
    // dominators (Cooper, Harvey and Kennedy)
    let mut idom = vec![usize::MAX; n];
    idom[0] = 0;
    let mut changed = true;
    while changed {
        changed = false;
        for &b in &f.order[1..] {
            let mut d = usize::MAX;
            for &p in &preds[b] {
                if idom[p] == usize::MAX {
                    continue;
                }
                d = if d == usize::MAX { p } else { meet(&idom, &rank, d, p) };
            }
            if idom[b] != d {
                idom[b] = d;
                changed = true;
            }
        }
    }
    let dominates = |a: usize, mut b: usize| {
        while rank[b] > rank[a] {
            b = idom[b];
        }
        a == b
    };
    let mut header = vec![false; n];
    let mut merge = vec![false; n];
    for &b in &f.order {
        let mut forward = 0;
        for &p in &preds[b] {
            if rank[p] >= rank[b] {
                header[b] = true;
                if !dominates(b, p) {
                    return dispatch(f, bodies, new_local(Ty::I32));
                }
            } else {
                forward += 1;
            }
        }
        merge[b] = forward > 1;
    }
    let mut children = vec![Vec::new(); n];
    for &b in &f.order[1..] {
        children[idom[b]].push(b);
    }
    let mut s = Shaper { f, bodies, rank, children, merge, header, frames: Vec::new(), out: Code::new() };
    s.tree(0);
    s.out
}

fn meet(idom: &[usize], rank: &[usize], mut a: usize, mut b: usize) -> usize {
    while a != b {
        while rank[a] > rank[b] {
            a = idom[a];
        }
        while rank[b] > rank[a] {
            b = idom[b];
        }
    }
    a
}

impl Shaper<'_> {
    /// Code for block `x` and all it dominates.
    fn tree(&mut self, x: usize) {
        // the blocks that follow x's code, the first of them innermost
        let mut after: Vec<usize> = self.children[x].iter().copied().filter(|&c| self.merge[c]).collect();
        after.sort_by_key(|&c| self.rank[c]);
        if self.header[x] {
            self.out.open(op::LOOP);
            self.frames.push(Frame::Loop(x));
        }
        self.within(x, &after);
        if self.header[x] {
            self.frames.pop();
            self.out.op(op::END);
        }
    }

    fn within(&mut self, x: usize, after: &[usize]) {
        if let Some((&last, rest)) = after.split_last() {
            self.out.open(op::BLOCK);
            self.frames.push(Frame::Before(last));
            self.within(x, rest);
            self.frames.pop();
            self.out.op(op::END);
            self.tree(last);
            return;
        }
        let body = std::mem::take(&mut self.bodies[x]);
        self.out.add(&body.code);
        match self.f.blocks[x].end.clone() {
            End::Goto(t) => self.go(x, t),
            End::If(t, f) if t == f => {
                self.out.add(&body.cond.unwrap_or_default()).op(op::DROP);
                self.go(x, t);
            }
            End::If(t, f) => {
                self.out.add(&body.cond.unwrap_or_default());
                // a branch of one jump needs no if
                if let Some(d) = self.label(x, t) {
                    self.out.op_u(op::BR_IF, d);
                    self.go(x, f);
                } else if let Some(d) = self.label(x, f) {
                    self.out.op(op::I32_EQZ).op_u(op::BR_IF, d);
                    self.go(x, t);
                } else {
                    self.out.open(op::IF);
                    self.frames.push(Frame::If);
                    self.go(x, t);
                    self.out.op(op::ELSE);
                    self.go(x, f);
                    self.frames.pop();
                    self.out.op(op::END);
                }
            }
            End::Return => {
                // falling off the end of the function returns too
                if !self.frames.is_empty() {
                    self.out.op(op::RETURN);
                }
            }
            End::Exit => {
                if self.f.entry.is_none() && !self.frames.is_empty() {
                    let d = self.frames.len();
                    self.out.op_u(op::BR, d);
                }
            }
            End::Never => {}
        }
    }

    /// The label to jump to for `t`, or None if `t`'s code goes right here.
    fn label(&self, x: usize, t: usize) -> Option<usize> {
        let want = if self.rank[t] <= self.rank[x] {
            Frame::Loop(t)
        } else if self.merge[t] {
            Frame::Before(t)
        } else {
            return None;
        };
        self.frames.iter().rev().position(|f| *f == want)
    }

    fn go(&mut self, x: usize, t: usize) {
        let Some(d) = self.label(x, t) else {
            self.tree(t);
            return;
        };
        // this is the last code in every open frame, so the end of the
        // nearest `block` is reached without a jump
        let near = self.frames.iter().rev().position(|f| matches!(f, Frame::Before(_)));
        if near != Some(d) {
            self.out.op_u(op::BR, d);
        }
    }
}

/// A function whose jumps don't nest: a loop around a `br_table` on the
/// number of the next block.
fn dispatch(f: &Fun, bodies: Vec<Body>, at: usize) -> Code {
    let n = f.order.len();
    let mut rank = vec![0; f.blocks.len()];
    for (i, &b) in f.order.iter().enumerate() {
        rank[b] = i;
    }
    let mut c = Code::new();
    c.open(op::LOOP);
    for _ in 0..n {
        c.open(op::BLOCK);
    }
    c.op_u(op::LOCAL_GET, at).op_u(op::BR_TABLE, n - 1);
    for i in 0..n {
        super::asm::uleb(&mut c.bytes, i as u64);
    }
    for (i, &b) in f.order.iter().enumerate() {
        // the frames around this block's code: the ones of later blocks,
        // then the loop
        let again = n - 1 - i;
        c.op(op::END).add(&bodies[b].code);
        match &f.blocks[b].end {
            End::Goto(t) => {
                if rank[*t] != i + 1 {
                    c.i32c(rank[*t] as i64).op_u(op::LOCAL_SET, at).op_u(op::BR, again);
                }
            }
            End::If(t, e) => {
                c.i32c(rank[*t] as i64).i32c(rank[*e] as i64);
                c.add(bodies[b].cond.as_ref().unwrap()).op(0x1B);
                c.op_u(op::LOCAL_SET, at).op_u(op::BR, again);
            }
            End::Return => {
                c.op(op::RETURN);
            }
            End::Exit if f.entry.is_none() => {
                c.op_u(op::BR, again + 1);
            }
            End::Exit => {
                c.op(op::RETURN);
            }
            End::Never => {}
        }
    }
    c.op(op::END);
    c
}
