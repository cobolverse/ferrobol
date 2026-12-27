//! Numbers whose digits nobody looks at.
//!
//! A numeric item is kept as its digits in storage, because a group MOVE,
//! a REDEFINES or a reference modification may look at them. Turning
//! digits into a number and back is most of the time a program spends, so
//! an item that nothing looks at is kept as a machine integer instead, in
//! bytes of its own after the program's storage.
//!
//! `-O0` leaves this out, so the two can be compared.

use crate::ast::Usage;
use crate::bytecode::{Compiled, Ins};

/// The instructions that use a numeric slot by its value only are listed
/// here; a slot any other instruction names keeps its digits.
pub fn keep_ints(comp: &mut Compiled) {
    let n = comp.vars.len();
    // slots used by value, slots whose bytes are used, and tables
    let mut used = vec![false; n];
    let mut bytes = vec![false; n];
    let mut tables: Vec<(usize, usize)> = Vec::new();
    for ins in &comp.ins {
        match ins {
            Ins::LoadVar(i) | Ins::StoreVar(i) | Ins::DisplayVar(i) => used[*i] = true,
            Ins::Cond88(c) => used[comp.cond88[*c].parent] = true,
            Ins::LoadVarS(base, count, dep)
            | Ins::StoreVarS(base, count, dep)
            | Ins::DisplayVarS(base, count, dep) => {
                tables.push((*base, *count));
                if *dep != usize::MAX {
                    used[*dep] = true;
                }
            }
            other => byte_slots(other, &mut bytes),
        }
    }
    tables.sort_unstable();
    tables.dedup();
    for &(base, count) in &tables {
        used[base..base + count].fill(true);
    }
    if let Some(rc) = comp.return_code {
        bytes[rc] = true;
    }

    // how many slots the program can see each storage byte through; a
    // VALUE clause writes its item's bytes, so that counts too
    let mut views = vec![0u8; comp.mem_size];
    for (i, d) in comp.vars.iter().enumerate() {
        if used[i] || bytes[i] || d.init.is_some() {
            for b in &mut views[d.off..d.off + d.size] {
                *b = b.saturating_add(1);
            }
        }
    }
    let mut keep: Vec<bool> = (0..n)
        .map(|i| {
            let d = &comp.vars[i];
            used[i]
                && !bytes[i]
                && !d.alnum
                && !d.group
                && !d.redef
                && d.link.is_none()
                && d.bgroup.is_none()
                && matches!(d.usage, Usage::Display | Usage::Packed)
                && d.dec_digits >= 0
                && d.int_digits >= 0
                && d.int_digits + d.dec_digits <= 18
                && views[d.off..d.off + d.size].iter().all(|&v| v == 1)
        })
        .collect();
    // a table's elements stay together and alike, or none of them moves
    let mut table_of = vec![usize::MAX; n];
    for (t, &(base, count)) in tables.iter().enumerate() {
        for i in base..base + count {
            if table_of[i] != usize::MAX {
                keep[i] = false; // seen as part of two tables
            }
            table_of[i] = t;
        }
    }
    // Slots of overlapping tables can switch each other off, so repeat
    // until nothing changes.
    loop {
        let mut changed = false;
        for &(base, count) in &tables {
            let r = base..base + count;
            let pic = |i: usize| (comp.vars[i].int_digits, comp.vars[i].dec_digits);
            let whole = r.clone().all(|i| keep[i] && pic(i) == pic(base));
            if !whole && r.clone().any(|i| keep[i]) {
                keep[r].fill(false);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    for i in 0..n {
        if !keep[i] {
            continue;
        }
        let d = &mut comp.vars[i];
        d.size = match d.int_digits + d.dec_digits {
            0..=2 => 1,
            3..=4 => 2,
            5..=9 => 4,
            _ => 8,
        };
        d.off = comp.mem_size.next_multiple_of(d.size);
        d.usage = Usage::BinNative;
        d.kept = true;
        comp.mem_size = d.off + d.size;
    }
}

/// Mark the slots `ins` may use the bytes of.
fn byte_slots(ins: &Ins, bytes: &mut [bool]) {
    use crate::bytecode::{NO_STATUS, StrSrc};
    let mut mark = |i: usize| {
        if i != NO_STATUS {
            bytes[i] = true;
        }
    };
    let src = |s: &StrSrc| match s {
        StrSrc::Var(i) => *i,
        StrSrc::Lit(_) => NO_STATUS,
    };
    match ins {
        Ins::StrCat { parts, dst } => {
            parts.iter().for_each(|p| mark(src(&p.src)));
            mark(*dst);
        }
        Ins::StrSplit { src: s, dests, tally, .. } => {
            mark(src(s));
            dests.iter().for_each(|d| mark(d.0));
            mark(tally.unwrap_or(NO_STATUS));
        }
        Ins::InspectCount { v, tally, target, .. } => {
            mark(*v);
            mark(*tally);
            mark(src(target));
        }
        Ins::InspectReplace { v, from, to, .. } => {
            mark(*v);
            mark(src(from));
            mark(src(to));
        }
        Ins::OpenFile { st, .. } => mark(*st),
        Ins::WriteRec { rec, st, .. } | Ins::ReadRec { rec, st, .. } => {
            mark(*rec);
            mark(*st);
        }
        Ins::AliasCopy { src, dst } => {
            mark(*src);
            mark(*dst);
        }
        Ins::ByteSync { stored, .. } => mark(*stored),
        Ins::LoadRef { base, count, dep, .. }
        | Ins::StoreRef { base, count, dep, .. }
        | Ins::PushAddr { base, count, dep, .. } => {
            (*base..*base + (*count).max(1)).for_each(&mut mark);
            mark(*dep);
        }
        Ins::StrFn { v, .. } | Ins::DisplayTrim(v) => mark(*v),
        Ins::CallUnit { binds, .. } => {
            for b in binds {
                mark(b.src);
                mark(b.dst);
            }
        }
        // no slot in these. No catch-all: a new instruction must say here
        // which slots it uses.
        Ins::LoadVar(_) | Ins::StoreVar(_) | Ins::LoadVarS(..) | Ins::StoreVarS(..)
        | Ins::DisplayVar(_) | Ins::DisplayVarS(..) | Ins::Cond88(_)
        | Ins::PushNum(_) | Ins::PushStr(_) | Ins::Add | Ins::Sub | Ins::Mul | Ins::Div
        | Ins::Scale(_)
        | Ins::Cmp(_) | Ins::Jmp(_) | Ins::JmpT(_) | Ins::JmpF(_) | Ins::LAnd | Ins::LOr
        | Ins::FnLen | Ins::Numval | Ins::FnInt | Ins::FnMax | Ins::FnMin | Ins::Call(_)
        | Ins::Ret | Ins::DisplayStr(_) | Ins::DisplayNum(_) | Ins::Newline | Ins::Halt
        | Ins::Raise(_) | Ins::CloseFile { .. } | Ins::Round(_) | Ins::DisplayPop
        | Ins::CCall { .. } | Ins::FnTrimLen => {}
    }
}
