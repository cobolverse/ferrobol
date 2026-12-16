//! A walk over every name a program refers to: data references ([`Ident`]),
//! procedure names (PERFORM, GO TO, ALTER, SORT procedures) and file names
//! (OPEN, READ, ...). [`crate::resolve`] is built on it; a back end can use it
//! to find what a program touches.

use crate::ast::*;
use crate::diag::Pos;

pub trait Visitor {
    /// A data reference. Subscripts, reference modifiers and qualifiers are
    /// part of `id`; the identifiers inside its subscripts are visited too.
    fn ident(&mut self, _id: &Ident) {}
    /// A procedure name (`PARA`, or `PARA OF SECTION` as written in the AST).
    fn procedure(&mut self, _name: &str, _pos: Pos) {}
    /// A file name. `pos` is the statement's.
    fn file(&mut self, _name: &str, _pos: Pos) {}
}

/// Walk everything a program refers to: its DATA DIVISION clauses that name
/// items (OCCURS DEPENDING ON, keys, RENAMES, SELECT keys and status) and its
/// procedure division. Nested programs are not walked; call this for each.
pub fn walk_program(p: &Program, v: &mut dyn Visitor) {
    for f in &p.environment.files {
        for id in f
            .record_key
            .iter()
            .chain(f.relative_key.iter())
            .chain(f.file_status.iter())
        {
            ident(id, v);
        }
        for (k, _) in &f.alternate_keys {
            ident(k, v);
        }
    }
    let dd = &p.data;
    for fd in &dd.files {
        if let Some(d) = &fd.record_depending {
            ident(d, v);
        }
        if let Some(s) = &fd.file_status {
            ident(s, v);
        }
        for r in &fd.records {
            data_item(r, v);
        }
    }
    for it in dd
        .working_storage
        .iter()
        .chain(&dd.local_storage)
        .chain(&dd.linkage)
        .chain(&dd.screen)
    {
        data_item(it, v);
    }
    if let Some(pd) = &p.procedure {
        for u in &pd.using {
            ident(&u.name, v);
        }
        if let Some(r) = &pd.returning {
            ident(r, v);
        }
        for s in pd.declaratives.iter().chain(&pd.sections) {
            for para in &s.paragraphs {
                for se in &para.sentences {
                    for st in &se.statements {
                        statement(st, v);
                    }
                }
            }
        }
    }
}

fn data_item(it: &DataItem, v: &mut dyn Visitor) {
    for o in it.occurs.iter().chain(&it.inner_occurs) {
        if let Some(d) = &o.depending_on {
            ident(d, v);
        }
        for (_, keys) in &o.keys {
            for k in keys {
                ident(k, v);
            }
        }
    }
    if let Some((a, b)) = &it.renames {
        ident(a, v);
        if let Some(b) = b {
            ident(b, v);
        }
    }
    for c in &it.children {
        data_item(c, v);
    }
}

pub fn ident(id: &Ident, v: &mut dyn Visitor) {
    v.ident(id);
    for s in &id.subscripts {
        if let Subscript::Expr { expr: e } = s {
            expr(e, v);
        }
    }
    if let Some(r) = &id.refmod {
        refmod(r, v);
    }
}

fn refmod(r: &RefMod, v: &mut dyn Visitor) {
    expr(&r.start, v);
    if let Some(l) = &r.length {
        expr(l, v);
    }
}

pub fn operand(o: &Operand, v: &mut dyn Visitor) {
    match o {
        Operand::Ident { ident: id } | Operand::LengthOf { ident: id } | Operand::AddressOf { ident: id } => {
            ident(id, v)
        }
        Operand::Function { call } => {
            for a in &call.args {
                expr(a, v);
            }
            if let Some(r) = &call.refmod {
                refmod(r, v);
            }
        }
        Operand::Literal { .. } | Operand::Figurative { .. } | Operand::AllLiteral { .. } => {}
    }
}

pub fn expr(e: &Expr, v: &mut dyn Visitor) {
    match e {
        Expr::Operand { operand: o } => operand(o, v),
        Expr::Neg { expr: x } | Expr::Plus { expr: x } => expr(x, v),
        Expr::Binary { left, right, .. } => {
            expr(left, v);
            expr(right, v);
        }
    }
}

pub fn cond(c: &Cond, v: &mut dyn Visitor) {
    match c {
        Cond::Relation { left, right, .. } => {
            expr(left, v);
            expr(right, v);
        }
        Cond::Class { operand: o, .. } | Cond::Sign { operand: o, .. } => expr(o, v),
        Cond::Name { ident: id } | Cond::Omitted { ident: id, .. } => ident(id, v),
        Cond::Not { cond: x } => cond(x, v),
        Cond::And { left, right } | Cond::Or { left, right } => {
            cond(left, v);
            cond(right, v);
        }
    }
}

fn targets(ts: &[Target], v: &mut dyn Visitor) {
    for t in ts {
        ident(&t.ident, v);
    }
}

fn operands(os: &[Operand], v: &mut dyn Visitor) {
    for o in os {
        operand(o, v);
    }
}

fn body(b: &[Statement], v: &mut dyn Visitor) {
    for s in b {
        statement(s, v);
    }
}

fn handlers(hs: &[Handler], v: &mut dyn Visitor) {
    for h in hs {
        body(&h.body, v);
    }
}

fn perform_target(t: &PerformTarget, pos: Pos, v: &mut dyn Visitor) {
    v.procedure(&t.from, pos);
    if let Some(th) = &t.thru {
        v.procedure(th, pos);
    }
}

fn bounds(bs: &[BeforeAfter], v: &mut dyn Visitor) {
    for b in bs {
        operand(&b.value, v);
    }
}

/// Walk one statement and everything nested in it.
pub fn statement(st: &Statement, v: &mut dyn Visitor) {
    let pos = st.pos;
    match &st.stmt {
        Stmt::Accept {
            target, handlers: h, ..
        } => {
            ident(target, v);
            handlers(h, v);
        }
        Stmt::Display { items, handlers: h, .. } => {
            operands(items, v);
            handlers(h, v);
        }
        Stmt::Move { from, to, .. } => {
            operand(from, v);
            for t in to {
                ident(t, v);
            }
        }
        Stmt::Add {
            operands: os,
            to,
            giving,
            handlers: h,
            ..
        }
        | Stmt::Subtract {
            operands: os,
            from: to,
            giving,
            handlers: h,
            ..
        } => {
            operands(os, v);
            targets(to, v);
            targets(giving, v);
            handlers(h, v);
        }
        Stmt::Multiply {
            operand: a,
            by,
            by_operand,
            giving,
            handlers: h,
        } => {
            operand(a, v);
            targets(by, v);
            if let Some(b) = by_operand {
                operand(b, v);
            }
            targets(giving, v);
            handlers(h, v);
        }
        Stmt::Divide {
            operand: a,
            targets: ts,
            other,
            giving,
            remainder,
            handlers: h,
            ..
        } => {
            operand(a, v);
            targets(ts, v);
            if let Some(o) = other {
                operand(o, v);
            }
            targets(giving, v);
            if let Some(r) = remainder {
                ident(r, v);
            }
            handlers(h, v);
        }
        Stmt::Compute {
            targets: ts,
            expr: e,
            handlers: h,
        } => {
            targets(ts, v);
            expr(e, v);
            handlers(h, v);
        }
        Stmt::Initialize {
            targets: ts, replacing, ..
        } => {
            for t in ts {
                ident(t, v);
            }
            for r in replacing {
                operand(&r.value, v);
            }
        }
        Stmt::If {
            cond: c,
            then,
            otherwise,
        } => {
            cond(c, v);
            for b in std::iter::once(then).chain(otherwise.iter()) {
                if let Branch::Statements { body: b } = b {
                    body(b, v);
                }
            }
        }
        Stmt::Evaluate { subjects, whens, other } => {
            for s in subjects {
                match s {
                    EvalSubject::Expr { expr: e } => expr(e, v),
                    EvalSubject::Cond { cond: c } => cond(c, v),
                    EvalSubject::True | EvalSubject::False => {}
                }
            }
            for w in whens {
                for line in &w.conditions {
                    for o in line {
                        match o {
                            EvalObject::Cond { cond: c } => cond(c, v),
                            EvalObject::Value { from, thru, .. } => {
                                expr(from, v);
                                if let Some(t) = thru {
                                    expr(t, v);
                                }
                            }
                            EvalObject::Any | EvalObject::True | EvalObject::False => {}
                        }
                    }
                }
                body(&w.body, v);
            }
            if let Some(o) = other {
                body(o, v);
            }
        }
        Stmt::Perform { target, kind, body: b } => {
            if let Some(t) = target {
                perform_target(t, pos, v);
            }
            match kind {
                PerformKind::Times { count } => operand(count, v),
                PerformKind::Until { cond: c, .. } => cond(c, v),
                PerformKind::Varying { clauses, .. } => {
                    for c in clauses {
                        ident(&c.var, v);
                        expr(&c.from, v);
                        expr(&c.by, v);
                        cond(&c.until, v);
                    }
                }
                PerformKind::Once | PerformKind::Forever => {}
            }
            if let Some(b) = b {
                body(b, v);
            }
        }
        Stmt::GoTo { targets: ts, depending } => {
            for t in ts {
                v.procedure(t, pos);
            }
            if let Some(d) = depending {
                ident(d, v);
            }
        }
        Stmt::Alter { pairs } => {
            for (a, b) in pairs {
                v.procedure(a, pos);
                v.procedure(b, pos);
            }
        }
        Stmt::Call {
            program,
            using,
            returning,
            handlers: h,
        } => {
            operand(program, v);
            for a in using {
                if let Some(o) = &a.value {
                    operand(o, v);
                }
            }
            if let Some(r) = returning {
                ident(r, v);
            }
            handlers(h, v);
        }
        Stmt::Cancel { programs } => operands(programs, v),
        Stmt::Stop { kind } => match kind {
            StopKind::Run { returning: Some(o) } | StopKind::Literal { value: o } => operand(o, v),
            StopKind::Run { returning: None } => {}
        },
        Stmt::GoBack { returning: Some(o) } => operand(o, v),
        Stmt::Exit {
            kind: ExitKind::Program { returning: Some(o) },
        } => operand(o, v),
        Stmt::String {
            sources,
            into,
            pointer,
            handlers: h,
        } => {
            for s in sources {
                operands(&s.items, v);
                if let Some(d) = &s.delimiter {
                    operand(d, v);
                }
            }
            ident(into, v);
            if let Some(p) = pointer {
                ident(p, v);
            }
            handlers(h, v);
        }
        Stmt::Unstring {
            source,
            delimiters,
            into,
            pointer,
            tallying,
            counts,
            handlers: h,
        } => {
            counts.iter().for_each(|c| ident(c, v));
            operand(source, v);
            for d in delimiters {
                if let Some(o) = &d.value {
                    operand(o, v);
                }
            }
            for t in into {
                ident(&t.target, v);
                for x in t.delimiter_in.iter().chain(t.count_in.iter()) {
                    ident(x, v);
                }
            }
            for x in pointer.iter().chain(tallying.iter()) {
                ident(x, v);
            }
            handlers(h, v);
        }
        Stmt::Inspect {
            target,
            tallying,
            replacing,
            converting,
        } => {
            operand(target, v);
            for t in tallying {
                ident(&t.counter, v);
                for it in &t.items {
                    if let Some(o) = &it.value {
                        operand(o, v);
                    }
                    bounds(&it.bounds, v);
                }
            }
            for r in replacing {
                if let Some(o) = &r.from {
                    operand(o, v);
                }
                operand(&r.to, v);
                bounds(&r.bounds, v);
            }
            if let Some(c) = converting {
                operand(&c.from, v);
                operand(&c.to, v);
                bounds(&c.bounds, v);
            }
        }
        Stmt::Set { targets: ts, action } => {
            operands(ts, v);
            match action {
                SetAction::To { value }
                | SetAction::UpBy { value }
                | SetAction::DownBy { value }
                | SetAction::ToEntry { value } => operand(value, v),
                SetAction::ToAddressOf { ident: id } => ident(id, v),
                _ => {}
            }
        }
        Stmt::Search {
            table,
            varying,
            at_end,
            whens,
            ..
        } => {
            ident(table, v);
            if let Some(x) = varying {
                ident(x, v);
            }
            if let Some(a) = at_end {
                body(a, v);
            }
            for w in whens {
                cond(&w.cond, v);
                if let Some(b) = &w.body {
                    body(b, v);
                }
            }
        }
        Stmt::Open { entries } => {
            for e in entries {
                for f in &e.files {
                    v.file(f, pos);
                }
            }
        }
        Stmt::Close { files } => {
            for f in files {
                v.file(f, pos);
            }
        }
        Stmt::Read {
            file,
            into,
            key,
            handlers: h,
            ..
        } => {
            v.file(file, pos);
            for x in into.iter().chain(key.iter()) {
                ident(x, v);
            }
            handlers(h, v);
        }
        Stmt::Write {
            record,
            from,
            advancing,
            handlers: h,
        } => {
            ident(record, v);
            if let Some(f) = from {
                operand(f, v);
            }
            if let Some(Advancing {
                how: AdvanceHow::Lines { count },
                ..
            }) = advancing
            {
                operand(count, v);
            }
            handlers(h, v);
        }
        Stmt::Rewrite {
            record,
            from,
            handlers: h,
        } => {
            ident(record, v);
            if let Some(f) = from {
                operand(f, v);
            }
            handlers(h, v);
        }
        Stmt::Delete { file, handlers: h } => {
            v.file(file, pos);
            handlers(h, v);
        }
        Stmt::Start { file, key, handlers: h } => {
            v.file(file, pos);
            if let Some((_, k)) = key {
                ident(k, v);
            }
            handlers(h, v);
        }
        Stmt::Sort {
            file,
            keys,
            input,
            output,
            ..
        } => {
            ident(file, v);
            for k in keys {
                for id in &k.keys {
                    ident(id, v);
                }
            }
            match input {
                SortInput::Using { files } => files.iter().for_each(|f| v.file(f, pos)),
                SortInput::Procedure { target } => perform_target(target, pos, v),
                SortInput::None => {}
            }
            sort_output(output, pos, v);
        }
        Stmt::Merge {
            file,
            keys,
            using,
            output,
            ..
        } => {
            v.file(file, pos);
            for k in keys {
                for id in &k.keys {
                    ident(id, v);
                }
            }
            using.iter().for_each(|f| v.file(f, pos));
            sort_output(output, pos, v);
        }
        Stmt::Release { record, from } => {
            ident(record, v);
            if let Some(f) = from {
                operand(f, v);
            }
        }
        Stmt::Return {
            file,
            into,
            handlers: h,
        } => {
            v.file(file, pos);
            if let Some(i) = into {
                ident(i, v);
            }
            handlers(h, v);
        }
        Stmt::Allocate { target, returning, .. } => {
            ident(target, v);
            if let Some(r) = returning {
                ident(r, v);
            }
        }
        Stmt::Free { targets: ts } => ts.iter().for_each(|t| ident(t, v)),
        Stmt::Entry { using, .. } => using.iter().for_each(|u| ident(&u.name, v)),
        Stmt::Unlock { file } => v.file(file, pos),
        Stmt::GoBack { returning: None }
        | Stmt::Exit { .. }
        | Stmt::Continue
        | Stmt::NextSentence
        | Stmt::Commit
        | Stmt::Rollback
        | Stmt::Exec { .. }
        | Stmt::Unparsed { .. } => {}
    }
}

fn sort_output(o: &SortOutput, pos: Pos, v: &mut dyn Visitor) {
    match o {
        SortOutput::Giving { files } => files.iter().for_each(|f| v.file(f, pos)),
        SortOutput::Procedure { target } => perform_target(target, pos, v),
        SortOutput::None => {}
    }
}
