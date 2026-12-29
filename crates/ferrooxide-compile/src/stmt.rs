//! Statement code generation.

use crate::types::Type;
use crate::*;
use ferrooxide_rt::{CmpOp, Edge as REdge, FmtArg, StoreMode, SysTask, Target};

/// The target of a store.
pub(crate) enum Lhs<'e> {
    /// an expression, compiled in a scope
    Expr(&'e Expr, usize),
    /// a whole signal
    Sig(u32),
}

/// The value of a store.
pub(crate) enum Rhs<'e> {
    /// an expression, compiled in a scope
    Expr(&'e Expr, usize),
    /// a whole signal's value
    Sig(u32),
}

/// A compiled event control (`Compiler::event_ctl`).
struct EventCtlCode<'e> {
    /// the control
    ctl: u32,
    /// the expressions hidden signals follow, with those signals
    followed: Vec<(u32, &'e Expr)>,
    /// the slots of the event-object handles of its event properties
    dynamic: Vec<u32>,
}

impl<'a> Compiler<'a> {
    /// Value of an assignment RHS converted to the LHS width.
    pub(crate) fn rhs_value(&mut self, rhs: &Expr, sid: usize, lw: u32) -> R<u32> {
        let (rw, rs) = self.type_of(rhs, sid)?.ws();
        // a stream wider than its target is an error (IEEE 1800-2017 11.4.14)
        if matches!(rhs.kind, ExprKind::Stream { .. }) && rw > lw {
            return self.err(format!("a streaming concatenation of {rw} bits is wider than its {lw}-bit target"));
        }
        let w = rw.max(lw);
        let v = self.expr(rhs, sid, w, rs)?;
        Ok(self.resize(v, w, lw, false))
    }

    /// Store targets of an lvalue, msb-first, with widths.
    pub(crate) fn targets(&mut self, e: &Expr, sid: usize, out: &mut Vec<(Option<Target>, u32)>) -> R<()> {
        if self.sigs.has_structs && matches!(&e.kind, ExprKind::Index(..) | ExprKind::Range(..) | ExprKind::IndexedRange(..) | ExprKind::Member(..)) {
            if let Some(Ok(w)) = self.struct_walk(e, sid, true) {
                // (IEEE 1800-2017 7.3.2)
                if w.tag_write {
                    return self.err("a member of a tagged union is set only by a tagged union expression");
                }
            }
        }
        if let Some(n) = self.lv_norm(e, sid) {
            return self.targets(&n, sid, out);
        }
        match &e.kind {
            ExprKind::Concat(v) => {
                for x in v {
                    // (IEEE 1800-2017 11.3.1: no real operands in a concatenation)
                    if matches!(self.type_of(x, sid)?, Type::Real) {
                        return self.err("a real value in a concatenation");
                    }
                    self.targets(x, sid, out)?;
                }
                Ok(())
            }
            ExprKind::Ident(_) | ExprKind::Hier(_) => match self.resolve_base(e, sid)? {
                Some(expr::Base::Sig(s)) => {
                    let s = self.redir(s);
                    let i = self.sig(s);
                    if i.depth > 0 {
                        return self.err(format!("cannot assign to whole array '{}'", i.name));
                    }
                    out.push((Some(Target::Whole { sig: s }), i.width));
                    Ok(())
                }
                _ => self.err("assignment to a non-variable"),
            },
            ExprKind::Index(a, i) => {
                if let Some(arr) = self.array_of(a, sid) {
                    let arr = self.redir(arr);
                    let info = self.sig(arr).clone();
                    if self.is_const(i, sid) {
                        let e = self.const_index(i, sid)?.map_or(-1, |v| v - info.arr_lo);
                        let t = if e >= 0 && e < info.depth as i64 {
                            Some(Target::ElemK { sig: arr, e: e as u32 })
                        } else {
                            None
                        };
                        out.push((t, info.width));
                        return Ok(());
                    }
                    let ix = self.index_of(i, sid, false, -info.arr_lo)?;
                    out.push((Some(Target::Elem { sig: arr, ix }), info.width));
                    return Ok(());
                }
                // bit of an array element: mem[i][b]
                if let ExprKind::Index(arr_e, ai) = &a.kind {
                    if let Some(arr) = self.array_of(arr_e, sid) {
                        let arr = self.redir(arr);
                        let info = self.sig(arr).clone();
                        let ix = self.index_of(ai, sid, false, -info.arr_lo)?;
                        let (neg, k) = Self::bit_map(info.msb, info.lsb);
                        if !self.is_const(i, sid) {
                            // a bit at a run-time offset
                            let bix = self.index_of(i, sid, neg, k)?;
                            out.push((Some(Target::ElemDynPart { sig: arr, ix, bix, w: 1 }), 1));
                            return Ok(());
                        }
                        let off = match self.const_index(i, sid)? {
                            Some(b) if neg => k - b,
                            Some(b) => b + k,
                            None => -1,
                        };
                        if off < 0 || off >= info.width as i64 {
                            out.push((None, 1));
                        } else {
                            out.push((Some(Target::ElemPart { sig: arr, ix, lsb: off as u32, w: 1 }), 1));
                        }
                        return Ok(());
                    }
                }
                let s = self.lsig(a, sid)?;
                let info = self.sig(s).clone();
                let (neg, k) = Self::bit_map(info.msb, info.lsb);
                if self.is_const(i, sid) {
                    let off = match self.const_index(i, sid)? {
                        Some(b) if neg => k - b,
                        Some(b) => b + k,
                        None => -1,
                    };
                    if off < 0 || off >= info.width as i64 {
                        out.push((None, 1));
                    } else {
                        out.push((Some(Target::Part { sig: s, lsb: off as u32, w: 1 }), 1));
                    }
                } else {
                    let ix = self.index_of(i, sid, neg, k)?;
                    out.push((Some(Target::DynPart { sig: s, ix, w: 1 }), 1));
                }
                Ok(())
            }
            ExprKind::Range(a, m, l) => {
                let (Some(mv), Some(lv)) = (self.select_bound(m, sid)?, self.select_bound(l, sid)?) else {
                    // an x/z bound: nothing is written
                    out.push((None, 1));
                    return Ok(());
                };
                let pw = ((mv - lv).abs() + 1) as u32;
                if let ExprKind::Index(arr_e, ai) = &a.kind {
                    if let Some(arr) = self.array_of(arr_e, sid) {
                        let arr = self.redir(arr);
                        let info = self.sig(arr).clone();
                        let ix = self.index_of(ai, sid, false, -info.arr_lo)?;
                        let (neg, k) = Self::bit_map(info.msb, info.lsb);
                        let off = if neg { k - lv } else { lv + k };
                        // only the bits inside the element are written
                        let (lo, hi) = (off.max(0), (off + pw as i64).min(info.width as i64));
                        if lo >= hi {
                            out.push((None, pw));
                            return Ok(());
                        }
                        if off + pw as i64 > hi {
                            out.push((None, (off + pw as i64 - hi) as u32));
                        }
                        out.push((Some(Target::ElemPart { sig: arr, ix, lsb: lo as u32, w: (hi - lo) as u32 }), (hi - lo) as u32));
                        if lo > off {
                            out.push((None, (lo - off) as u32));
                        }
                        return Ok(());
                    }
                }
                let s = self.lsig(a, sid)?;
                let info = self.sig(s).clone();
                let (neg, k) = Self::bit_map(info.msb, info.lsb);
                let off = if neg { k - lv } else { lv + k };
                if off >= 0 && off + pw as i64 <= info.width as i64 {
                    out.push((Some(Target::Part { sig: s, lsb: off as u32, w: pw }), pw));
                } else {
                    let c = self.const_slot(&Const::from_i64(off, 64, true));
                    let ix = rt::Index { slot: c, w: 64, signed: true, neg: false, k: 0 };
                    out.push((Some(Target::DynPart { sig: s, ix, w: pw }), pw));
                }
                Ok(())
            }
            ExprKind::IndexedRange(a, base, width, up) => {
                if !self.is_const_expr(width, sid) {
                    return self.err("the width of an indexed part-select is not a constant expression");
                }
                let pw = self.const_int(width, sid)? as u32;
                // of an array element: mem[i][b +: w]
                if let ExprKind::Index(arr_e, ai) = &a.kind {
                    if let Some(arr) = self.array_of(arr_e, sid) {
                        let arr = self.redir(arr);
                        let info = self.sig(arr).clone();
                        let ix = self.index_of(ai, sid, false, -info.arr_lo)?;
                        let (neg, k) = Self::index_part_map(info.msb, info.lsb, pw, *up);
                        let bix = self.index_of(base, sid, neg, k)?;
                        out.push((Some(Target::ElemDynPart { sig: arr, ix, bix, w: pw }), pw));
                        return Ok(());
                    }
                }
                let s = self.lsig(a, sid)?;
                let info = self.sig(s).clone();
                let (neg, k) = Self::index_part_map(info.msb, info.lsb, pw, *up);
                let ix = self.index_of(base, sid, neg, k)?;
                out.push((Some(Target::DynPart { sig: s, ix, w: pw }), pw));
                Ok(())
            }
            ExprKind::Member(..) => self.member_error(e, sid),
            _ => self.err("invalid assignment target"),
        }
    }

    /// The signal an assignment target names (for a store that writes the whole signal).
    fn lsig(&mut self, e: &Expr, sid: usize) -> R<u32> {
        match self.resolve_base(e, sid)? {
            Some(expr::Base::Sig(s)) => Ok(self.redir(s)),
            _ => self.err("invalid assignment target"),
        }
    }

    /// The parts of a target: (store target, width), msb first (a concatenation has several).
    fn lhs_targets(&mut self, lhs: &Lhs) -> R<Vec<(Option<Target>, u32)>> {
        match lhs {
            Lhs::Sig(s) => {
                let s = self.redir(*s);
                Ok(vec![(Some(Target::Whole { sig: s }), self.sig(s).width)])
            }
            Lhs::Expr(e, sid) => {
                let mut v = Vec::new();
                self.targets(e, *sid, &mut v)?;
                Ok(v)
            }
        }
    }

    /// The width of a target.
    pub(crate) fn lhs_width(&mut self, lhs: &Lhs) -> R<u32> {
        match lhs {
            Lhs::Sig(s) => Ok(self.sig(*s).width),
            Lhs::Expr(e, sid) => Ok(self.type_of(e, *sid)?.width()),
        }
    }

    /// Store a value (slot, width) into an lvalue.
    pub(crate) fn store_value(&mut self, lhs: &Lhs, mut slot: u32, w: u32, mode: StoreMode) -> R<()> {
        // (a nonblocking write through a reference of a shared subroutine: see `unit_ref_bad`)
        if let (Lhs::Expr(e, s), false) = (lhs, mode == StoreMode::Blocking || self.subr.unit_ref_vars.is_empty()) {
            let mut base = *e;
            while let ExprKind::Index(b, _) | ExprKind::Range(b, ..) | ExprKind::IndexedRange(b, ..) | ExprKind::Member(b, _) = &base.kind {
                base = b;
            }
            if let ExprKind::Ident(n) = &base.kind {
                if matches!(self.lookup(n, *s), Some(Sym::Sig(r)) if self.subr.unit_ref_vars.contains(&r)) {
                    self.subr.unit_ref_bad.set(true);
                }
            }
        }
        // a 2-state member of a 4-state unpacked struct (`s.i = x`): x and z bits become 0
        if let Lhs::Expr(e @ Expr { kind: ExprKind::Member(..) | ExprKind::Index(..), .. }, s) = lhs {
            if !self.sigs.two_state_parts.is_empty() && matches!(self.struct_walk(e, *s, true), Some(Ok(crate::types::Walk { ty: Some(ref t), .. })) if t.two_state && t.leaf == crate::types::Leaf::Bits && t.class.is_none()) {
                let d = self.tmp(w);
                self.emit(Instr::Un { op: rt::UnOp::To2, d, s: slot, w });
                slot = d;
            }
        }
        // a property of an object (an output argument, a `$sscanf` result)
        if let Lhs::Expr(e, s) = lhs {
            if !self.classes.list.is_empty() && self.has_prop(e, *s)? && self.prop_store(e, crate::class::PropRhs::Slot(slot, w), *s)? {
                return Ok(());
            }
        }
        // an element of a queue or dynamic array
        if let Lhs::Expr(e @ Expr { kind: ExprKind::Index(a, _), .. }, s) = lhs {
            if self.sigs.has_dyn {
                if let Some((_, elem)) = self.dyn_arr_type(a, *s)? {
                    let v = if elem.leaf == crate::types::Leaf::Bits && elem.class == NONE { self.resize(slot, w, elem.w, false) } else { slot };
                    if self.dyn_elem_store(e, v, *s)? {
                        return Ok(());
                    }
                }
            }
        }
        // a part of an element (a member of a struct element: `q[i].f`)
        if let Lhs::Expr(e, s) = lhs {
            if self.sigs.has_dyn && self.dyn_part_store(e, slot, w, *s)? {
                return Ok(());
            }
        }
        let ts = self.lhs_targets(lhs)?;
        let total: u32 = ts.iter().map(|t| t.1).sum();
        let v = self.resize(slot, w, total, false);
        if ts.len() == 1 {
            if let Some(t) = ts[0].0 {
                self.emit(Instr::Store { t, s: v, mode });
            }
            return Ok(());
        }
        let mut off = 0;
        for (t, tw) in ts.iter().rev() {
            if let Some(t) = t {
                let d = self.tmp(*tw);
                self.emit(Instr::Slice { d, s: v, sw: total, lsb: off, w: *tw });
                self.emit(Instr::Store { t: *t, s: d, mode });
            }
            off += tw;
        }
        Ok(())
    }

    /// A process for a continuous assignment / port connection.
    pub(crate) fn assign_proc(&mut self, lhs: Lhs, rhs: Rhs, delay: Option<&Expr>) -> R<()> {
        let name = match (&lhs, &rhs) {
            (Lhs::Expr(_, s), _) | (_, Rhs::Expr(_, s)) => self.scopes[*s].name.clone(),
            _ => String::new(),
        };
        let p = self.begin_proc(name, ProcClass::Normal);
        self.prog.procs[p as usize].fusible = delay.is_none();
        let top = self.here();
        let lw = self.lhs_width(&lhs)?;
        let mut reads = Vec::new();
        let v = match &rhs {
            Rhs::Expr(e, sid) => {
                let (real, layout) = match &lhs {
                    Lhs::Expr(l, ls) => (self.type_of(l, *ls)?, self.target_layout(l, *ls)),
                    Lhs::Sig(s) => (self.sig_type(*s), self.layout(*s).map(|l| (*l).clone())),
                };
                let v = self.value_for(e, *sid, lw, real, layout.as_ref())?;
                self.reads_expr(e, *sid, &mut reads);
                v
            }
            Rhs::Sig(s) => {
                reads.push((*s, NONE));
                let i = self.sig(*s).clone();
                self.resize(i.slot, i.width, lw, i.signed)
            }
        };
        if let Lhs::Expr(e, sid) = &lhs {
            self.reads_lvalue(e, *sid, &mut reads);
        }
        if let Some(d) = delay {
            let sid = match (&lhs, &rhs) {
                (Lhs::Expr(_, s), _) | (_, Rhs::Expr(_, s)) => *s,
                _ => 0,
            };
            // an inertial delay: the update is scheduled (replacing a pending one), the process
            // goes on waiting for its inputs
            let ds = self.delays3(d, sid)?;
            self.store_value(&lhs, v, lw, StoreMode::Inertial(ds))?;
            // the driven net reads x until the first delayed update: the driver has no value
            // yet, which is unknown, not the undriven net's z
            for (t, _) in self.lhs_targets(&lhs)? {
                if let Some(Target::Whole { sig }) = t {
                    let i = self.sig(sig).clone();
                    if i.kind == SigKind::Wire && i.depth == 0 {
                        let n = rt::nw(i.width);
                        for k in 0..n {
                            let m = if k == n - 1 { rt::tmask(i.width) } else { !0 };
                            self.prog.mem[i.slot as usize + k] = m;
                            self.prog.mem[i.slot as usize + n + k] = m;
                        }
                    }
                }
            }
        } else {
            self.store_value(&lhs, v, lw, StoreMode::Blocking)?;
        }
        if reads.is_empty() {
            self.emit(Instr::Halt);
        } else {
            let ctl = self.make_ctl(reads.into_iter().map(|(s, e)| (s, REdge::Any, e)).collect());
            self.emit(Instr::Wait { ctl });
            self.emit(Instr::Jmp { to: top });
        }
        self.end_proc();
        Ok(())
    }

    /// A disable target resolved after code generation (first candidate path with blocks).
    pub(crate) fn disable_target(&mut self, cands: Vec<String>) -> u32 {
        let target = self.prog.disables.len() as u32;
        self.prog.disables.push(Vec::new());
        self.code.pending_disables.push((target, cands, self.file.clone(), self.line));
        target
    }

    /// `lhs` with its run-time indices replaced by hidden variables set now (their memory is
    /// added to `frame`): the target of an event-controlled nonblocking assignment is the one
    /// its indices name at the statement.
    fn capture_indices(&mut self, lhs: &Expr, sid: usize, frame: &mut Vec<(u32, u32)>) -> R<Expr> {
        let cap = |c: &mut Self, e: &Expr, frame: &mut Vec<(u32, u32)>| -> R<Box<Expr>> {
            if c.is_const(e, sid) {
                return Ok(Box::new(e.clone()));
            }
            let (v, w, signed) = c.self_expr(e, sid)?;
            let name = format!("$nbaix{}", c.prog.signals.len());
            let h = c.new_var(format!("{}.{name}", c.scopes[sid].name), w, signed);
            c.prog.names.pop(); // (no VCD entry)
            c.scopes[sid].syms.insert(name.clone(), Sym::Sig(h));
            let slot = c.sig(h).slot;
            c.emit(Instr::Copy { d: slot, s: v, w });
            frame.push((slot, rt::words(w)));
            Ok(Box::new(ExprKind::Ident(name).into()))
        };
        Ok(match &lhs.kind {
            ExprKind::Index(a, i) => {
                let a = self.capture_indices(a, sid, frame)?;
                ExprKind::Index(Box::new(a), cap(self, i, frame)?).into()
            }
            ExprKind::Range(a, m, l) => ExprKind::Range(Box::new(self.capture_indices(a, sid, frame)?), m.clone(), l.clone()).into(),
            ExprKind::IndexedRange(a, b, w, up) => {
                let a = self.capture_indices(a, sid, frame)?;
                ExprKind::IndexedRange(Box::new(a), cap(self, b, frame)?, w.clone(), *up).into()
            }
            ExprKind::Concat(v) => ExprKind::Concat(v.iter().map(|x| self.capture_indices(x, sid, frame)).collect::<R<_>>()?).into(),
            e => e.clone().into(),
        })
    }

    /// The control of an event control, its expressions that hidden signals follow (with
    /// those signals), and the slots of the event-object handles of its event properties.
    fn event_ctl<'e>(&mut self, ec: &'e EventCtl, body: &Stmt, sid: usize) -> R<EventCtlCode<'e>> {
        let mut trig = Vec::new();
        let mut followed = Vec::new();
        let mut dynamic = Vec::new();
        match ec {
            EventCtl::Star => {
                let mut reads = Vec::new();
                self.reads_stmt(body, sid, &mut reads);
                trig.extend(reads.into_iter().map(|(s, e)| (s, REdge::Any, e)));
            }
            EventCtl::List(v) => {
                for (edge, e) in v {
                    let re = match edge {
                        Edge::Any => REdge::Any,
                        Edge::Pos => REdge::Pos,
                        Edge::Neg => REdge::Neg,
                    };
                    // (IEEE 1800-2017 9.4.2: edges are of integral values)
                    if re != REdge::Any && self.type_of(e, sid)?.is_real() {
                        return self.err("an edge of a real value");
                    }
                    // an event property: its event object (taken now, IEEE 1800-2017 15.5.5)
                    if let Some(h) = self.event_handle(e, sid)? {
                        if re != REdge::Any {
                            return self.err("an edge of an event");
                        }
                        dynamic.push(h);
                        continue;
                    }
                    match &e.kind {
                        ExprKind::Ident(_) | ExprKind::Hier(_) => match self.resolve_base(e, sid)? {
                            Some(expr::Base::Sig(s)) => trig.push((s, re, NONE)),
                            _ => return self.err("event expression is not a signal"),
                        },
                        _ => {
                            // the value of the expression as a hidden signal, kept up to date by
                            // a combinational process; edges and changes are detected on it
                            let h = self.event_signal(e, sid)?;
                            trig.push((h, re, NONE));
                            followed.push((h, e));
                        }
                    }
                }
            }
        }
        Ok(EventCtlCode { ctl: self.make_ctl(trig), followed, dynamic })
    }

    /// `@(e, posedge f, ...)` where each expression reads values of objects: their values
    /// now, then after each property write until one changed as its edge says (IEEE
    /// 1800-2017 9.4.2: an edge of the least significant bit).
    ///
    /// An expression that reads a reference of a shared subroutine (`unit_ref_vars`) wakes
    /// the process on the change of what it reads, the referred signal included
    /// (`Instr::WatchRef`).
    fn object_event(&mut self, v: &[(Edge, Expr)], sid: usize) -> R<()> {
        let mut trig = Vec::new();
        let mut watch = Vec::new();
        for (_, e) in v {
            let refs = self.unit_refs_in(e, sid);
            if self.reads_object(e, sid) {
                trig.push((self.obj_sig(), REdge::Any, NONE));
            }
            if !refs.is_empty() || !self.reads_object(e, sid) {
                trig.extend(self.reads_past_refs(e, sid).into_iter().map(|(s, x)| (s, REdge::Any, x)));
            }
            watch.extend(refs);
        }
        // (a reference to an element of an array no variable holds: element writes wake it
        // through the object signal)
        if !watch.is_empty() {
            let o = self.obj_sig();
            self.watchable(o);
        }
        trig.sort_by_key(|t| (t.0, t.2));
        trig.dedup();
        let mut olds = Vec::new();
        for (_, e) in v {
            let (w, _) = self.type_of(e, sid)?.ws();
            if self.type_of(e, sid)?.is_real() {
                return self.err("an event control on a real property is not supported");
            }
            let x = self.expr(e, sid, w, false)?;
            let o = self.ptmp(w);
            self.emit(Instr::Copy { d: o, s: x, w });
            olds.push((o, w));
        }
        let ctl = self.make_ctl(trig);
        let top = self.here();
        for &r in &watch {
            let r = self.sig(r).slot;
            self.emit(Instr::WatchRef { r, ctl });
        }
        self.emit(Instr::Wait { ctl });
        let c = |me: &mut Self, k: i64| me.const_slot(&Const::from_i64(k, 1, false));
        let mut done = Vec::new();
        for ((edge, e), &(o, w)) in v.iter().zip(&olds) {
            let n = self.expr(e, sid, w, false)?;
            let hit = self.tmp(1);
            match edge {
                Edge::Any => {
                    self.emit(Instr::Cmp { op: rt::CmpOp::CaseNe, d: hit, a: o, b: n, w });
                }
                Edge::Pos | Edge::Neg => {
                    let (ob, nb) = (self.resize(o, w, 1, false), self.resize(n, w, 1, false));
                    // from `from` to anything else, or from x/z to `to`
                    let (from, to) = if *edge == Edge::Pos { (c(self, 0), c(self, 1)) } else { (c(self, 1), c(self, 0)) };
                    let (z, one) = (c(self, 0), c(self, 1));
                    let (a1, a2, b1, b2, b3) = (self.tmp(1), self.tmp(1), self.tmp(1), self.tmp(1), self.tmp(1));
                    self.emit(Instr::Cmp { op: rt::CmpOp::CaseEq, d: a1, a: ob, b: from, w: 1 });
                    self.emit(Instr::Cmp { op: rt::CmpOp::CaseNe, d: a2, a: nb, b: from, w: 1 });
                    self.emit(Instr::Bin { op: rt::BinOp::And, d: a1, a: a1, b: a2, w: 1 });
                    self.emit(Instr::Cmp { op: rt::CmpOp::CaseNe, d: b1, a: ob, b: z, w: 1 });
                    self.emit(Instr::Cmp { op: rt::CmpOp::CaseNe, d: b2, a: ob, b: one, w: 1 });
                    self.emit(Instr::Cmp { op: rt::CmpOp::CaseEq, d: b3, a: nb, b: to, w: 1 });
                    self.emit(Instr::Bin { op: rt::BinOp::And, d: b1, a: b1, b: b2, w: 1 });
                    self.emit(Instr::Bin { op: rt::BinOp::And, d: b1, a: b1, b: b3, w: 1 });
                    self.emit(Instr::Bin { op: rt::BinOp::Or, d: hit, a: a1, b: b1, w: 1 });
                }
            }
            let j = self.emit(Instr::Jz { c: hit, w: 1, to: 0 });
            done.push(self.emit(Instr::Jmp { to: 0 }));
            let h = self.here();
            self.patch(j, h);
            self.emit(Instr::Copy { d: o, s: n, w });
        }
        self.emit(Instr::Jmp { to: top });
        let end = self.here();
        for j in done {
            self.patch(j, end);
        }
        Ok(())
    }

    /// The references of shared subroutines (`unit_ref_vars`) that `e` reads.
    pub(crate) fn unit_refs_in(&mut self, e: &Expr, sid: usize) -> Vec<u32> {
        let mut out = Vec::new();
        if self.subr.unit_ref_vars.is_empty() {
            return out;
        }
        let mut e = e.clone();
        self.unit_refs_walk(&mut e, sid, &mut out);
        out.sort_unstable();
        out.dedup();
        out
    }

    /// (`unit_refs_in`)
    fn unit_refs_walk(&mut self, e: &mut Expr, sid: usize, out: &mut Vec<u32>) {
        if let ExprKind::Ident(n) = &e.kind {
            if let Some(Sym::Sig(s)) = self.lookup(n, sid) {
                if self.subr.unit_ref_vars.contains(&s) {
                    out.push(s);
                }
            }
        }
        e.for_each_child_mut(&mut |x| self.unit_refs_walk(x, sid, out));
    }

    /// The signals `e` reads (`reads_expr`) but the references of shared subroutines, which
    /// a wait watches instead (`Instr::WatchRef`).
    fn reads_past_refs(&mut self, e: &Expr, sid: usize) -> Vec<(u32, u32)> {
        let bad = self.subr.unit_ref_bad.get();
        let mut reads = Vec::new();
        self.reads_expr(e, sid, &mut reads);
        self.subr.unit_ref_bad.set(bad);
        reads.retain(|r| !self.subr.unit_ref_vars.contains(&r.0));
        reads
    }

    /// `e` reads a property through a class handle (`obj.p`, `this.p[2]`).
    fn reads_object(&mut self, e: &Expr, sid: usize) -> bool {
        if let ExprKind::Member(b, _) = &e.kind {
            if matches!(self.type_of(b, sid), Ok(Type::Class(_))) {
                return true;
            }
        }
        let mut found = false;
        let mut e = e.clone();
        e.for_each_child_mut(&mut |x| found = found || self.reads_object(x, sid));
        found
    }

    /// A hidden signal that follows the value of an event expression (e.g. `posedge a[3]`).
    fn event_signal(&mut self, e: &Expr, sid: usize) -> R<u32> {
        let (w, _) = self.type_of(e, sid)?.ws();
        let name = format!("{}.$event{}", self.scopes[sid].name, self.prog.signals.len());
        let h = self.new_var(name, w, false);
        self.prog.names.pop(); // not a user-visible name (no VCD entry)
        let p = self.begin_proc(self.scopes[sid].name.clone(), ProcClass::Normal);
        self.prog.procs[p as usize].fusible = true;
        let top = self.here();
        let v = self.expr(e, sid, w, false)?;
        self.emit(Instr::Store { t: Target::Whole { sig: h }, s: v, mode: StoreMode::Blocking });
        let mut reads = Vec::new();
        self.reads_expr(e, sid, &mut reads);
        // (a property of an object: no signal holds it, nothing would wake the wait)
        if self.reads_object(e, sid) {
            return self.err("an event control on a class property here (with other events, or in an assignment) is not supported");
        }
        let ctl = self.make_ctl(reads.into_iter().map(|(s, e)| (s, REdge::Any, e)).collect());
        self.emit(Instr::Wait { ctl });
        self.emit(Instr::Jmp { to: top });
        self.end_proc();
        Ok(h)
    }

    /// The wait of a timing control; returns the control of an `@*` (its triggers are set
    /// again once the body is compiled, see `set_star_ctl`).
    fn timing(&mut self, t: &Timing, body: &Stmt, sid: usize) -> R<Option<u32>> {
        match t {
            Timing::Delay(d) => {
                let ds = self.delay_ticks(d, sid)?;
                self.emit(Instr::Delay { s: ds });
            }
            // an event control on values of objects (`@(obj.p)`, `@(posedge this.b)`): no
            // signal holds them; every property write wakes the process, which waits again
            // until a value changed (with the edge)
            // (or on what references of a shared subroutine refer to: the same, woken by
            // changes of what they refer to)
            Timing::Event(EventCtl::List(v))
                if !v.is_empty()
                    && ((!self.classes.list.is_empty() && v.iter().all(|(_, e)| self.reads_object(e, sid))) || v.iter().any(|(_, e)| !self.unit_refs_in(e, sid).is_empty()))
                    && v.iter().all(|(_, e)| !matches!(self.event_handle(e, sid), Ok(Some(_)))) =>
            {
                self.object_event(v, sid)?;
            }
            Timing::Event(ec) => {
                let EventCtlCode { ctl, followed, dynamic } = self.event_ctl(ec, body, sid)?;
                // the hidden signals start from the expressions' values now: their processes
                // may not yet have seen a change this process made (`j = 1; @(a[j])`), which
                // would then look like an event
                for (h, e) in followed {
                    let w = self.sig(h).width;
                    let v = self.expr(e, sid, w, false)?;
                    self.emit(Instr::Store { t: Target::Whole { sig: h }, s: v, mode: StoreMode::Blocking });
                }
                // (right before the wait: it records the wait's sequence number)
                for h in dynamic {
                    self.emit(Instr::Ev { op: rt::EvOp::Arm, d: NONE, a: h });
                }
                self.emit(Instr::Wait { ctl });
                if matches!(ec, EventCtl::Star) {
                    return Ok(Some(ctl));
                }
            }
            Timing::Repeat(n, ec) => {
                let wait = Stmt::Timed { timing: Timing::Event(ec.clone()), body: Box::new(Stmt::Null), line: self.line };
                self.stmt(&Stmt::Repeat { count: n.clone(), body: Box::new(wait), line: self.line }, sid)?;
            }
            // (`Stmt::Timed` expands it)
            Timing::Cycle(_) => return self.err("a cycle delay (`##n`) is not supported here"),
        }
        Ok(None)
    }

    /// The triggers of `@*` before `body`: what it reads. Found after the body is compiled,
    /// when the scopes of its blocks (their declarations and imports) exist.
    fn set_star_ctl(&mut self, ctl: u32, body: &Stmt, sid: usize) {
        let mut reads = Vec::new();
        self.reads_stmt(body, sid, &mut reads);
        let mut trig: Vec<(u32, REdge, u32)> = reads.into_iter().map(|(s, e)| (s, REdge::Any, e)).collect();
        trig.sort_by_key(|t| (t.0, t.2, t.1 as u8));
        trig.dedup();
        self.prog.ctls[ctl as usize].triggers = trig;
    }

    /// Compile a statement.
    pub(crate) fn stmt(&mut self, st: &Stmt, sid: usize) -> R<()> {
        self.at(Loc::NONE, |c| c.stmt_here(st, sid))
    }

    /// (`stmt`, with the statement's location)
    fn stmt_here(&mut self, st: &Stmt, sid: usize) -> R<()> {
        // accesses through virtual interface handles: a choice between the instances
        if let Some(v) = self.vif_stmt(st, sid)? {
            let v: &'a Stmt = Box::leak(Box::new(v));
            return self.stmt_here(v, sid);
        }
        if let Some(v) = self.names_stmt(st, sid) {
            let v: &'a Stmt = Box::leak(Box::new(v));
            return self.stmt_here(v, sid);
        }
        match st {
            Stmt::Null => {}
            Stmt::ProcAssert(a) => self.proc_assert(a, sid)?,
            Stmt::AssertFlush => {
                let g = self.prog.flushes.len() as u32;
                self.prog.flushes.push(Vec::new());
                self.code.flush_group = Some(g);
                self.emit(Instr::Assert(rt::AssertOp::Flush { ids: g }));
            }
            Stmt::IfMatches { cond, then_s, else_s, line } => {
                self.line = *line;
                let x = self.if_matches(cond, then_s, else_s.as_deref(), *line, sid)?;
                let x: &'a Stmt = Box::leak(Box::new(x));
                return self.stmt_here(x, sid);
            }
            Stmt::CaseMatches { kind, unique, expr, items, default, line } => {
                self.line = *line;
                let x = self.case_matches(*kind, *unique, expr, items, default.as_deref(), *line, sid)?;
                let x: &'a Stmt = Box::leak(Box::new(x));
                return self.stmt_here(x, sid);
            }
            Stmt::Block { name, decls, imports, params, typedefs, stmts, fork } => {
                // a fork block's automatic variables belong to each branch (see below)
                // (in an automatic subroutine, block variables are automatic too)
                let auto_sub = self.subr.inline_stack.last().is_some_and(|f| f.2 .1.contains('#'));
                let has_autos = decls.iter().any(|d| d.automatic || (auto_sub && !d.static_));
                let evict = (fork.is_some() && has_autos).then(|| self.emit(Instr::Evict { defs: Box::new([]) }));
                // a block in a loop: each pass is an activation with automatic variables of
                // its own, which a branch forked from it keeps (see the fork below); the
                // branches still running from earlier passes give up the memory first
                // (also a block of such a call outside loops: the call is the activation)
                let depth = self.code.pb.last().map_or(0, |p| p.loops.len());
                let in_call = self.code.pb.last().is_some_and(|p| p.call_autos.last().is_some_and(|c| c.depth == depth));
                let loop_evict = (fork.is_none() && has_autos && (depth > 0 || in_call)).then(|| self.emit(Instr::Evict { defs: Box::new([]) }));
                let bsid = if name.is_some() || !decls.is_empty() || !imports.is_empty() || !params.is_empty() || !typedefs.is_empty() {
                    let path = match name {
                        Some(n) => format!("{}.{}", self.scopes[sid].name, n),
                        None => self.scopes[sid].name.clone(),
                    };
                    // (a block compiled again, e.g. in another call of its function, has
                    // its name already)
                    if let Some(n) = name.as_ref().filter(|_| !self.code.block_scopes.contains_key(&(sid, st as *const Stmt))) {
                        self.scope_name_free(n, n, sid)?;
                    }
                    let file = self.file.clone();
                    let b = self.new_scope(path.clone(), Some(sid), file);
                    if name.is_some() && self.code.pb.last().is_some_and(|p| p.proc != NONE) {
                        self.prog.vpi_scopes.entry(path.clone()).or_insert(false);
                    }
                    if let Some(n) = name {
                        self.scopes[sid].children.insert(n.clone(), b);
                    }
                    self.block_imports(imports, b)?;
                    self.declare_typedefs(typedefs, b);
                    self.local_params(params, b)?;
                    self.spec_typedefs(typedefs.iter().map(|t| &**t), b)?;
                    self.code.block_scopes.insert((sid, st as *const Stmt), b);
                    for d in decls {
                        let t = self.decl_ty(d, b)?;
                        let dk = t.kind;
                        let kind = match dk {
                            NetKind::Integer | NetKind::Int(_) => SigKind::Integer,
                            _ => SigKind::Reg,
                        };
                        let is_real = dk == NetKind::Real;
                        // packed dimensions: one flat vector [W-1:0], the dimensions kept
                        let (m, l, signed, pk) = t.var_vector();
                        let w = ((m - l).abs() + 1) as u32;
                        let layout = t.layout();
                        // a `static` variable of a subroutine's block: one for all calls (not in
                        // a constant function call, which starts afresh)
                        let shared = d.static_ && self.subr.inline_stack.last().is_some_and(|f| !f.2 .1.ends_with("$const"));
                        // (in an automatic subroutine, block variables are automatic too)
                        let in_auto = !d.static_ && self.subr.inline_stack.last().is_some_and(|f| f.2 .1.contains('#'));
                        for dl in &d.names {
                            let key = (self.subr.inline_stack.last().map_or(0, |f| f.2 .0), dl as *const Declarator);
                            let full = self.full_declarator(&t, dl)?;
                            let dl = &*full;
                            if shared {
                                if let Some(&s) = self.subr.static_vars.get(&key) {
                                    self.scopes[b].syms.insert(dl.name.clone(), Sym::Sig(s));
                                    continue;
                                }
                            }
                            if let Some(h) = &dl.heap {
                                if shared {
                                    return self.err(format!("'{}': a static queue or dynamic array in a subroutine's block is not supported", dl.name));
                                }
                                // a queue or dynamic array
                                let elem = self.elem_for(dk, w, signed, t.class_name(), b)?;
                                let elem = self.nest_elem(elem, &dl.inner, b)?;
                                let s = self.new_dyn(format!("{path}.{}", dl.name), &dl.name, elem, h, b)?;
                                self.dyn_layout(s, layout.as_ref());
                                self.dyn_enum(s, &t.r.packed, b);
                                if d.automatic || in_auto {
                                    self.sigs.automatic.insert(s);
                                }
                                if let Some(init) = &dl.init {
                                    let init = &self.named(init, b);
                                    let ty = self.sig_type(s);
                                    let v = self.value_for(init, b, 64, ty, None)?;
                                    self.emit(Instr::Store { t: Target::Whole { sig: s }, s: v, mode: StoreMode::Blocking });
                                } else if d.automatic || in_auto {
                                    // (empty on each entry, IEEE 1800-2017 6.21)
                                    self.reset_auto(s);
                                }
                                continue;
                            }
                            // (a multi-dimensional array is stored flat, row-major, as in a module)
                            let mut md: Option<Vec<UnpackedDim>> = None;
                            let (depth, lo, desc) = if dl.dims.len() > 1 {
                                let mut dims = Vec::new();
                                let mut total: u64 = 1;
                                for (x, y) in &dl.dims {
                                    let (a, b2) = (self.const_int(x, b)?, self.const_int(y, b)?);
                                    let n = ((a - b2).abs() + 1) as u32;
                                    total *= n as u64;
                                    dims.push((a.min(b2), n, a > b2));
                                }
                                if total > u32::MAX as u64 {
                                    return self.err(format!("array '{}' is too large", dl.name));
                                }
                                md = Some(dims);
                                (total as u32, 0, false)
                            } else if let Some((a, b2)) = dl.dims.first() {
                                let (a, b2) = (self.const_int(a, b)?, self.const_int(b2, b)?);
                                (((a - b2).abs() + 1) as u32, a.min(b2), a > b2)
                            } else {
                                (0, 0, false)
                            };
                            let s =
                                self.new_signal(format!("{path}.{}", dl.name), w, signed, depth, m, l, lo, kind);
                            if depth > 0 {
                                // (its array methods and assignments with queues take the paths
                                // of those, as for a module's array)
                                self.sigs.has_dyn = true;
                            }
                            if (d.automatic || in_auto) && !shared {
                                self.not_sparse_auto(s)?;
                                self.sigs.automatic.insert(s);
                            }
                            if desc {
                                self.sigs.desc_arrays.insert(s);
                            }
                            if let Some(d) = md {
                                self.sigs.md_dims.insert(s, d);
                                self.scopes[b].syms.insert(format!("$flat:{}", dl.name), Sym::Sig(s));
                            }
                            if let Some(d) = &pk {
                                self.sigs.packed_dims.insert(s, d.clone());
                                self.scopes[b].syms.insert(format!("$flat:{}", dl.name), Sym::Sig(s));
                            }
                            if is_real {
                                self.mark_real(s);
                            }
                            if dk == NetKind::String {
                                self.mark_string(s);
                            }
                            if dk == NetKind::Event {
                                self.zero_init(s);
                            }
                            if dk == NetKind::Class {
                                let c = self.class_named(t.class_name().unwrap_or_default(), b)?;
                                self.sigs.types[s as usize] = Type::Class(c);
                                self.zero_init(s);
                            }
                            self.mark_two_state(s, dk);
                            self.scopes[b].syms.insert(dl.name.clone(), Sym::Sig(s));
                            self.set_layout(s, &dl.name, layout.clone(), b)?;
                            if shared {
                                // its initial value once, as for a module variable
                                self.subr.static_vars.insert(key, s);
                                let i = self.sig(s);
                                let lo = i.slot;
                                let hi = lo + rt::words(i.width) * i.stored_elems() as u32;
                                self.subr.static_mem.push((lo, hi));
                                if let Some(init) = &dl.init {
                                    let init = &self.named(init, b);
                                    self.decl_init(init, s, kind, dk, is_real, depth, w, None, None, &dl.name, b)?;
                                }
                                continue;
                            }
                            // a variable declared `static`: its initial value once, before the
                            // processes start (IEEE 1800-2017 6.21), not at each entry (an
                            // implicitly static one with an initializer, which 6.21 does not
                            // allow, is set at each entry)
                            if let Some(init) = dl.init.as_ref().filter(|_| d.static_ && !self.sigs.automatic.contains(&s)) {
                                let init = &self.named(init, b);
                                if self.is_const(init, b) && !matches!(self.sig_type(s), Type::Class(_) | Type::Dyn { .. } | Type::Event) {
                                    self.decl_init(init, s, kind, dk, is_real, depth, w, None, None, &dl.name, b)?;
                                } else {
                                    let line = self.line;
                                    self.push_init(Job::Init { lhs: ExprKind::Ident(dl.name.clone()).into(), rhs: (**init).clone(), scope: b, line });
                                }
                            } else if let Some(init) = dl.init.as_ref().filter(|_| depth > 0) {
                                // an unpacked array: assigned as a whole, element by element
                                let line = self.line;
                                let st = Stmt::Assign { lhs: ExprKind::Ident(dl.name.clone()).into(), rhs: (*init).clone(), nonblocking: false, timing: None, line };
                                self.stmt(&st, b)?;
                            } else if let Some(init) = &dl.init {
                                let init = &self.named(init, b);
                                let ty = self.sig_type(s);
                                let l = self.layout(s);
                                let v = self.value_for(init, b, w, ty, l.as_deref())?;
                                self.emit(Instr::Store { t: Target::Whole { sig: s }, s: v, mode: StoreMode::Blocking });
                            } else if self.sigs.automatic.contains(&s) {
                                // (its default value on each entry, IEEE 1800-2017 6.21)
                                self.reset_auto(s);
                            }
                        }
                        if d.konst {
                            for dl in &d.names {
                                if let Some(Sym::Sig(s)) = self.scopes[b].syms.get(&dl.name) {
                                    self.sigs.konst.insert(*s);
                                }
                            }
                        }
                    }
                    b
                } else {
                    sid
                };
                // the memory of the automatic variables (also those of a block of an
                // automatic subroutine): private to a fork branch running here
                let mut auto_mem: Vec<(u32, u32)> = Vec::new();
                for d in decls.iter().filter(|d| !d.static_) {
                    for n in &d.names {
                        if let Some(Sym::Sig(s)) = self.scopes[bsid].syms.get(&n.name).cloned().filter(|s| matches!(s, Sym::Sig(x) if self.sigs.automatic.contains(x))) {
                            let i = self.sig(s);
                            auto_mem.push((i.slot, rt::words(i.width) * i.depth.max(1)));
                        }
                    }
                }
                let statics = decls.iter().map(|d| d.names.len()).sum::<usize>() != auto_mem.len();
                if fork.is_none() {
                    for &(lo, n) in &auto_mem {
                        self.note_frame(lo, lo + n);
                    }
                }
                let reg = match name {
                    Some(n) => {
                        let path = format!("{}.{}", self.scopes[sid].name, n);
                        self.open_block(path)
                    }
                    None => None,
                };
                // in constant evaluation: a `disable` of the block jumps to its end
                let const_block = name.is_some() && reg.is_none() && fork.is_none();
                if let (true, Some(n)) = (const_block, name) {
                    let path = format!("{}.{}", self.scopes[sid].name, n);
                    self.code.const_blocks.push((path, Vec::new()));
                }
                match fork {
                    None => {
                        let pushed = match loop_evict {
                            Some(evict) if !auto_mem.is_empty() => {
                                self.code.pb.last_mut().unwrap().loop_autos.push(crate::LoopAutos { depth, mem: auto_mem.clone(), evict });
                                true
                            }
                            _ => false,
                        };
                        let r = stmts.iter().try_for_each(|s| self.stmt(s, bsid));
                        if pushed {
                            self.code.pb.last_mut().unwrap().loop_autos.pop();
                        }
                        r?;
                        // (no branch keeps the variables: no eviction, a jump to the next
                        // instruction)
                        if let Some(e) = loop_evict {
                            let code = &mut self.code.pb.last_mut().unwrap().code;
                            if matches!(&code[e], Instr::Evict { defs } if defs.is_empty()) {
                                code[e] = Instr::Jmp { to: e as u32 + 1 };
                            }
                        }
                    }
                    Some(join) => {
                        let join_k = match join {
                            Join::All => 0,
                            Join::Any => 1,
                            Join::None => 2,
                        };
                        // a subroutine that calls itself from the branches of its fork: this
                        // fork starts new instances of the branches being compiled, which read
                        // the variables of the outer call; this call's are copied there for
                        // them (each instance keeps its own copy: a snapshot, not shared)
                        if let Some(k) = self.code.forks.iter().position(|f| std::ptr::eq(f.st, st)) {
                            self.fork_again(k, sid, &auto_mem, statics, join_k, evict)?;
                            if const_block {
                                let (_, jumps) = self.code.const_blocks.pop().unwrap();
                                let h = self.here();
                                for j in jumps {
                                    self.patch(j, h);
                                }
                            }
                            self.close_block(reg);
                            return Ok(());
                        }
                        self.code.forks.push(ForkCtx {
                            st: st as *const Stmt,
                            sid,
                            autos: auto_mem.clone(),
                            statics,
                            again: Vec::new(),
                            outer: None,
                        });
                        // each statement runs as its own process; the parent starts them all
                        let parent = self.code.pb.last().unwrap().proc;
                        let in_unit = self.code.pb.last().unwrap().unit;
                        let parent = if in_unit { NONE } else { parent };
                        let mem0 = self.prog.mem.len() as u32;
                        let mut children = Vec::new();
                        for s in stmts {
                            let pname = self.scopes[bsid].name.clone();
                            let c = self.begin_proc(pname, ProcClass::Spawned);
                            self.prog.procs[c as usize].parent = parent;
                            for &ob in &self.code.open_blocks {
                                self.code.block_reg[ob].1.children.push(c);
                            }
                            self.stmt(s, bsid)?;
                            self.emit(Instr::Halt);
                            self.end_proc();
                            children.push(c);
                        }
                        if in_unit {
                            // (the branches' memory is not the call's frame: theirs, if any,
                            // is their own)
                            self.subr.static_mem.push((mem0, self.prog.mem.len() as u32));
                        }
                        let join = join_k;
                        // join_any, join_none: the branches keep the automatic variables of the
                        // blocks of this pass of the innermost loop (IEEE 1800-2017 6.21: each
                        // pass is another activation), taken when they start
                        // (and those of the inlined automatic call the fork is in, each call
                        // another activation; blocks of the call outside loops count as passes)
                        if join_k != 0 {
                            let pb = self.code.pb.last().unwrap();
                            let depth = pb.loops.len();
                            let call_depth = pb.call_autos.last().map(|c| c.depth);
                            let mut inner: Vec<(Vec<(u32, u32)>, usize)> = pb.loop_autos.iter().filter(|x| (depth > 0 || call_depth == Some(0)) && x.depth == depth).map(|x| (x.mem.clone(), x.evict)).collect();
                            inner.extend(pb.call_autos.last().map(|x| (x.mem.clone(), x.evict)));
                            for (mem, e) in inner {
                                for &c in &children {
                                    let pd = &mut self.prog.procs[c as usize];
                                    pd.frame.extend(mem.iter().copied());
                                    pd.frame = crate::codegen::merge_ranges(std::mem::take(&mut pd.frame));
                                    pd.capture = true;
                                }
                                if let Instr::Evict { defs } = &mut self.code.pb.last_mut().unwrap().code[e] {
                                    let mut v = defs.to_vec();
                                    v.extend(children.iter().copied());
                                    *defs = v.into_boxed_slice();
                                }
                            }
                        }
                        if let Some(e) = evict {
                            // each branch has the fork block's automatic variables of its own
                            for &c in &children {
                                let pd = &mut self.prog.procs[c as usize];
                                pd.frame.extend(auto_mem.iter().copied());
                                pd.frame = crate::codegen::merge_ranges(std::mem::take(&mut pd.frame));
                                pd.capture = true;
                            }
                            self.code.pb.last_mut().unwrap().code[e] = Instr::Evict { defs: children.clone().into_boxed_slice() };
                        }
                        let ctx = self.code.forks.pop().unwrap();
                        if !ctx.again.is_empty() {
                            self.fork_reused(ctx, &children);
                        }
                        if !children.is_empty() {
                            self.emit(Instr::Fork { children: children.into_boxed_slice(), join });
                        }
                    }
                }
                if const_block {
                    let (_, jumps) = self.code.const_blocks.pop().unwrap();
                    let h = self.here();
                    for j in jumps {
                        self.patch(j, h);
                    }
                }
                self.close_block(reg);
            }
            Stmt::Assign { lhs: Expr { kind: ExprKind::Stream { left, slice, items }, .. }, rhs, nonblocking, timing, line } => {
                self.line = *line;
                if timing.is_some() {
                    return self.err("a streaming concatenation target with a delay or event control is not supported");
                }
                for x in items {
                    self.check_proc_target(x, sid)?;
                }
                let mode = if *nonblocking { StoreMode::Nba } else { StoreMode::Blocking };
                self.stream_assign(*left, slice.as_deref(), items, rhs, mode, sid)?;
            }
            Stmt::Assign { lhs, rhs, nonblocking, timing, line } => {
                self.line = *line;
                // a synchronous drive of a clocking block's output
                if let Some(st) = self.clocking_drive(lhs, rhs, *nonblocking, timing.as_ref(), sid)? {
                    let st: &'a Stmt = Box::leak(Box::new(st));
                    return self.stmt(st, sid);
                }
                if let Some(Timing::Cycle(_)) = timing {
                    return self.err("a cycle delay (`##n`) in an assignment to other than a clocking block's output");
                }
                // `inst.s.m = v`: members of a variable (or object) in another scope
                if let Some(m) = self.hier_member(lhs, sid) {
                    let st = Stmt::Assign { lhs: m, rhs: rhs.clone(), nonblocking: *nonblocking, timing: timing.clone(), line: *line };
                    return self.stmt(&st, sid);
                }
                self.check_enum_assign(lhs, rhs, sid)?;
                self.check_proc_target(lhs, sid)?;
                if *nonblocking && !self.sigs.automatic.is_empty() {
                    if let Some(n) = self.automatic_in(lhs, sid, true) {
                        return self.err(format!("nonblocking assignment to automatic variable '{n}'"));
                    }
                    if let Some(Timing::Event(EventCtl::List(l)) | Timing::Repeat(_, EventCtl::List(l))) = timing {
                        for (_, e) in l {
                            if let Some(n) = self.automatic_in(e, sid, false) {
                                return self.err(format!("automatic variable '{n}' in the event control of a nonblocking assignment"));
                            }
                        }
                    }
                }
                if self.in_program(sid) && self.lvalue_outside_program(lhs, sid) {
                    let (kind, region) = if *nonblocking { ("non-blocking", "Reactive-NBA") } else { ("blocking", "Reactive") };
                    self.warn(format!("Program {kind} assignments are not currently scheduled in the {region} region."));
                }
                if !*nonblocking && timing.is_none() && !self.code.str_ids.is_empty() && self.str_index_assign(lhs, rhs, sid)? {
                    return Ok(());
                }
                // a select of a member through a handle the lowering did not know (`h.q[i]`
                // of a foreach variable of a class key type)
                if !self.classes.list.is_empty() {
                    // (or of a static property through a handle: `h.q[i]`)
                    if let Some(n) = self.hier_select_member(lhs, sid).or_else(|| self.static_root(lhs, sid)) {
                        let st = Stmt::Assign { lhs: n, rhs: rhs.clone(), nonblocking: *nonblocking, timing: timing.clone(), line: *line };
                        return self.stmt(&st, sid);
                    }
                }
                // an element of an array property (`obj.q[i] = v`)
                if self.sigs.has_dyn && !*nonblocking && timing.is_none() && matches!(&lhs.kind, ExprKind::Index(..)) && self.dyn_elem_assign(lhs, rhs, sid)? {
                    return Ok(());
                }
                // a static property of a class (`C #(..)::x = v`)
                if let Some(n) = self.static_lhs(lhs, sid)? {
                    let st = Stmt::Assign { lhs: n, rhs: rhs.clone(), nonblocking: *nonblocking, timing: timing.clone(), line: *line };
                    return self.stmt(&st, sid);
                }
                // a static property through a handle (`h.x = v`)
                if let Some((n, _)) = self.static_via_handle(lhs, sid, true) {
                    let st = Stmt::Assign { lhs: n, rhs: rhs.clone(), nonblocking: *nonblocking, timing: timing.clone(), line: *line };
                    return self.stmt(&st, sid);
                }
                // a property of an object (a member of a struct element of an array property
                // is stored like one of an array variable's, below)
                if !self.classes.list.is_empty() && !self.prop_elem_member(lhs, sid) && self.has_prop(lhs, sid)? {
                    if *nonblocking || timing.is_some() {
                        return self.err("a nonblocking or delayed assignment to a class property is not supported");
                    }
                    // a whole fixed-size array property: element by element
                    if let Some(r) = self.array_call(rhs, sid)? {
                        let st = Stmt::Assign { lhs: lhs.clone(), rhs: r, nonblocking: false, timing: None, line: *line };
                        return self.stmt(&st, sid);
                    }
                    // (from a queue or dynamic array)
                    if self.fixed_from_dyn(lhs, rhs, false, sid)? {
                        return Ok(());
                    }
                    if let Some(pairs) = self.array_pairs(lhs, rhs, sid)? {
                        for (l, r) in pairs {
                            self.stmt(&Stmt::Assign { lhs: l, rhs: r, nonblocking: false, timing: None, line: *line }, sid)?;
                        }
                        return Ok(());
                    }
                    if !self.prop_assign(lhs, rhs, sid)? && !self.prop_part_assign(lhs, rhs, sid, *line)? {
                        return self.err("an assignment to a part of a class property is not supported");
                    }
                    return Ok(());
                }
                // an element of a queue or dynamic array (also `<=`: applied at once)
                if self.sigs.has_dyn && timing.is_none() && self.dyn_elem_assign(lhs, rhs, sid)? {
                    return Ok(());
                }
                // a fixed-size array from a queue or dynamic array
                if self.sigs.has_dyn && timing.is_none() && self.fixed_from_dyn(lhs, rhs, *nonblocking, sid)? {
                    return Ok(());
                }
                // a whole unpacked array: element by element (from a call: its result)
                if let Some(r) = self.array_call(rhs, sid)? {
                    let st = Stmt::Assign { lhs: lhs.clone(), rhs: r, nonblocking: *nonblocking, timing: timing.clone(), line: *line };
                    return self.stmt(&st, sid);
                }
                if let Some(pairs) = self.array_pairs(lhs, rhs, sid)? {
                    if timing.is_some() {
                        return self.err("a timing control in an assignment of a whole array is not supported");
                    }
                    for (l, r) in pairs {
                        let st = Stmt::Assign { lhs: l, rhs: r, nonblocking: *nonblocking, timing: None, line: *line };
                        self.stmt(&st, sid)?;
                    }
                    return Ok(());
                }
                let lt = self.type_of(lhs, sid)?;
                let lw = lt.width();
                let tl = self.target_layout(lhs, sid);
                let cut = if let Type::Dyn { .. } = lt { self.bounded_pattern(rhs, lhs, sid) } else { None };
                let v = self.value_for(cut.as_ref().unwrap_or(rhs), sid, lw, lt, tl.as_ref())?;
                // the target's old array goes (the new one is a copy or a new array)
                if let (Type::Dyn { .. }, false, None) = (lt, *nonblocking, timing) {
                    self.dyn_free_target(lhs, sid);
                }
                let lv = Lhs::Expr(lhs, sid);
                match timing {
                    None => {
                        let mode = if *nonblocking { StoreMode::Nba } else { StoreMode::Blocking };
                        self.store_value(&lv, v, lw, mode)?;
                    }
                    Some(Timing::Delay(d)) if *nonblocking => {
                        let ds = self.delay_ticks(d, sid)?;
                        self.store_value(&lv, v, lw, StoreMode::NbaDelay(ds))?;
                    }
                    Some(t) if *nonblocking => {
                        // `x <= @(e) v`: the value (and the target's indices) now; a thread of
                        // its own waits for the event and makes the update while this process
                        // goes on (each pending update an instance with its own copies)
                        let tv = self.alloc(lw);
                        let hi = self.prog.mem.len() as u32;
                        let mut frame = vec![(tv, hi - tv)];
                        let parent = self.code.pb.last().unwrap().proc;
                        let evict = self.emit(Instr::Evict { defs: Box::new([]) });
                        self.emit(Instr::Copy { d: tv, s: v, w: lw });
                        let lhs2 = self.capture_indices(lhs, sid, &mut frame)?;
                        let c = self.begin_proc(self.scopes[sid].name.clone(), ProcClass::Spawned);
                        self.prog.procs[c as usize].parent = parent;
                        self.timing(t, &Stmt::Null, sid)?;
                        self.store_value(&Lhs::Expr(&lhs2, sid), tv, lw, StoreMode::Nba)?;
                        self.emit(Instr::Halt);
                        self.end_proc();
                        let pd = &mut self.prog.procs[c as usize];
                        pd.frame.extend(frame);
                        pd.frame = crate::codegen::merge_ranges(std::mem::take(&mut pd.frame));
                        pd.capture = true;
                        self.code.pb.last_mut().unwrap().code[evict] = Instr::Evict { defs: Box::new([c]) };
                        self.emit(Instr::Fork { children: Box::new([c]), join: 3 });
                    }
                    Some(t) => {
                        // intra-assignment timing: evaluate, wait, assign
                        let tv = self.ptmp(lw);
                        self.emit(Instr::Copy { d: tv, s: v, w: lw });
                        self.timing(t, &Stmt::Null, sid)?;
                        let mode = if *nonblocking { StoreMode::Nba } else { StoreMode::Blocking };
                        self.store_value(&lv, tv, lw, mode)?;
                    }
                }
            }
            Stmt::If { cond, then_s, else_s, line } => {
                self.line = *line;
                let (c, cw) = self.truth(cond, sid)?;
                let jz = self.emit(Instr::Jz { c, w: cw, to: 0 });
                self.stmt(then_s, sid)?;
                if let Some(e) = else_s {
                    let j = self.emit(Instr::Jmp { to: 0 });
                    let h = self.here();
                    self.patch(jz, h);
                    self.stmt(e, sid)?;
                    let h = self.here();
                    self.patch(j, h);
                } else {
                    let h = self.here();
                    self.patch(jz, h);
                }
            }
            Stmt::Case { expr: Expr { kind: ExprKind::Type(t), .. }, arms, default, line, .. } => {
                // a case on a type (IEEE 1800-2017 6.23): the arm is chosen here
                self.line = *line;
                for (labels, body) in arms {
                    for l in labels {
                        let ExprKind::Type(lt) = &l.kind else { return self.err("a case item of a case on a type must be a type") };
                        if self.types_match(t, sid, lt, sid)? {
                            return self.stmt(body, sid);
                        }
                    }
                }
                if let Some(d) = default {
                    self.stmt(d, sid)?;
                }
            }
            Stmt::Case { kind, expr, arms, default, line } => {
                self.line = *line;
                let et = self.type_of(expr, sid)?;
                let mut real = et.is_real();
                let (mut w, mut s) = et.ws();
                for (labels, _) in arms {
                    for l in labels {
                        let lt = self.type_of(l, sid)?;
                        real |= lt.is_real();
                        let (lw, ls) = lt.ws();
                        w = w.max(lw);
                        s &= ls;
                    }
                }
                // IEEE 1364-2005 9.5: with a real expression or item all are compared as reals
                // (each converted with its own signedness)
                if real {
                    w = 64;
                }
                let ev = if real { self.rexpr(expr, sid)? } else { self.expr(expr, sid, w, s)? };
                let e = self.ptmp(w);
                self.emit(Instr::Copy { d: e, s: ev, w });
                let op = match kind {
                    CaseKind::Case => CmpOp::CaseEq,
                    CaseKind::CaseZ => CmpOp::ZEq,
                    CaseKind::CaseX => CmpOp::XEq,
                };
                let mut to_end = Vec::new();
                for (labels, body) in arms {
                    let mut to_body = Vec::new();
                    let mut next = None;
                    for (k, l) in labels.iter().enumerate() {
                        if let Some(n) = next.take() {
                            let h = self.here();
                            self.patch(n, h);
                        }
                        let t = self.tmp(1);
                        if real {
                            let lv = self.rexpr(l, sid)?;
                            self.emit(Instr::RCmp { op: CmpOp::Eq, d: t, a: e, b: lv });
                        } else {
                            let lv = self.expr(l, sid, w, s)?;
                            self.emit(Instr::Cmp { op, d: t, a: e, b: lv, w });
                        }
                        let jz = self.emit(Instr::Jz { c: t, w: 1, to: 0 });
                        if k + 1 < labels.len() {
                            to_body.push(self.emit(Instr::Jmp { to: 0 }));
                        }
                        next = Some(jz);
                    }
                    let h = self.here();
                    for j in to_body {
                        self.patch(j, h);
                    }
                    self.stmt(body, sid)?;
                    to_end.push(self.emit(Instr::Jmp { to: 0 }));
                    if let Some(n) = next {
                        let h = self.here();
                        self.patch(n, h);
                    }
                }
                if let Some(d) = default {
                    self.stmt(d, sid)?;
                }
                let h = self.here();
                for j in to_end {
                    self.patch(j, h);
                }
            }
            Stmt::For { init, cond, step, body, line } => {
                self.line = *line;
                self.stmt(init, sid)?;
                let top = self.here();
                let (c, cw) = self.truth(cond, sid)?;
                let jz = self.emit(Instr::Jz { c, w: cw, to: 0 });
                self.code.pb.last_mut().unwrap().loops.push((Vec::new(), Vec::new()));
                self.stmt(body, sid)?;
                let (brk, cont) = self.code.pb.last_mut().unwrap().loops.pop().unwrap();
                let h = self.here();
                for j in cont {
                    self.patch(j, h);
                }
                self.stmt(step, sid)?;
                self.emit(Instr::Jmp { to: top });
                let h = self.here();
                self.patch(jz, h);
                for j in brk {
                    self.patch(j, h);
                }
            }
            Stmt::While { cond, body, line } => {
                self.line = *line;
                let top = self.here();
                let (c, cw) = self.truth(cond, sid)?;
                let jz = self.emit(Instr::Jz { c, w: cw, to: 0 });
                self.loop_body(body, sid, top)?;
                self.emit(Instr::Jmp { to: top });
                let h = self.here();
                self.patch(jz, h);
                self.finish_loop(h);
            }
            Stmt::DoWhile { cond, body, line } => {
                self.line = *line;
                let top = self.here();
                self.code.pb.last_mut().unwrap().loops.push((Vec::new(), Vec::new()));
                self.stmt(body, sid)?;
                let ctop = self.here();
                let (c, cw) = self.truth(cond, sid)?;
                let jz = self.emit(Instr::Jz { c, w: cw, to: 0 });
                self.emit(Instr::Jmp { to: top });
                let h = self.here();
                self.patch(jz, h);
                let (brk, cont) = self.code.pb.last_mut().unwrap().loops.pop().unwrap();
                for j in cont {
                    self.patch(j, ctop);
                }
                for j in brk {
                    self.patch(j, h);
                }
            }
            Stmt::Repeat { count, body, line } => {
                self.line = *line;
                let (cv, cw, cs) = self.self_expr(count, sid)?;
                let cnt = self.ptmp(cw);
                self.emit(Instr::Copy { d: cnt, s: cv, w: cw });
                let zero = self.const_slot(&Const::zero(cw));
                let one = self.const_slot(&Const::from_i64(1, cw, false));
                let top = self.here();
                let t = self.tmp(1);
                self.emit(Instr::Cmp { op: if cs { CmpOp::GtS } else { CmpOp::Gt }, d: t, a: cnt, b: zero, w: cw });
                let jz = self.emit(Instr::Jz { c: t, w: 1, to: 0 });
                self.emit(Instr::Bin { op: rt::BinOp::Sub, d: cnt, a: cnt, b: one, w: cw });
                self.loop_body(body, sid, top)?;
                self.emit(Instr::Jmp { to: top });
                let h = self.here();
                self.patch(jz, h);
                self.finish_loop(h);
            }
            Stmt::Foreach { array, vars, body, line } => {
                self.line = *line;
                self.foreach(array, vars, body, *line, sid)?;
            }
            Stmt::Forever { body, line } => {
                self.line = *line;
                let top = self.here();
                self.loop_body(body, sid, top)?;
                self.emit(Instr::Jmp { to: top });
                let h = self.here();
                self.finish_loop(h);
            }
            Stmt::Timed { timing, body, line } => {
                self.line = *line;
                if let Timing::Cycle(n) = timing {
                    let st: &'a Stmt = Box::leak(Box::new(self.cycle_delay(n, body, sid)?));
                    return self.stmt(st, sid);
                }
                let star = self.timing(timing, body, sid)?;
                self.stmt(body, sid)?;
                if let Some(ctl) = star {
                    self.set_star_ctl(ctl, body, sid);
                }
            }
            Stmt::Wait { cond, body, line } => {
                self.line = *line;
                let top = self.here();
                let (c, cw) = self.truth(cond, sid)?;
                let jz = self.emit(Instr::Jz { c, w: cw, to: 0 });
                let jdone = self.emit(Instr::Jmp { to: 0 });
                let h = self.here();
                self.patch(jz, h);
                // (references of a shared subroutine: watched at the wait)
                let watch = self.unit_refs_in(cond, sid);
                let mut reads = self.reads_past_refs(cond, sid);
                if watch.is_empty() {
                    reads.clear();
                    self.reads_expr(cond, sid, &mut reads);
                }
                // a condition on objects: woken by every write of a property (it is evaluated
                // again)
                if !self.classes.list.is_empty() && crate::expr::may_read_objects(cond) {
                    reads.push((self.obj_sig(), NONE));
                }
                // (a reference to an element of an array no variable holds: element writes
                // wake it through the object signal)
                if !watch.is_empty() {
                    let o = self.obj_sig();
                    self.watchable(o);
                }
                let ctl = self.make_ctl(reads.into_iter().map(|(s, e)| (s, REdge::Any, e)).collect());
                self.prog.ctls[ctl as usize].level = true;
                for &r in &watch {
                    let r = self.sig(r).slot;
                    self.emit(Instr::WatchRef { r, ctl });
                }
                self.emit(Instr::Wait { ctl });
                self.emit(Instr::Jmp { to: top });
                let h = self.here();
                self.patch(jdone, h);
                self.stmt(body, sid)?;
            }
            Stmt::SysTask { name, args, line } => {
                self.line = *line;
                self.sys_task(name, args, sid)?;
            }
            Stmt::Foreign(f) => self.foreign_call(f, sid)?,
            // (a prototype checked as an uncalled subroutine: its calls go to its bodies,
            // `exported_call`)
            Stmt::Exported { .. } => {}
            Stmt::MethodCall { obj, name, args, line } => {
                self.line = *line;
                if self.mode_method(obj, name, args, sid)?.is_some() {
                    return Ok(());
                }
                // a static property through a handle (`h.sp.m()`)
                if let Some((n, _)) = self.static_via_handle(obj, sid, true) {
                    let st = Stmt::MethodCall { obj: n, name: name.clone(), args: args.clone(), line: *line };
                    return self.stmt(&st, sid);
                }
                if self.sigs.has_dyn && self.dyn_method_task(obj, name, args, sid)? {
                    return Ok(());
                }
                self.method_call(obj, name, args, sid)?;
            }
            Stmt::StaticCall { class, name, args, line } => {
                self.line = *line;
                self.static_call(class, name, args, sid)?;
            }
            Stmt::TaskCall { name, args, line } => {
                self.line = *line;
                if self.sigs.has_dyn && self.dyn_task(name, args, sid)? {
                    return Ok(());
                }
                if self.code.str_ids.is_empty() || !self.str_task(name, args, sid)? {
                    self.call(name, args, sid, true)?;
                }
            }
            Stmt::Force { lhs, rhs, line } => {
                // force / procedural assign: a spawned process keeps the target at the value of
                // the expression (re-applied whenever the expression or the target changes)
                // until release / deassign stops it
                self.line = *line;
                let auto = match self.automatic_in(lhs, sid, true) {
                    Some(n) => Some(n),
                    None => rhs.as_ref().and_then(|r| self.automatic_in(r, sid, false)),
                };
                if let Some(n) = auto {
                    return self.err(format!("automatic variable '{n}' in a procedural continuous assignment (assign, deassign, force, release)"));
                }
                self.check_const_selects(lhs, sid)?;
                let mut bases = Vec::new();
                self.lvalue_bases(lhs, sid, &mut bases);
                let key = format!("$force:{:?}:{:?}", bases, lhs);
                for &b in &bases {
                    self.prog.signals[b as usize].forced = true;
                }
                let stop = self.disable_target(vec![key.clone()]);
                self.emit(Instr::Disable { target: stop });
                if rhs.is_none() {
                    // the bits are no longer forced; a net takes its drivers' value again
                    let mut ts = Vec::new();
                    self.targets(lhs, sid, &mut ts)?;
                    for (t, _) in ts.into_iter() {
                        if let Some(t) = t {
                            self.emit(Instr::Unforce { t });
                        }
                    }
                    for &b in &bases {
                        if self.sig(b).kind == SigKind::Wire {
                            self.emit(Instr::Kick { sig: b });
                        }
                    }
                }
                if let Some(rhs) = rhs {
                    // the forced value applies at once ...
                    let lt = self.type_of(lhs, sid)?;
                    let lw = lt.width();
                    let tl = self.target_layout(lhs, sid);
                    let v = self.value_for(rhs, sid, lw, lt, tl.as_ref())?;
                    self.store_value(&Lhs::Expr(lhs, sid), v, lw, StoreMode::Force)?;
                    let parent = self.code.pb.last().unwrap().proc;
                    let name = self.scopes[sid].name.clone();
                    let c = self.begin_proc(name, ProcClass::Spawned);
                    self.prog.procs[c as usize].parent = parent;
                    let reg = self.open_block(key);
                    if let Some(r) = reg {
                        self.code.block_reg[r].1.children.push(c);
                    }
                    let top = self.here();
                    // ... and is kept up to date by the spawned process
                    let tl = self.target_layout(lhs, sid);
                    let v = self.value_for(rhs, sid, lw, lt, tl.as_ref())?;
                    self.store_value(&Lhs::Expr(lhs, sid), v, lw, StoreMode::Reforce)?;
                    let mut reads = Vec::new();
                    self.reads_expr(rhs, sid, &mut reads);
                    self.reads_lvalue(lhs, sid, &mut reads);
                    reads.extend(bases.iter().map(|&b| (b, NONE)));
                    let ctl = self.make_ctl(reads.into_iter().map(|(s, e)| (s, REdge::Any, e)).collect());
                    self.emit(Instr::Wait { ctl });
                    self.emit(Instr::Jmp { to: top });
                    self.close_block(reg);
                    self.end_proc();
                    self.emit(Instr::Fork { children: vec![c].into_boxed_slice(), join: 2 });
                }
            }
            Stmt::Disable { name, line } => {
                self.line = *line;
                if name == "fork" {
                    // SystemVerilog `disable fork`: the branches this process started
                    self.emit(Instr::Disable { target: NONE });
                } else {
                    // resolved after code generation: the block may be in another process
                    let mut cands = Vec::new();
                    let mut sc = Some(sid);
                    while let Some(x) = sc {
                        cands.push(format!("{}.{}", self.scopes[x].name, name));
                        sc = self.scopes[x].parent;
                    }
                    // in constant evaluation: an enclosing named block of the evaluated code
                    if let Some(k) = self.code.const_blocks.iter().rposition(|(p, _)| cands.contains(p)) {
                        let j = self.emit(Instr::Jmp { to: 0 });
                        self.code.const_blocks[k].1.push(j);
                        return Ok(());
                    }
                    cands.extend(self.hier.tops.keys().map(|t| format!("{t}.{}", name.split_once('.').map(|x| x.1).unwrap_or(""))));
                    let target = self.disable_target(cands);
                    self.emit(Instr::Disable { target });
                }
            }
            Stmt::Trigger { target: e, nonblocking, line } => {
                self.line = *line;
                let name = ferrooxide_front::dump::expr(e);
                // an event property (IEEE 1800-2017 15.5.5): its event object
                if let Some(h) = self.event_handle(e, sid)? {
                    if *nonblocking {
                        return self.err(format!("a nonblocking trigger of event '{name}' (not declared in a module) is not supported"));
                    }
                    self.emit(Instr::Ev { op: rt::EvOp::Trigger, d: NONE, a: h });
                    return Ok(());
                }
                let sig = match &e.kind {
                    ExprKind::Ident(_) | ExprKind::Hier(_) => self.resolve_base(e, sid)?,
                    _ => None,
                };
                let Some(expr::Base::Sig(s)) = sig else {
                    return self.err(format!("'{name}' is not an event"));
                };
                // a hidden companion of a module-level event (`e$trig`, `e$nba`)
                let companion = |me: &Self, suffix: &str| -> (Expr, Option<Sym>) {
                    let mut te = e.clone();
                    match &mut te.kind {
                        ExprKind::Ident(n) => *n = format!("{n}{suffix}"),
                        ExprKind::Hier(p) => {
                            let l = p.last_mut().unwrap();
                            *l = format!("{l}{suffix}");
                        }
                        _ => {}
                    }
                    let sym = match &te.kind {
                        ExprKind::Ident(n) => me.lookup(n, sid),
                        ExprKind::Hier(p) => me.lookup_hier(p, sid),
                        _ => None,
                    };
                    (te, sym)
                };
                // `->> e` (IEEE 1800-2017 15.5.1): a toggle of `e$nba` in the NBA region,
                // on which a process (made once per event) triggers e
                if *nonblocking {
                    let (ne, Some(Sym::Sig(nb))) = companion(self, "$nba") else {
                        return self.err(format!("a nonblocking trigger of event '{name}' (not declared in a module) is not supported"));
                    };
                    if self.sigs.nba_events.insert(s) {
                        self.begin_proc(format!("{}$nba", self.sig(s).name), ProcClass::Normal);
                        let trig = Stmt::Trigger { target: e.clone(), nonblocking: false, line: *line };
                        let wait = Stmt::Timed { timing: Timing::Event(EventCtl::List(vec![(Edge::Any, ne)])), body: Box::new(trig), line: *line };
                        let r = self.stmt(&Stmt::Forever { body: Box::new(wait), line: *line }, sid);
                        self.end_proc();
                        r?;
                    }
                    let slot = self.sig(nb).slot;
                    let t = self.tmp(1);
                    self.emit(Instr::Un { op: rt::UnOp::Not, d: t, s: slot, w: 1 });
                    self.emit(Instr::Store { t: Target::Whole { sig: nb }, s: t, mode: StoreMode::Nba });
                    return Ok(());
                }
                // the trigger time, for `.triggered` (before the waiters wake)
                // (only module-level events have one)
                let (_, hidden) = companion(self, "$trig");
                if let Some(Sym::Sig(ht)) = hidden {
                    let d = self.tmp(64);
                    self.emit(Instr::SysF { f: rt::SysFn::Time(0), d });
                    self.emit(Instr::Store { t: Target::Whole { sig: ht }, s: d, mode: StoreMode::Blocking });
                }
                // a trigger toggles the event variable: every waiter sees a change
                let slot = self.sig(s).slot;
                let t = self.tmp(1);
                self.emit(Instr::Un { op: rt::UnOp::Not, d: t, s: slot, w: 1 });
                self.emit(Instr::Store { t: Target::Whole { sig: s }, s: t, mode: StoreMode::Blocking });
            }
            Stmt::Return { value, line } => {
                self.line = *line;
                let Some((ret, _)) = self.code.pb.last().unwrap().rets.last().cloned() else {
                    return self.err("return outside of a function or task");
                };
                if value.is_some() && ret.is_none() {
                    return self.err("a task or void function cannot return a value");
                }
                let arr = ret.is_some_and(|r| self.sig(r).depth > 0);
                if let (Some(v), Some(r), true) = (value, ret, arr) {
                    // an unpacked array result: assigned element by element
                    self.scopes[sid].syms.insert("$ret".into(), Sym::Sig(r));
                    let st = Stmt::Assign { lhs: ExprKind::Ident("$ret".into()).into(), rhs: v.clone(), nonblocking: false, timing: None, line: *line };
                    self.stmt(&st, sid)?;
                } else if let (Some(v), Some(r)) = (value, ret) {
                    if let Some(&id) = self.enums.sigs.get(&r) {
                        self.check_enum(id, v, sid)?;
                    }
                    let w = self.sig(r).width;
                    let real = self.sig_type(r);
                    let l = self.layout(r);
                    let val = self.value_for(v, sid, w, real, l.as_deref())?;
                    self.emit(Instr::Store { t: Target::Whole { sig: r }, s: val, mode: StoreMode::Blocking });
                }
                let j = self.emit(Instr::Jmp { to: 0 });
                self.code.pb.last_mut().unwrap().rets.last_mut().unwrap().1.push(j);
            }
            Stmt::Discard { e, line } => {
                self.line = *line;
                if self.sigs.has_dyn && self.arr_order_with(e, sid)? {
                    return Ok(());
                }
                self.self_expr(e, sid)?;
            }
            Stmt::NoMatch { case, line } => {
                self.line = *line;
                let what = if *case {
                    "value is unhandled for priority or unique case statement"
                } else {
                    "no condition is true in a priority or unique if statement"
                };
                let msg = format!("WARNING: {}: {what}\n         Time: %0d  Scope: %m", self.loc());
                let a = [Some(ExprKind::Str(msg).into()), Some(ExprKind::SysCall("$__ticks".into(), Vec::new()).into())];
                let args = self.fmt_args(&a, sid)?;
                let texp = self.texp(sid);
                let scope = self.scopes[sid].name.clone();
                self.emit(Instr::Sys(Box::new(SysTask::Display { nl: true, args, scope, fd: None, texp, radix: 'd' })));
            }
            Stmt::Deferred { final_, cover, cond, pass, fail, line } => {
                self.line = *line;
                self.deferred(*final_, *cover, cond, pass, fail, sid)?;
            }
            Stmt::WaitFork { line } => {
                self.line = *line;
                self.emit(Instr::WaitFork);
            }
            Stmt::Break { line } | Stmt::Continue { line } => {
                self.line = *line;
                let is_break = matches!(st, Stmt::Break { .. });
                let j = self.emit(Instr::Jmp { to: 0 });
                match self.code.pb.last_mut().unwrap().loops.last_mut() {
                    Some(l) => {
                        if is_break {
                            l.0.push(j)
                        } else {
                            l.1.push(j)
                        }
                    }
                    None => return self.err("break/continue outside of a loop"),
                }
            }
        }
        Ok(())
    }

    /// Compile a loop body; its `continue`s jump to `cont_target`.
    fn loop_body(&mut self, body: &Stmt, sid: usize, cont_target: u32) -> R<()> {
        self.code.pb.last_mut().unwrap().loops.push((Vec::new(), Vec::new()));
        self.stmt(body, sid)?;
        let cont = std::mem::take(&mut self.code.pb.last_mut().unwrap().loops.last_mut().unwrap().1);
        for j in cont {
            self.patch(j, cont_target);
        }
        Ok(())
    }

    /// Close a loop: its `break`s jump to `end`.
    fn finish_loop(&mut self, end: u32) {
        let (brk, _) = self.code.pb.last_mut().unwrap().loops.pop().unwrap();
        for j in brk {
            self.patch(j, end);
        }
    }

    /// `obj.p[i] = v`, `obj.p[a:b] = v` of a vector property (or of an element of an array
    /// property, `obj.a[k][i] = v`): through a hidden variable with its value (nothing runs
    /// in between that could see it). False if `lhs` is no such select.
    fn prop_part_assign(&mut self, lhs: &Expr, rhs: &Expr, sid: usize, line: Loc) -> R<bool> {
        // the property, or the element of an array property, the selects are of
        let mut base = lhs;
        let mut elem = false;
        loop {
            if !std::ptr::eq(base, lhs) && self.prop_elem(base, sid)?.is_some() {
                elem = true;
                break;
            }
            match &base.kind {
                ExprKind::Index(a, _) | ExprKind::Range(a, ..) | ExprKind::IndexedRange(a, ..) => base = a,
                _ => break,
            }
        }
        let mut root = base;
        while let ExprKind::Index(a, _) = &root.kind {
            root = a;
        }
        let ExprKind::Member(b, m) = &root.kind else { return Ok(false) };
        if std::ptr::eq(base, lhs) {
            return Ok(false);
        }
        let Some(c) = self.handle_class(b, sid)? else { return Ok(false) };
        let p = self.prop(c, m)?;
        let Type::Vec { w, signed } = p.ty else { return Ok(false) };
        if p.dims.is_empty() == elem || p.layout.as_ref().is_some_and(|l| l.fields.is_some()) {
            return Ok(false);
        }
        // (the hidden variable has the property's range: the selects map as on it)
        let (msb, lsb) = self.prop_range(c, m)?.unwrap_or((w as i64 - 1, 0));
        if (msb - lsb).unsigned_abs() + 1 != w as u64 {
            return Ok(false);
        }
        let name = self.prop_part_var(base, &p, w, signed, (msb, lsb), sid)?;
        let st = Stmt::Assign { lhs: part_swap(lhs, base, &name), rhs: rhs.clone(), nonblocking: false, timing: None, line };
        self.stmt(&st, sid)?;
        self.prop_assign(base, &ExprKind::Ident(name).into(), sid)
    }

    /// A hidden variable of range `msb:lsb` holding the value of `base` (a property or an
    /// element of one, `p`), for selects of it: its name.
    fn prop_part_var(&mut self, base: &Expr, p: &crate::class::Prop, w: u32, signed: bool, (msb, lsb): (i64, i64), sid: usize) -> R<String> {
        let key = base as *const Expr;
        let t = match self.code.part_vars.get(&key) {
            Some(&t) => t,
            None => {
                let t = self.new_signal(format!("$part{}", self.code.part_vars.len()), w, signed, 0, msb, lsb, 0, SigKind::Reg);
                self.prog.names.pop();
                if let Some(l) = p.layout.as_deref().filter(|l| l.dims.len() > 1) {
                    self.set_layout(t, "$part", Some(l.clone()), sid)?;
                }
                self.code.part_vars.insert(key, t);
                t
            }
        };
        let name = format!("$part{t}");
        self.scopes[sid].syms.insert(name.clone(), Sym::Sig(t));
        let v = self.expr(base, sid, w, signed)?;
        self.emit(Instr::Store { t: Target::Whole { sig: t }, s: v, mode: StoreMode::Blocking });
        Ok(name)
    }

    /// A select of an element of an array property whose elements have a declared range
    /// other than `[w-1:0]` (`obj.a[k][8]` of `bit [8:1] a[2]`): the select of a hidden
    /// variable of that range holding the element. None for any other expression.
    pub(crate) fn prop_elem_select(&mut self, e: &Expr, sid: usize) -> R<Option<Expr>> {
        let mut base = match &e.kind {
            ExprKind::Index(a, _) | ExprKind::Range(a, ..) | ExprKind::IndexedRange(a, ..) => &**a,
            _ => return Ok(None),
        };
        loop {
            if let Some((_, p, _)) = self.prop_elem(base, sid)? {
                let Type::Vec { w, signed } = p.ty else { return Ok(None) };
                let mut root = base;
                while let ExprKind::Index(a, _) = &root.kind {
                    root = a;
                }
                let ExprKind::Member(b, m) = &root.kind else { return Ok(None) };
                let Some(c) = self.handle_class(b, sid)? else { return Ok(None) };
                let Some(r) = self.prop_range(c, m)?.filter(|&r| r != (w as i64 - 1, 0)) else { return Ok(None) };
                let name = self.prop_part_var(base, &p, w, signed, r, sid)?;
                return Ok(Some(part_swap(e, base, &name)));
            }
            match &base.kind {
                ExprKind::Index(a, _) | ExprKind::Range(a, ..) | ExprKind::IndexedRange(a, ..) => base = a,
                _ => return Ok(None),
            }
        }
    }

    /// The first format in string `s` (`%`, flags, width, then a letter) whose letter is no
    /// format letter: the text after the `%`.
    fn unknown_format(s: &str) -> Option<String> {
        let c: Vec<char> = s.chars().collect();
        let mut k = 0;
        while k < c.len() {
            if c[k] != '%' {
                k += 1;
                continue;
            }
            let st = k + 1;
            k = st;
            while k < c.len() && (c[k] == '-' || c[k] == '.' || c[k].is_ascii_digit()) {
                k += 1;
            }
            if k < c.len() && !rt::fmt::is_format_letter(c[k]) {
                return Some(c[st..=k].iter().collect());
            }
            k += 1;
        }
        None
    }

    /// The arguments of a formatting system task.
    pub(crate) fn fmt_args(&mut self, args: &[Option<Expr>], sid: usize) -> R<Vec<FmtArg>> {
        let mut v = Vec::new();
        for a in args {
            // an array: printed as an assignment pattern
            if let (Some(e), true) = (a, self.sigs.has_dyn) {
                if let Some(f) = self.fmt_aggregate(e, sid)? {
                    v.push(f);
                    continue;
                }
            }
            v.push(match a {
                None => FmtArg::Empty,
                Some(Expr { kind: ExprKind::Str(s), .. }) => {
                    if let Some(bad) = Self::unknown_format(s) {
                        self.warn(format!("'%{bad}' is no format (IEEE 1800-2017 21.2.1.2): printed as written"));
                    }
                    FmtArg::Lit(s.clone())
                }
                Some(e) if self.type_of(e, sid)?.is_str() => FmtArg::SVar { s: self.str_expr(e, sid)? },
                Some(e) if self.type_of(e, sid)?.is_real() => {
                    let fixed = matches!(&e.kind, ExprKind::SysCall(n, a) if n == "$realtime" && a.is_empty())
                        .then(|| (self.scopes[sid].tunit - self.scopes[sid].tprec).clamp(0, 18) as u8);
                    FmtArg::Real { s: self.rexpr(e, sid)?, fixed }
                }
                Some(e) => {
                    let (s, w, signed) = self.self_expr(e, sid)?;
                    FmtArg::Val { s, w, signed }
                }
            });
        }
        Ok(v)
    }

    /// The target of a procedural assignment is a variable (IEEE 1800-2017 10.4, table
    /// 10-1), never a net; it is noted for the check against continuous assignments.
    fn check_proc_target(&mut self, lhs: &Expr, sid: usize) -> R<()> {
        if self.code.pb.last().is_none_or(|p| p.proc == NONE) {
            return Ok(()); // a constant function call
        }
        let mut b = lhs;
        while let ExprKind::Member(a, _) | ExprKind::Index(a, _) | ExprKind::Range(a, ..) | ExprKind::IndexedRange(a, ..) = &b.kind {
            b = a;
        }
        let sym = match &b.kind {
            ExprKind::Concat(v) => return v.iter().try_for_each(|x| self.check_proc_target(x, sid)),
            ExprKind::Ident(n) => self.lookup(n, sid),
            ExprKind::Hier(p) => self.lookup_hier(p, sid),
            _ => None,
        };
        if let Some(Sym::Sig(s)) = sym {
            self.check_konst(s)?;
            if self.sigs.const_arrays.contains(&s) {
                let n = self.sig(s).name.rsplit('.').next().unwrap_or_default().to_string();
                return self.err(format!("assignment to parameter '{n}'"));
            }
            if self.sig(s).kind == SigKind::Wire {
                let n = self.sig(s).name.rsplit('.').next().unwrap_or_default().to_string();
                return self.err(format!("procedural assignment to net '{n}' (only variables take procedural assignments)"));
            }
            let c = self.canon(s);
            self.code.proc_writes.insert(c);
        }
        Ok(())
    }

    /// An assignment or increment inside `e`, outside procedural code (a continuous
    /// assignment, a port connection): an error (IEEE 1800-2017 11.3.6).
    pub(crate) fn check_no_assign_expr(&self, e: &Expr) -> R<()> {
        fn has(e: &mut Expr) -> bool {
            if matches!(e.kind, ExprKind::AssignExpr { .. } | ExprKind::IncDec { .. }) {
                return true;
            }
            let mut found = false;
            e.for_each_child_mut(&mut |c| found |= has(c));
            found
        }
        if has(&mut e.clone()) {
            return self.err("an assignment or increment in an expression is allowed only in procedural code");
        }
        Ok(())
    }

    /// A write of signal `s` outside its initializer: an error for a `const` variable.
    pub(crate) fn check_konst(&self, s: u32) -> R<()> {
        if self.code.init_write || !self.sigs.konst.contains(&s) {
            return Ok(());
        }
        let n = self.sig(s).name.rsplit('.').next().unwrap_or_default().to_string();
        self.err(format!("assignment to const variable '{n}'"))
    }

    /// The `const` variables and interconnect nets among the targets of a continuous
    /// assignment are an error.
    pub(crate) fn check_const_var(&self, lhs: &Expr, sid: usize) -> R<()> {
        let mut v = Vec::new();
        self.lvalue_bases(lhs, sid, &mut v);
        // (by its own name: a port connected to it is another name for it)
        let mut b = lhs;
        while let ExprKind::Index(a, _) | ExprKind::Range(a, ..) | ExprKind::IndexedRange(a, ..) = &b.kind {
            b = a;
        }
        let parts: Vec<&Expr> = match &b.kind {
            ExprKind::Concat(xs) => xs.iter().collect(),
            _ => vec![b],
        };
        for x in parts {
            if let (Some(s), ExprKind::Ident(n)) = (self.interconnect_of(x, sid), &x.kind) {
                if self.sig(s).name == format!("{}.{n}", self.scopes[sid].name) {
                    return self.err(format!("interconnect net '{n}' in a continuous assignment (only port connections may use it)"));
                }
            }
        }
        v.into_iter().try_for_each(|s| self.check_konst(s))
    }

    /// The name of an automatic variable `e` writes (`lvalue`) or reads, if any.
    fn automatic_in(&self, e: &Expr, sid: usize, lvalue: bool) -> Option<String> {
        if self.sigs.automatic.is_empty() {
            return None;
        }
        let mut member = false;
        let mut v = Vec::new();
        if lvalue {
            // (through members and selects: `s.x[1] <= v` writes `s`)
            let mut b = e;
            while let ExprKind::Member(a, _) | ExprKind::Index(a, _) | ExprKind::Range(a, ..) | ExprKind::IndexedRange(a, ..) = &b.kind {
                member |= matches!(&b.kind, ExprKind::Member(..));
                b = a;
            }
            if let ExprKind::Concat(_) = &b.kind {
                self.lvalue_bases(b, sid, &mut v);
            } else {
                match &b.kind {
                    ExprKind::Ident(n) => {
                        if let Some(Sym::Sig(s)) = self.lookup(n, sid) {
                            v.push(s);
                        }
                    }
                    ExprKind::Hier(p) => {
                        if let Some(Sym::Sig(s)) = self.lookup_hier(p, sid) {
                            v.push(s);
                        }
                    }
                    _ => {}
                }
            }
        } else {
            let mut r = Vec::new();
            self.reads_expr(e, sid, &mut r);
            v = r.into_iter().map(|x| x.0).collect();
        }
        // (a property through an automatic handle is in the object, not in the variable)
        let s = v.into_iter().find(|&s| self.sigs.automatic.contains(&s) && !(member && matches!(self.sig_type(s), Type::Class(_))))?;
        // (a reference of a shared subroutine: the formal's name)
        let n = self.sig(s).name.rsplit('.').next().unwrap_or_default();
        Some(n.strip_prefix("$refu:").unwrap_or(n).to_string())
    }

    /// Compile a system task call.
    pub(crate) fn sys_task(&mut self, name: &str, args: &[Option<Expr>], sid: usize) -> R<()> {
        let scope = self.scopes[sid].name.clone();
        // (these read their arguments later, when the variables may be gone)
        if matches!(name, "$monitor" | "$strobe" | "$fstrobe" | "$fmonitor") || name.strip_suffix(['b', 'h', 'o']).is_some_and(|b| matches!(b, "$monitor" | "$strobe" | "$fstrobe" | "$fmonitor")) {
            for a in args.iter().flatten() {
                if let Some(n) = self.automatic_in(a, sid, false) {
                    return self.err(format!("automatic variable '{n}' as an argument of {name}"));
                }
            }
        }
        let sys = |t: SysTask| Instr::Sys(Box::new(t));
        // $fdisplayb, $strobeh, $monitoro, ...: the default radix of unformatted arguments
        let (name, radix) = match name.strip_suffix(['b', 'h', 'o']) {
            Some(base)
                if matches!(
                    base,
                    "$display" | "$write" | "$fdisplay" | "$fwrite" | "$strobe" | "$fstrobe" | "$monitor" | "$fmonitor" | "$swrite"
                ) =>
            {
                (base, name.chars().last().unwrap())
            }
            _ => (name, 'd'),
        };
        match name {
            "$display" | "$write" => {
                let args = self.fmt_args(args, sid)?;
                let nl = name.starts_with("$display");
                let texp = self.texp(sid);
                self.emit(sys(SysTask::Display { nl, args, scope, fd: None, texp, radix }));
            }
            "$error" | "$warning" | "$info" | "$fatal" => {
                let mut a = args;
                if name == "$fatal" && !a.is_empty() && !matches!(a[0], Some(Expr { kind: ExprKind::Str(_), .. })) {
                    a = &a[1..];
                }
                let prefix = match name {
                    "$error" => "ERROR: ",
                    "$warning" => "WARNING: ",
                    "$info" => "INFO: ",
                    _ => "FATAL: ",
                };
                // `ERROR: file:line: message` and the time and scope below it
                let mut v = vec![Some(ExprKind::Str(format!("{prefix}{}: ", self.loc()).replace('%', "%%")).into())];
                v.extend(a.iter().cloned());
                let pad = " ".repeat(prefix.len());
                v.push(Some(ExprKind::Str(format!("\n{pad}Time: %0d  Scope: %m")).into()));
                v.push(Some(ExprKind::SysCall("$__ticks".into(), Vec::new()).into()));
                let args = self.fmt_args(&v, sid)?;
                let texp = self.texp(sid);
                self.emit(sys(SysTask::Display { nl: true, args, scope, fd: None, texp, radix: 'd' }));
                if name == "$fatal" {
                    self.emit(sys(SysTask::Finish { loc: String::new(), stop: false, fatal: true }));
                }
            }
            "$cast" => {
                let a: Vec<Expr> = args.iter().map(|x| x.clone().unwrap_or_else(|| ExprKind::Null.into())).collect();
                let ok = self.dyn_cast(&a, sid)?;
                // (as a task, a failed cast is a run-time error)
                let fail = self.emit(Instr::Jz { c: ok, w: 1, to: 0 });
                let skip = self.emit(Instr::Jmp { to: 0 });
                let h = self.here();
                self.patch(fail, h);
                let msg = format!("ERROR: {}: $cast failed\n       Time: %0d  Scope: %m", self.loc().replace('%', "%%"));
                let a = [Some(ExprKind::Str(msg).into()), Some(ExprKind::SysCall("$__ticks".into(), Vec::new()).into())];
                let args = self.fmt_args(&a, sid)?;
                let texp = self.texp(sid);
                self.emit(sys(SysTask::Display { nl: true, args, scope, fd: None, texp, radix: 'd' }));
                let h = self.here();
                self.patch(skip, h);
            }
            "$fdisplay" | "$fwrite" => {
                let Some(Some(fd)) = args.first() else { return self.err(format!("{name} needs a file descriptor")) };
                let (fs, fw, _) = self.self_expr(fd, sid)?;
                let args = self.fmt_args(&args[1..], sid)?;
                let texp = self.texp(sid);
                self.emit(sys(SysTask::Display { nl: name == "$fdisplay", args, scope, fd: Some((fs, fw)), texp, radix }));
            }
            "$fclose" => {
                if let Some(Some(fd)) = args.first() {
                    let (fs, _, _) = self.self_expr(fd, sid)?;
                    let loc = self.loc().to_string();
                    self.emit(sys(SysTask::FClose { s: fs, loc }));
                }
            }
            "$monitor" | "$strobe" | "$fstrobe" => {
                let is_mon = name == "$monitor";
                let class = ProcClass::Postponed;
                let p = self.begin_proc(scope.clone(), class);
                let top = self.here();
                // `$fstrobe(fd, ...)`: the descriptor too is read at the end of the time step
                let (fd, args) = if name == "$fstrobe" {
                    let Some((Some(fd), rest)) = args.split_first() else { return self.err("$fstrobe needs a file descriptor") };
                    let (fs, fw, _) = self.self_expr(fd, sid)?;
                    (Some((fs, fw)), rest)
                } else {
                    (None, args)
                };
                let fargs = self.fmt_args(args, sid)?;
                if is_mon {
                    let texp = self.texp(sid);
                    self.emit(sys(SysTask::MonitorPrint { proc: p, args: fargs, scope: scope.clone(), texp, radix }));
                    // IEEE 1364-2005 17.1.3: a change of an argument's value prints (not of
                    // $time, $stime, $realtime): a select or an expression is followed by a
                    // hidden signal, so a change of other bits of its signals does not print
                    let mut trig = Vec::new();
                    for e in args.iter().flatten() {
                        match &e.kind {
                            ExprKind::Str(_) => {}
                            ExprKind::SysCall(n, v) if v.is_empty() && matches!(n.as_str(), "$time" | "$stime" | "$realtime") => {}
                            ExprKind::Ident(_) | ExprKind::Hier(_) => {
                                let mut reads = Vec::new();
                                self.reads_expr(e, sid, &mut reads);
                                trig.extend(reads.into_iter().map(|(s, x)| (s, REdge::Any, x)));
                            }
                            _ => {
                                let t = self.type_of(e, sid)?;
                                // (calls must not run in another process: as before, the reads)
                                if !matches!(t, types::Type::Vec { .. }) || crate::expr::has_call(e) {
                                    let mut reads = Vec::new();
                                    self.reads_expr(e, sid, &mut reads);
                                    trig.extend(reads.into_iter().map(|(s, x)| (s, REdge::Any, x)));
                                } else {
                                    let h = self.event_signal(e, sid)?;
                                    trig.push((h, REdge::Any, NONE));
                                }
                            }
                        }
                    }
                    let ctl = self.make_ctl(trig);
                    self.emit(Instr::Wait { ctl });
                    self.emit(Instr::Jmp { to: top });
                } else {
                    let texp = self.texp(sid);
                    self.emit(sys(SysTask::Display { nl: true, args: fargs, scope: scope.clone(), fd, texp, radix }));
                    self.emit(Instr::Halt);
                }
                self.end_proc();
                if is_mon {
                    self.emit(sys(SysTask::Monitor { proc: p }));
                } else {
                    self.emit(sys(SysTask::Strobe { proc: p }));
                }
            }
            "$sformat" | "$swrite" => {
                let Some(Some(var)) = args.first() else {
                    return self.err(format!("{name} needs a variable"));
                };
                let ty = self.type_of(var, sid)?;
                let vw = ty.width();
                let fargs = self.fmt_args(&args[1..], sid)?;
                let d = self.tmp(vw);
                let texp = self.texp(sid);
                let radix = if name == "$swrite" { radix } else { 'd' };
                // (w 0: the handle of a string, for a string variable)
                let w = if ty.is_str() { 0 } else { vw };
                let nul_warn = format!("{}: {name}", self.loc());
                self.emit(sys(SysTask::SFormat { d, w, args: fargs, scope, texp, radix, nul_warn }));
                self.store_value(&Lhs::Expr(var, sid), d, vw, StoreMode::Blocking)?;
            }
            "$timeformat" => {
                let f = if args.is_empty() {
                    None
                } else {
                    let int = |c: &mut Self, i: usize, d: i64| -> R<i64> {
                        match args.get(i) {
                            Some(Some(e)) => c.const_int(e, sid),
                            _ => Ok(d),
                        }
                    };
                    let units = int(self, 0, self.gprec as i64)? as i32;
                    let prec = int(self, 1, 0)?.max(0) as usize;
                    let suffix = match args.get(2).map(|a| a.as_ref().map(|a| &a.kind)) {
                        Some(Some(ExprKind::Str(s))) => s.clone(),
                        Some(Some(_)) => return self.err("$timeformat: the suffix must be a string literal"),
                        _ => String::new(),
                    };
                    let width = int(self, 3, 20)?.max(0) as usize;
                    Some(rt::fmt::TimeFormat { units, prec, suffix, width })
                };
                self.emit(sys(SysTask::TimeFormat(f)));
            }
            "$printtimescale" => {
                // resolved now: the unit and precision of the module the named object is in;
                // the name is printed as given (bit selects of vectors as [i:i])
                let (target, item) = match args.first() {
                    Some(Some(e)) => {
                        let (base, sel) = match &e.kind {
                            ExprKind::Index(b, i) => (&**b, Some(&**i)),
                            _ => (e, None),
                        };
                        let parts: Vec<String> = match &base.kind {
                            ExprKind::Ident(n) => vec![n.clone()],
                            ExprKind::Hier(p) => p.clone(),
                            _ => return self.err("$printtimescale needs a scope name"),
                        };
                        // the longest prefix that names a scope
                        let mut t = None;
                        for k in (0..=parts.len()).rev() {
                            if let Some(x) = self.hier_scope(&parts[..k], sid) {
                                t = Some((x, k));
                                break;
                            }
                        }
                        let Some((t, k)) = t else {
                            return self.err(format!("$printtimescale: unknown scope '{}'", parts.join(".")));
                        };
                        let mut name = self.scopes[t].name.clone();
                        for p in &parts[k..] {
                            name = format!("{name}.{p}");
                        }
                        if let Some(i) = sel {
                            let iv = self.const_value(i, sid).unwrap_or(0);
                            let is_array = matches!(self.resolve_base(base, sid), Ok(Some(expr::Base::Sig(s))) if self.sig(s).depth > 0);
                            name = if is_array { format!("{name}[{iv}]") } else { format!("{name}[{iv}:{iv}]") };
                        }
                        (t, Some(name))
                    }
                    _ => {
                        // the enclosing module instance
                        (self.instance_scope(sid), None)
                    }
                };
                let unit = |e: i32| -> String {
                    let base = ["s", "ms", "us", "ns", "ps", "fs"][(-e.div_euclid(3)).clamp(0, 5) as usize];
                    format!("{}{base}", ["1", "10", "100"][e.rem_euclid(3) as usize])
                };
                let sc = &self.scopes[target];
                let pkg = self.is_pkg_scope(target);
                let name = item.unwrap_or_else(|| if pkg { format!("{}::", sc.name) } else { sc.name.clone() });
                let msg = format!("Time scale of ({name}) is {} / {}", unit(sc.tunit), unit(sc.tprec));
                self.emit(sys(SysTask::Display {
                    nl: true,
                    args: vec![rt::FmtArg::Lit(msg.replace('%', "%%"))],
                    scope,
                    fd: None,
                    texp: 0,
                    radix: 'd',
                }));
            }
            "$monitoron" => {
                self.emit(sys(SysTask::MonitorOn(true)));
            }
            "$monitoroff" => {
                self.emit(sys(SysTask::MonitorOn(false)));
            }
            // the `std::process` class (std.sv): end a process, wait for its end, suspend and
            // resume it
            "$__process_kill" | "$__process_await" | "$__process_suspend" | "$__process_resume" => {
                let Some(Some(id)) = args.first() else { return self.err(format!("{name} needs a process")) };
                let a = self.expr(id, sid, 64, false)?;
                let op = match name {
                    "$__process_kill" => rt::ProcOp::Kill,
                    "$__process_await" => rt::ProcOp::Await,
                    "$__process_suspend" => rt::ProcOp::Suspend,
                    _ => rt::ProcOp::Resume,
                };
                self.emit(Instr::Proc { op, d: NONE, a });
            }
            // a process's random number generator: seed it, set its state
            "$__process_srandom" | "$__process_set_randstate" => {
                let (Some(Some(id)), Some(Some(v))) = (args.first(), args.get(1)) else { return self.err(format!("{name} needs a process and a value")) };
                let a = self.expr(id, sid, 64, false)?;
                let (op, d) = if name == "$__process_srandom" {
                    (rt::ProcOp::Srandom, self.expr(v, sid, 32, true)?)
                } else {
                    (rt::ProcOp::SetRandstate, self.str_expr(v, sid)?)
                };
                self.emit(Instr::Proc { op, d, a });
            }
            "$finish" | "$stop" => {
                // $finish(0) prints nothing; otherwise "file:line: $finish called at <time> (<unit>)"
                let quiet = matches!(args.first(), Some(Some(Expr { kind: ExprKind::Num(n), .. })) if n.digits == "0");
                let loc = if quiet { String::new() } else { self.loc().to_string() };
                self.emit(sys(SysTask::Finish { loc, stop: name == "$stop", fatal: false }));
            }
            "$dumpfile" => {
                if let Some(Some(Expr { kind: ExprKind::Str(f), .. })) = args.first() {
                    self.emit(sys(SysTask::DumpFile(f.clone())));
                }
            }
            "$dumpvars" => {
                // (IEEE 1800-2017 21.7.1.2: levels, then scopes or variables)
                let levels = match args.first() {
                    Some(Some(e)) if args.len() > 1 => match self.const_int(e, sid)? {
                        n if n >= 0 => n as u32,
                        _ => return self.err("$dumpvars: the number of levels is negative"),
                    },
                    _ => 0,
                };
                let mut items = Vec::new();
                for a in args.iter().skip(1).flatten() {
                    items.push(self.dump_item(a, levels, sid)?);
                }
                self.emit(sys(SysTask::DumpVars(items)));
            }
            "$dumpon" => {
                self.emit(sys(SysTask::DumpOn(true)));
            }
            "$dumpoff" => {
                self.emit(sys(SysTask::DumpOn(false)));
            }
            "$dumpall" => {
                self.emit(sys(SysTask::DumpAll));
            }
            "$dumpflush" => {
                self.emit(sys(SysTask::DumpFlush));
            }
            "$dumplimit" => {}
            "$readmemh" | "$readmemb" | "$writememh" | "$writememb" => {
                let file = match args.first() {
                    Some(Some(e)) => self.file_name(e, sid)?,
                    _ => return self.err(format!("{name}: missing file name")),
                };
                let sig = match args.get(1) {
                    Some(Some(e)) => match self.array_of(e, sid) {
                        Some(s) => s,
                        None => return self.err(format!("{name}: second argument must be an array")),
                    },
                    _ => return self.err(format!("{name}: missing array argument")),
                };
                let opt = |i: usize, c: &mut Self| -> R<Option<(u32, u32)>> {
                    match args.get(i) {
                        Some(Some(e)) => {
                            let (s, w, _) = c.self_expr(e, sid)?;
                            Ok(Some((s, w)))
                        }
                        _ => Ok(None),
                    }
                };
                let start = opt(2, self)?;
                let end = opt(3, self)?;
                let loc = self.loc().to_string();
                let hex = name.ends_with('h');
                if name.starts_with("$write") {
                    self.emit(sys(SysTask::WriteMem { hex, file, sig, start, end }));
                } else {
                    if start.is_none() && self.sigs.desc_arrays.contains(&sig) {
                        // the 1364-2005 change of the default start address (as the reference
                        // reports it)
                        let msg = format!(
                            "WARNING: {loc}: {name}: The behaviour for reg[...] mem[N:0]; {name}(\"...\", mem); changed in the 1364-2005 standard. To avoid ambiguity, use mem[0:N] or explicit range parameters {name}(\"...\", mem, start, stop);. Defaulting to 1364-2005 behavior."
                        );
                        let a = [Some(ExprKind::Str(msg.replace('%', "%%")).into())];
                        let args = self.fmt_args(&a, sid)?;
                        let texp = self.texp(sid);
                        self.emit(sys(SysTask::Display { nl: true, args, scope: scope.clone(), fd: None, texp, radix: 'd' }));
                    }
                    self.emit(sys(SysTask::ReadMem { hex, file, sig, start, end, loc }));
                }
            }
            "$fgetc" | "$ungetc" | "$fgets" | "$fread" | "$ferror" | "$feof" | "$ftell" | "$fseek" | "$rewind" | "$fscanf" | "$sscanf" => {
                // called as a task: the result is dropped
                let a: Vec<Expr> = args.iter().map(|a| a.clone().unwrap_or(ExprKind::Str(String::new()).into())).collect();
                self.file_read(name, &a, sid)?;
            }
            "$q_initialize" | "$q_add" | "$q_remove" | "$q_full" | "$q_exam" => {
                let mut a = Vec::new();
                for x in args {
                    match x {
                        Some(e) => a.push(e.clone()),
                        None => return self.err(format!("{name}: an argument is missing")),
                    }
                }
                self.stoch_q(name, &a, sid)?;
            }
            "$fflush" => {
                // (arguments that are calls still run)
                for e in args.iter().flatten() {
                    if crate::expr::has_call(e) {
                        self.self_expr(e, sid)?;
                    }
                }
                self.emit(sys(SysTask::Flush));
            }
            n => match rt::vpi::systf(n) {
                Some(info) => {
                    self.vpi_systf_call(n, info, args, false, sid)?;
                }
                None => self.warn(format!("system task '{name}' is not supported, ignored")),
            },
        }
        Ok(())
    }
}

impl<'a> Compiler<'a> {
    /// The imports of a block's scope `b`.
    fn block_imports(&mut self, imports: &[Import], b: usize) -> R<()> {
        self.scope_imports(imports, b, true)
    }
}

impl<'a> Compiler<'a> {
    /// The parameters and enum constants declared in a class, block or subroutine, in its
    /// scope `b`.
    pub(crate) fn local_params(&mut self, params: &[LocalConst], b: usize) -> R<()> {
        for p in params {
            let p = match p {
                LocalConst::Param(p) => p,
                LocalConst::Enum(e) => {
                    self.declare_enum(e, b)?;
                    continue;
                }
            };
            self.line = p.line;
            // (a `defparam` of it: registered during elaboration, before any code)
            let ov = match p.local {
                false => {
                    let key = format!("{}.{}", self.scopes[b].name, p.name);
                    let ov = self.hier.defparams.get(&key).cloned();
                    self.hier.params_done.insert(key);
                    ov
                }
                true => None,
            };
            self.declare_param(p, ov, b)?;
        }
        Ok(())
    }
}

impl<'a> Compiler<'a> {
    /// The memory (lo, words) of the automatic subroutine call that scope `sid` is in (None:
    /// not in one); variables of blocks between are not supported.
    fn call_mem(&self, mut sid: usize) -> R<Option<(u32, u32)>> {
        loop {
            if let Some(fi) = self.subr.func_inst.values().find(|fi| fi.scope == sid) {
                return Ok(Some((fi.mem.0, fi.mem.1 - fi.mem.0)));
            }
            if self.scopes[sid].syms.values().any(|s| matches!(s, Sym::Sig(_))) {
                return self.err("a subroutine that calls itself from a fork branch, in a block with variables around the fork, is not supported");
            }
            match self.scopes[sid].parent {
                Some(p) => sid = p,
                None => return Ok(None),
            }
        }
    }

    /// A fork reached again by a recursive call inside the branches of `forks[k]`: copy this
    /// call's variables (in scope `sid`) and the fork block's (`autos`) into those the
    /// branches read, start the branches, restore them.
    fn fork_again(&mut self, k: usize, sid: usize, autos: &[(u32, u32)], statics: bool, join: u8, evict: Option<usize>) -> R<()> {
        let (osid, oautos, ostatics) = {
            let f = &self.code.forks[k];
            (f.sid, f.autos.clone(), f.statics)
        };
        if statics || ostatics {
            return self.err("a subroutine that calls itself from a fork branch, with static variables in the fork block, is not supported");
        }
        let outer = match self.code.forks[k].outer {
            Some(m) => Some(m),
            None => self.call_mem(osid)?,
        };
        let inner = self.call_mem(sid)?;
        let (Some(outer), Some(inner)) = (outer, inner) else {
            return self.err("a fork reached again by a recursive call outside a subroutine is not supported");
        };
        if outer.1 != inner.1 || oautos.len() != autos.len() || oautos.iter().zip(autos).any(|(a, b)| a.1 != b.1) {
            return self.err("a subroutine that calls itself from a fork branch through another subroutine's fork is not supported");
        }
        self.code.forks[k].outer = Some(outer);
        // the fork block's variables: as the branches read them, while they start; the call's:
        // shared with the branches while they run
        let pairs: Vec<(u32, u32, u32)> = oautos.iter().zip(autos).filter(|(a, b)| a.0 != b.0).map(|(a, b)| (a.0, b.0, a.1)).collect();
        let proc = self.code.pb.last().unwrap().proc;
        let stashed = !pairs.is_empty();
        if stashed {
            self.emit(Instr::Stash { pairs: pairs.into_boxed_slice() });
        }
        if outer.0 != inner.0 {
            // (a fork that does not wait for all its branches: they may outlive the call)
            self.emit(Instr::Bind { dst: outer.0, src: inner.0, n: outer.1, share: join == 0 });
        }
        let at = self.emit(Instr::Fork { children: Box::new([]), join });
        if stashed {
            self.emit(Instr::Unstash);
        }
        let f = &mut self.code.forks[k];
        f.again.push((proc, at));
        if let Some(e) = evict {
            f.again.push((proc, e));
        }
        Ok(())
    }

    /// After the branches of a fork that recursive calls reach again: patch those forks with
    /// the branches.
    fn fork_reused(&mut self, ctx: ForkCtx, children: &[u32]) {
        for &(p, at) in &ctx.again {
            match &mut self.prog.procs[p as usize].code[at] {
                Instr::Fork { children: c, .. } | Instr::Evict { defs: c } => *c = children.to_vec().into_boxed_slice(),
                _ => unreachable!(),
            }
        }
    }
}

/// `e` (a chain of selects) with node `base` in it replaced by the name `name`.
fn part_swap(e: &Expr, base: &Expr, name: &str) -> Expr {
    let b = |x: &Expr| Box::new(part_swap(x, base, name));
    let kind = match &e.kind {
        _ if std::ptr::eq(e, base) => ExprKind::Ident(name.to_string()),
        ExprKind::Index(a, i) => ExprKind::Index(b(a), i.clone()),
        ExprKind::Range(a, l, r) => ExprKind::Range(b(a), l.clone(), r.clone()),
        ExprKind::IndexedRange(a, l, r, up) => ExprKind::IndexedRange(b(a), l.clone(), r.clone(), *up),
        k => k.clone(),
    };
    Expr::new(kind, e.line)
}
