//! Expression typing (IEEE 1364 self-/context-determined widths) and code generation.

use crate::types::{Packed, Type};
use crate::*;
use ferrooxide_front::ast::BinOp as B;
use ferrooxide_rt::{BinOp as RB, CmpOp, Index, RedOp, ShOp, SysFn, UnOp as RU};

/// Whether an expression contains a (user) function or method call or an increment: it may
/// have side effects, so only what the operators select may run.
pub(crate) fn has_call(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Call(..) | ExprKind::MethodCall(..) | ExprKind::StaticCall(..) | ExprKind::IncDec { .. } | ExprKind::AssignExpr { .. } => true,
        ExprKind::Index(a, b) | ExprKind::Binary(_, a, b) => has_call(a) || has_call(b),
        ExprKind::Range(a, b, c) | ExprKind::Cond(a, b, c) | ExprKind::IndexedRange(a, b, c, _) => has_call(a) || has_call(b) || has_call(c),
        ExprKind::Unary(_, a) | ExprKind::Cast(_, a) | ExprKind::SizeCast { e: a, .. } => has_call(a),
        ExprKind::Concat(v) | ExprKind::SysCall(_, v) => v.iter().any(has_call),
        ExprKind::Repl(n, v) => has_call(n) || v.iter().any(has_call),
        _ => false,
    }
}

/// Whether an expression may read class objects: a member select (a property through a
/// handle) or a call (of a method or a function that reads one).
pub(crate) fn may_read_objects(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Member(..) | ExprKind::Call(..) | ExprKind::MethodCall(..) | ExprKind::StaticCall(..) | ExprKind::ArrayWith { .. } => true,
        ExprKind::Index(a, b) | ExprKind::Binary(_, a, b) => may_read_objects(a) || may_read_objects(b),
        ExprKind::Range(a, b, c) | ExprKind::Cond(a, b, c) | ExprKind::IndexedRange(a, b, c, _) => may_read_objects(a) || may_read_objects(b) || may_read_objects(c),
        ExprKind::Unary(_, a) | ExprKind::Cast(_, a) | ExprKind::SizeCast { e: a, .. } => may_read_objects(a),
        ExprKind::Concat(v) | ExprKind::SysCall(_, v) => v.iter().any(may_read_objects),
        ExprKind::Repl(n, v) => may_read_objects(n) || v.iter().any(may_read_objects),
        _ => false,
    }
}

/// What an identifier-like base expression refers to.
pub(crate) enum Base {
    /// a signal
    Sig(u32),
    /// a constant
    Const(Const),
    /// a real constant
    Real(f64),
}

impl<'a> Compiler<'a> {
    /// What a name, hierarchical name or member chain names: a signal or a constant.
    pub(crate) fn resolve_base(&mut self, e: &Expr, sid: usize) -> R<Option<Base>> {
        let sym = match &e.kind {
            ExprKind::Ident(n) => match self.lookup(n, sid) {
                Some(s) => s,
                None => return self.err(format!("undeclared identifier '{n}'")),
            },
            ExprKind::Hier(p) => match self.lookup_hier(p, sid) {
                Some(s) => s,
                None => {
                    self.fixed_arr_method(p, sid)?;
                    return self.err(format!("cannot resolve hierarchical name '{}'", p.join(".")));
                }
            },
            _ => return Ok(None),
        };
        Ok(Some(match sym {
            Sym::Sig(s) => Base::Sig(s),
            Sym::Const(c) => Base::Const(c),
            Sym::Real(r) => Base::Real(r),
            Sym::Type(_) => return self.err("a data type is not a value"),
        }))
    }

    /// If `e` names an array, return its signal.
    /// An index chain on a multi-dimensional array (`m[i][j]`, also with selects after it) as
    /// one index into the flat storage: `m[(i - lo0) * n1 + (j - lo1)]`.
    pub(crate) fn md_norm(&self, e: &Expr, sid: usize) -> Option<Expr> {
        self.norm(e, sid, false, true)
    }

    /// `md_norm` of an assignment target (a signed struct member stays a plain select).
    pub(crate) fn lv_norm(&self, e: &Expr, sid: usize) -> Option<Expr> {
        self.norm(e, sid, true, true)
    }

    /// `md_norm` without struct members: the element of an array of structs (for
    /// `struct_walk`, which resolves the members).
    pub(crate) fn md_norm_elem(&self, e: &Expr, sid: usize) -> Option<Expr> {
        self.norm(e, sid, false, false)
    }

    /// A select chain in the form the code generation knows: struct members (`structs`),
    /// several unpacked or packed dimensions and `.triggered` resolved.
    fn norm(&self, e: &Expr, sid: usize, lvalue: bool, structs: bool) -> Option<Expr> {
        // `q.size` of a queue: a call
        if self.sigs.has_dyn {
            if let Some(c) = self.dyn_hier_call(e, sid) {
                return Some(c);
            }
        }
        // `v.name` of an enum variable the lowering did not know the type of (a `with`
        // iterator): the method call
        if let ExprKind::Hier(p) = &e.kind {
            if let Some(c) = self.enum_call(&p.join("."), &[], sid) {
                return Some(c);
            }
        }
        // `inst.obj.p`: a property through a handle in another scope
        if let Some(m) = self.hier_member(e, sid) {
            return Some(m);
        }
        // `p`: a property of a base class given by a type parameter (`this.p`)
        if let Some(m) = self.this_member(e, sid) {
            return Some(m);
        }
        if let ExprKind::Unchecked(x) = &e.kind {
            return Some(match self.struct_walk(x, sid, false) {
                Some(Ok(w)) => crate::types::strip_tag_checks(w.expr),
                _ => (**x).clone(),
            });
        }
        if structs && self.sigs.has_structs && matches!(&e.kind, ExprKind::Index(..) | ExprKind::Range(..) | ExprKind::IndexedRange(..) | ExprKind::Member(..)) {
            if let Some(Ok(w)) = self.struct_walk(e, sid, lvalue) {
                return Some(w.expr);
            }
        }
        // `ev.triggered` (IEEE 1800 15.5.3): the event was triggered in this time step
        if self.sigs.has_events {
            if let ExprKind::Hier(p) = &e.kind {
                if p.len() >= 2 && p.last().unwrap() == "triggered" {
                    let mut t = p[..p.len() - 1].to_vec();
                    let ev = if t.len() == 1 { ExprKind::Ident(t[0].clone()) } else { ExprKind::Hier(t.clone()) };
                    let sym = match &ev {
                        ExprKind::Ident(n) => self.lookup(n, sid),
                        ExprKind::Hier(p) => self.lookup_hier(p, sid),
                        _ => None,
                    };
                    if let Some(Sym::Sig(s)) = sym {
                        if self.sig(s).event {
                            let l = t.last_mut().unwrap();
                            *l = format!("{l}$trig");
                            let h = if t.len() == 1 { ExprKind::Ident(t[0].clone()) } else { ExprKind::Hier(t) };
                            return Some(ExprKind::Binary(BinOp::CaseEq, Box::new(h.into()), Box::new(ExprKind::SysCall("$__ticks".into(), Vec::new()).into())).into());
                        }
                    }
                }
            }
        }
        if self.sigs.md_dims.is_empty() && self.sigs.packed_dims.is_empty() {
            return None;
        }
        let b = |x: Expr| Box::new(x);
        if let Some(n) = self.packed_slice(e, sid) {
            return Some(n);
        }
        match &e.kind {
            ExprKind::Range(a, m, l) => return Some(ExprKind::Range(b(self.md_norm(a, sid)?), m.clone(), l.clone()).into()),
            ExprKind::IndexedRange(a, base, w, up) => {
                return Some(ExprKind::IndexedRange(b(self.md_norm(a, sid)?), base.clone(), w.clone(), *up).into())
            }
            ExprKind::Index(..) => {}
            _ => return None,
        }
        let mut idx = Vec::new();
        let mut cur = e;
        while let ExprKind::Index(a, i) = &cur.kind {
            idx.push(&**i);
            cur = a;
        }
        idx.reverse();
        // already flat: the base names the storage (`$flat:m`)
        let flat = match &cur.kind {
            ExprKind::Ident(n) if !n.starts_with("$flat:") => Expr::from(ExprKind::Ident(format!("$flat:{n}"))),
            ExprKind::Hier(p) if !p.last()?.starts_with("$flat:") => {
                let mut p = p.clone();
                let l = p.last_mut()?;
                *l = format!("$flat:{l}");
                ExprKind::Hier(p).into()
            }
            _ => return None,
        };
        if !self.flat_declared(&flat, sid) {
            return None;
        }
        if let Some(e) = self.packed_norm(cur, &flat, &idx, sid) {
            return Some(e);
        }
        let s = self.array_of(cur, sid)?;
        let dims = self.sigs.md_dims.get(&s)?;
        if idx.len() < dims.len() {
            return None;
        }
        let num = |v: i64| -> Expr {
            let n = ExprKind::Num(ferrooxide_front::ast::dec(v.unsigned_abs()));
            if v < 0 {
                ExprKind::Unary(UnOp::Neg, b(n.into())).into()
            } else {
                n.into()
            }
        };
        let mut lin: Option<Expr> = None;
        for (k, &(lo, n, _)) in dims.iter().enumerate() {
            let term = ExprKind::Binary(BinOp::Sub, b(idx[k].clone()), b(num(lo)));
            lin = Some(match lin {
                None => term.into(),
                Some(l) => ExprKind::Binary(BinOp::Add, b(ExprKind::Binary(BinOp::Mul, b(l), b(num(n as i64))).into()), b(term.into())).into(),
            });
        }
        let mut out = ExprKind::Index(b(flat), b(lin.unwrap()));
        for i in &idx[dims.len()..] {
            out = ExprKind::Index(b(out.into()), b((*i).clone()));
        }
        Some(out.into())
    }

    /// Selects of a vector with several packed dimensions: `x[i]` is a slice of the flat
    /// vector, `x[i][j]` (all dimensions) a bit, further indices select inside an element.
    fn packed_norm(&self, base: &Expr, flat: &Expr, idx: &[&Expr], sid: usize) -> Option<Expr> {
        let sym = match &base.kind {
            ExprKind::Ident(n) => self.lookup(n, sid)?,
            ExprKind::Hier(p) => self.lookup_hier(p, sid)?,
            _ => return None,
        };
        let Sym::Sig(s) = sym else { return None };
        let dims = self.sigs.packed_dims.get(&s)?;
        let b = |x: Expr| Box::new(x);
        let num = |v: i64| -> Expr {
            let n = ExprKind::Num(ferrooxide_front::ast::dec(v.unsigned_abs()));
            if v < 0 {
                ExprKind::Unary(UnOp::Neg, b(n.into())).into()
            } else {
                n.into()
            }
        };
        // an array of packed vectors (`reg [1:0][3:0] pm [0:1]`): the first index is the
        // element, the others select in its packed dimensions
        let elem;
        let (flat, idx): (&Expr, &[&Expr]) = if self.sig(s).depth > 0 {
            if self.sigs.md_dims.contains_key(&s) || idx.is_empty() {
                return None;
            }
            elem = ExprKind::Index(b(flat.clone()), b(idx[0].clone())).into();
            if idx.len() == 1 {
                return Some(elem);
            }
            (&elem, &idx[1..])
        } else {
            (flat, idx)
        };
        let k = idx.len().min(dims.len());
        let width = |d: &(i64, i64)| (d.0 - d.1).abs() + 1;
        let mut off: Option<Expr> = None;
        for t in 0..k {
            let (l, r) = dims[t];
            let stride: i64 = dims[t + 1..].iter().map(width).product();
            // position from the right end of the dimension
            let pos = if l >= r {
                ExprKind::Binary(BinOp::Sub, b(idx[t].clone()), b(num(r)))
            } else {
                ExprKind::Binary(BinOp::Sub, b(num(r)), b(idx[t].clone()))
            };
            let term = ExprKind::Binary(BinOp::Mul, b(pos.into()), b(num(stride)));
            off = Some(match off {
                None => term.into(),
                Some(o) => ExprKind::Binary(BinOp::Add, b(o), b(term.into())).into(),
            });
        }
        let rem: i64 = dims[k..].iter().map(width).product();
        let mut out = if rem == 1 {
            ExprKind::Index(b(flat.clone()), b(off?))
        } else {
            ExprKind::IndexedRange(b(flat.clone()), b(off?), b(num(rem)), true)
        };
        for i in &idx[k..] {
            out = ExprKind::Index(b(out.into()), b((*i).clone()));
        }
        Some(out.into())
    }

    /// `x[m:l]`, `x[b +: w]`, `x[b -: w]` on a vector with several packed dimensions: whole
    /// elements of the first dimension, as a part of the flat vector.
    fn packed_slice(&self, e: &Expr, sid: usize) -> Option<Expr> {
        let base = match &e.kind {
            ExprKind::Range(a, ..) | ExprKind::IndexedRange(a, ..) => &**a,
            _ => return None,
        };
        // an element of an array of packed vectors: m[k][hi:lo] selects in its first packed
        // dimension
        let arr_elem = match &base.kind {
            ExprKind::Index(a, k) => match &a.kind {
                ExprKind::Ident(n) if !n.starts_with("$flat:") => match self.lookup(n, sid) {
                    Some(Sym::Sig(s)) if self.sig(s).depth > 0 && !self.sigs.md_dims.contains_key(&s) && self.sigs.packed_dims.contains_key(&s) => {
                        Some((ExprKind::Index(Box::new(ExprKind::Ident(format!("$flat:{n}")).into()), k.clone()), s))
                    }
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        };
        // a part of an element of the last dimension: x[i][m:l], x[i][b +: w]
        if arr_elem.is_none() {
            if let ExprKind::Index(..) = &base.kind {
                return self.packed_elem_part(e, base, sid);
            }
        }
        let (flat, s) = match (&base.kind, arr_elem) {
            (_, Some(x)) => x,
            (ExprKind::Ident(n), None) if !n.starts_with("$flat:") => match self.lookup(n, sid)? {
                Sym::Sig(s) => (ExprKind::Ident(format!("$flat:{n}")), s),
                _ => return None,
            },
            _ => return None,
        };
        if !self.flat_declared(&flat.clone().into(), sid) {
            return None;
        }
        let dims = self.sigs.packed_dims.get(&s)?;
        let ew: i64 = dims[1..].iter().map(|d| (d.0 - d.1).abs() + 1).product();
        let (l0, r0) = dims[0];
        let pos = |i: i64| if l0 >= r0 { i - r0 } else { r0 - i };
        let b = |x: Expr| Box::new(x);
        let num = |v: i64| -> Expr {
            let n = ExprKind::Num(ferrooxide_front::ast::dec(v.unsigned_abs()));
            if v < 0 {
                ExprKind::Unary(UnOp::Neg, b(n.into())).into()
            } else {
                n.into()
            }
        };
        match &e.kind {
            ExprKind::Range(_, m, l) => {
                let (m, l) = (self.const_value(m, sid)?, self.const_value(l, sid)?);
                let lo = pos(m).min(pos(l));
                let n = (m - l).abs() + 1;
                Some(ExprKind::IndexedRange(b(flat.into()), b(num(lo * ew)), b(num(n * ew)), true).into())
            }
            ExprKind::IndexedRange(_, bx, w, up) => {
                let w = self.const_value(w, sid)?;
                // the lowest position of the selected elements
                let first = match (l0 >= r0, *up) {
                    (true, true) => ExprKind::Binary(BinOp::Sub, bx.clone(), b(num(r0))),
                    (true, false) => ExprKind::Binary(BinOp::Sub, bx.clone(), b(num(r0 + w - 1))),
                    (false, true) => ExprKind::Binary(BinOp::Sub, b(num(r0 - w + 1)), bx.clone()),
                    (false, false) => ExprKind::Binary(BinOp::Sub, b(num(r0)), bx.clone()),
                };
                let off = ExprKind::Binary(BinOp::Mul, b(first.into()), b(num(ew)));
                Some(ExprKind::IndexedRange(b(flat.into()), b(off.into()), b(num(w * ew)), true).into())
            }
            _ => None,
        }
    }

    /// Whether `$flat:` name `flat` is declared: a port joined with the signal connected to it
    /// shares that signal's flat storage, but not the selects of its type.
    fn flat_declared(&self, flat: &Expr, sid: usize) -> bool {
        match &flat.kind {
            ExprKind::Ident(n) => self.lookup(n, sid).is_some(),
            ExprKind::Hier(p) => self.lookup_hier(p, sid).is_some(),
            ExprKind::Index(a, _) => self.flat_declared(a, sid),
            _ => true,
        }
    }

    /// `x[i][m:l]` / `x[i][b +: w]` where `x[i]` is an element of the last packed dimension.
    fn packed_elem_part(&self, e: &Expr, inner: &Expr, sid: usize) -> Option<Expr> {
        let mut idx = Vec::new();
        let mut cur = inner;
        while let ExprKind::Index(a, i) = &cur.kind {
            idx.push(&**i);
            cur = a;
        }
        idx.reverse();
        let ExprKind::Ident(n) = &cur.kind else { return None };
        if n.starts_with("$flat:") || self.lookup(&format!("$flat:{n}"), sid).is_none() {
            return None;
        }
        let Sym::Sig(s) = self.lookup(n, sid)? else { return None };
        let dims = self.sigs.packed_dims.get(&s)?;
        // (an array's first index selects the element)
        let arr = usize::from(self.sig(s).depth > 0);
        if idx.len() + 1 != dims.len() + arr {
            return None;
        }
        // the element's offset (as an expression), then the part inside it
        let Some(Expr { kind: ExprKind::IndexedRange(flat, off, _, _), .. }) = self.md_norm(inner, sid) else { return None };
        let (l, r) = dims[dims.len() - 1];
        let pos = |i: i64| if l >= r { i - r } else { r - i };
        let b = |x: Expr| Box::new(x);
        let num = |v: i64| -> Expr {
            let n = ExprKind::Num(ferrooxide_front::ast::dec(v.unsigned_abs()));
            if v < 0 {
                ExprKind::Unary(UnOp::Neg, b(n.into())).into()
            } else {
                n.into()
            }
        };
        match &e.kind {
            ExprKind::Range(_, m, lx) => {
                let (m, lx) = (self.const_value(m, sid)?, self.const_value(lx, sid)?);
                let lo = pos(m).min(pos(lx));
                let off = ExprKind::Binary(BinOp::Add, off, b(num(lo)));
                Some(ExprKind::IndexedRange(flat, b(off.into()), b(num((m - lx).abs() + 1)), true).into())
            }
            ExprKind::IndexedRange(_, bx, w, up) => {
                let w = self.const_value(w, sid)?;
                let first = match (l >= r, *up) {
                    (true, true) => ExprKind::Binary(BinOp::Sub, bx.clone(), b(num(r))),
                    (true, false) => ExprKind::Binary(BinOp::Sub, bx.clone(), b(num(r + w - 1))),
                    (false, true) => ExprKind::Binary(BinOp::Sub, b(num(r - w + 1)), bx.clone()),
                    (false, false) => ExprKind::Binary(BinOp::Sub, b(num(r)), bx.clone()),
                };
                let off = ExprKind::Binary(BinOp::Add, off, b(first.into()));
                Some(ExprKind::IndexedRange(flat, b(off.into()), b(num(w)), true).into())
            }
            _ => None,
        }
    }

    /// The array signal `e` names.
    pub(crate) fn array_of(&self, e: &Expr, sid: usize) -> Option<u32> {
        let sym = match &e.kind {
            ExprKind::Ident(n) => self.lookup(n, sid)?,
            ExprKind::Hier(p) => self.lookup_hier(p, sid)?,
            _ => return None,
        };
        match sym {
            Sym::Sig(s) if self.sig(s).depth > 0 => Some(s),
            _ => None,
        }
    }

    /// `e` is a constant expression in scope `sid`.
    pub(crate) fn is_const(&self, e: &Expr, sid: usize) -> bool {
        if let Ok(Some((n, s))) = self.class_member_ro(e, sid) {
            return self.is_const(&n, s);
        }
        match &e.kind {
            ExprKind::Type(_) | ExprKind::Pattern(..) | ExprKind::NewArray(..) | ExprKind::Last | ExprKind::IncDec { .. } | ExprKind::AssignExpr { .. } | ExprKind::CondMatches(..) => false,
            ExprKind::Tagged(..) | ExprKind::TagIs(..) | ExprKind::Unchecked(_) => false,
            ExprKind::Null | ExprKind::New(_) | ExprKind::NewTyped(..) | ExprKind::NewCopy(_) | ExprKind::MethodCall(..) | ExprKind::StaticCall(..) | ExprKind::EmptyArg | ExprKind::NamedArg(..) => false,
            ExprKind::ArrayWith { .. } | ExprKind::Randomize { .. } | ExprKind::ClassMember { .. } => false,
            // a member of a struct parameter
            ExprKind::Member(..) => self.md_norm(e, sid).is_some_and(|n| self.is_const(&n, sid)),
            ExprKind::Num(_) | ExprKind::Str(_) | ExprKind::Real(_) => true,
            ExprKind::Ident(n) => matches!(self.lookup(n, sid), Some(Sym::Const(_))),
            ExprKind::Hier(_) | ExprKind::Matched(_) => false,
            ExprKind::Index(a, b) => self.is_const(a, sid) && self.is_const(b, sid),
            ExprKind::Range(a, b, c) | ExprKind::Cond(a, b, c) => {
                self.is_const(a, sid) && self.is_const(b, sid) && self.is_const(c, sid)
            }
            ExprKind::IndexedRange(a, b, c, _) => self.is_const(a, sid) && self.is_const(b, sid) && self.is_const(c, sid),
            ExprKind::Unary(_, a) | ExprKind::Cast(_, a) => self.is_const(a, sid),
            ExprKind::Binary(_, a, b) if matches!((&a.kind, &b.kind), (ExprKind::Type(_), ExprKind::Type(_))) => true,
            ExprKind::Binary(_, a, b) => self.is_const(a, sid) && self.is_const(b, sid),
            ExprKind::Concat(v) => v.iter().all(|x| self.is_const(x, sid)),
            ExprKind::Stream { items, .. } => items.iter().all(|x| self.is_const(x, sid)),
            ExprKind::Repl(n, v) => self.is_const(n, sid) && v.iter().all(|x| self.is_const(x, sid)),
            ExprKind::Call(..) | ExprKind::DelayList { .. } => false,
            ExprKind::SizeCast { width, e, .. } => self.is_const(width, sid) && self.is_const(e, sid),
            ExprKind::SysCall(n, args) => {
                (n == "$bits" && matches!(args.first().map(|a| &a.kind), Some(ExprKind::Type(_))))
                    || matches!(n.as_str(), "$clog2" | "$signed" | "$unsigned" | "$bits" | "$__str" | "$isunbounded")
                        && args.iter().all(|x| self.is_const(x, sid))
            }
        }
    }

    /// Bit-index mapping for a vector declared [msb:lsb]: offset = neg ? k - i : i + k
    pub(crate) fn bit_map(msb: i64, lsb: i64) -> (bool, i64) {
        if msb >= lsb {
            (false, -lsb)
        } else {
            (true, lsb)
        }
    }

    /// Value of a vector base for bit/part selection: (slot, width, msb, lsb)
    fn vec_base(&mut self, e: &Expr, sid: usize) -> R<(u32, u32, i64, i64)> {
        // array element as base: mem[i][3:0]
        if let ExprKind::Index(a, i) = &e.kind {
            if let Some(arr) = self.array_of(a, sid) {
                let info = self.sig(arr).clone();
                let ix = self.index_of(i, sid, false, -info.arr_lo)?;
                let d = self.tmp(info.width);
                self.emit(Instr::ArrRead { d, sig: arr, ix });
                return Ok((d, info.width, info.msb, info.lsb));
            }
        }
        match self.resolve_base(e, sid)? {
            Some(Base::Sig(s)) => {
                let info = self.sig(s).clone();
                if info.depth > 0 {
                    return self.err(format!("array '{}' used without index", info.name));
                }
                if info.real {
                    return self.err("bit select of a real value");
                }
                Ok((info.slot, info.width, info.msb, info.lsb))
            }
            Some(Base::Const(c)) => {
                let s = self.const_slot(&c);
                let (m, l) = match &e.kind {
                    ExprKind::Ident(n) => self.param_range(n, sid).unwrap_or((c.w as i64 - 1, 0)),
                    _ => (c.w as i64 - 1, 0),
                };
                Ok((s, c.w, m, l))
            }
            Some(Base::Real(_)) => self.err("bit select of a real value"),
            None => {
                // a select of one bit of a vector: nothing more to select from
                if let ExprKind::Index(a, _) = &e.kind {
                    // (the vector: a signal, or an element of a one-dimensional array)
                    let vec = match &a.kind {
                        ExprKind::Index(m, _) => self.array_of(m, sid).filter(|arr| !self.sigs.md_dims.contains_key(arr)),
                        _ => match self.resolve_base(a, sid)? {
                            Some(Base::Sig(s)) if self.sig(s).depth == 0 => Some(s),
                            _ => None,
                        },
                    };
                    if let Some(s) = vec {
                        let one_dim = !self.sigs.packed_dims.contains_key(&s) && self.sigs.layout.get(&s).is_none_or(|l| l.dims.len() <= 1 && l.fields.is_none());
                        if one_dim && !self.sig(s).real && matches!(self.sigs.types[s as usize], types::Type::Vec { .. }) {
                            return self.err(format!("a select of a bit select of '{}': more indices than dimensions", self.sig(s).name));
                        }
                    }
                }
                let (s, w, _) = self.self_expr(e, sid)?;
                Ok((s, w, w as i64 - 1, 0))
            }
        }
    }

    /// The run-time index of expression `e`: `(neg ? -e : e) + k`.
    pub(crate) fn index_of(&mut self, e: &Expr, sid: usize, neg: bool, k: i64) -> R<Index> {
        self.no_real_index(e, sid)?;
        let (slot, w, signed) = self.self_expr(e, sid)?;
        Ok(Index { slot, w, signed, neg, k })
    }

    /// An index or select bound may not be real (IEEE 1800-2017 11.5.1).
    pub(crate) fn no_real_index(&mut self, e: &Expr, sid: usize) -> R<()> {
        if self.type_of(e, sid)?.is_real() {
            return self.err("a real value as an index or part-select bound");
        }
        Ok(())
    }

    /// An error at the current location.
    pub(crate) fn mkerr(&self, msg: String) -> ferrooxide_front::Error {
        ferrooxide_front::Error::at(msg, self.line, &self.file)
    }

    /// Compile in a self-determined context.
    /// A value used as a condition: (slot, width); a real is true when it is not 0.0.
    pub(crate) fn truth(&mut self, e: &Expr, sid: usize) -> R<(u32, u32)> {
        if self.type_of(e, sid)?.is_real() {
            let r = self.rexpr(e, sid)?;
            let z = self.const_slot(&Const::zero(64));
            let d = self.tmp(1);
            self.emit(Instr::RCmp { op: CmpOp::Ne, d, a: r, b: z });
            return Ok((d, 1));
        }
        let (v, w, _) = self.self_expr(e, sid)?;
        Ok((v, w))
    }

    /// `++t` / `t--` in an expression: the assignment `t = t +/- 1` (as a statement would do
    /// it), then the new value (prefix) or the old one, in a temporary (64-bit f64 if `real`).
    fn inc_dec(&mut self, prefix: bool, inc: bool, t: &Expr, sid: usize, real: bool) -> R<u32> {
        let read = |c: &mut Self| -> R<u32> {
            let (v, w) = if real { (c.rexpr(t, sid)?, 64) } else { (c.self_expr(t, sid)?.0, c.type_of(t, sid)?.width()) };
            let d = c.tmp(w);
            c.emit(Instr::Copy { d, s: v, w });
            Ok(d)
        };
        let old = if prefix { None } else { Some(read(self)?) };
        let op = if inc { BinOp::Add } else { BinOp::Sub };
        let one = ExprKind::Num(ferrooxide_front::ast::dec(1));
        let line = self.line;
        let st = Stmt::Assign { lhs: t.clone(), rhs: ExprKind::Binary(op, Box::new(t.clone()), Box::new(one.into())).into(), nonblocking: false, timing: None, line };
        self.stmt(&st, sid)?;
        match old {
            Some(d) => Ok(d),
            None => read(self),
        }
    }

    /// The assignment of an `AssignExpr` (its value is then read from `lhs`).
    pub(crate) fn assign_expr(&mut self, lhs: &Expr, rhs: &Expr, sid: usize) -> R<()> {
        let st = Stmt::Assign { lhs: lhs.clone(), rhs: rhs.clone(), nonblocking: false, timing: None, line: self.line };
        self.stmt(&st, sid)
    }

    /// Compile `e` at its self-determined width and sign: (slot, width, signed).
    pub(crate) fn self_expr(&mut self, e: &Expr, sid: usize) -> R<(u32, u32, bool)> {
        let (w, s) = self.type_of(e, sid)?.ws();
        let slot = self.expr(e, sid, w, s)?;
        Ok((slot, w, s))
    }

    /// Resize the value in `slot` from `sw` to `w`.
    pub(crate) fn resize(&mut self, slot: u32, sw: u32, w: u32, sign: bool) -> u32 {
        if sw == w {
            return slot;
        }
        let d = self.tmp(w);
        self.emit(Instr::Resize { d, s: slot, sw, dw: w, sign });
        d
    }

    /// `a == b`, `!=`, `===`, `!==` of two fixed-size unpacked arrays (or slices, or
    /// subarrays) of the same shape (IEEE 1800-2017 7.4.3, 11.4.5): the comparisons of the
    /// elements paired left to right, joined with `&&` (0 if a pair differs, x if one is
    /// unknown); the inequalities are its negation. None for any other expression.
    pub(crate) fn array_equality(&mut self, e: &Expr, sid: usize) -> R<Option<Expr>> {
        let ExprKind::Binary(op @ (BinOp::Eq | BinOp::Ne | BinOp::CaseEq | BinOp::CaseNe), a, b) = &e.kind else { return Ok(None) };
        let arrayish = |x: &Expr| matches!(x.kind, ExprKind::Ident(_) | ExprKind::Hier(_) | ExprKind::Index(..) | ExprKind::Range(..) | ExprKind::IndexedRange(..));
        if !self.sigs.has_dyn {
            return Ok(None);
        }
        // an array property (`obj.p`) with another one or an array variable
        let member = |x: &Expr| matches!(x.kind, ExprKind::Member(..) | ExprKind::Hier(_));
        if !self.classes.list.is_empty() && member(a) && member(b) {
            if let (Some(fa), Some(fb)) = (self.fixed_arr(a, sid)?, self.fixed_arr(b, sid)?) {
                if fa.prop.is_some() || fb.prop.is_some() {
                    if fa.n != fb.n || fa.elem.w != fb.elem.w || fa.elem.leaf != fb.elem.leaf {
                        return self.err("arrays of different shapes or element types are compared");
                    }
                    let eq = if matches!(op, BinOp::Eq | BinOp::Ne) { BinOp::Eq } else { BinOp::CaseEq };
                    let all = (0..fa.n)
                        .map(|k| Expr::new(ExprKind::Binary(eq, Box::new(Self::fixed_elem_at(&fa, a, k)), Box::new(Self::fixed_elem_at(&fb, b, k))), e.line))
                        .reduce(|acc, c| Expr::new(ExprKind::Binary(BinOp::LAnd, Box::new(acc), Box::new(c)), e.line))
                        .unwrap();
                    return Ok(Some(match op {
                        BinOp::Ne | BinOp::CaseNe => Expr::new(ExprKind::Unary(UnOp::LNot, Box::new(all)), e.line),
                        _ => all,
                    }));
                }
            }
        }
        // an array and a typed assignment pattern (`T'{...}` of the array's type): each
        // element with its value in the pattern
        let typed = |c: &mut Self, x: &Expr| -> R<Option<Expr>> {
            Ok(match c.type_cast(x, sid)?.unwrap_or_else(|| x.clone()) {
                p @ Expr { kind: ExprKind::Pattern(Some(_), _), .. } => Some(p),
                _ => None,
            })
        };
        let (arr, pat) = match (arrayish(a), arrayish(b)) {
            (true, false) => (a, typed(self, b)?),
            (false, true) => (b, typed(self, a)?),
            _ => (a, None),
        };
        if let Some(pat) = pat {
            if self.array_elems(arr, sid).is_ok_and(|x| x.is_some()) {
                let pairs = self.array_pairs(arr, &pat, sid)?.unwrap_or_default();
                let eq = if matches!(op, BinOp::Eq | BinOp::Ne) { BinOp::Eq } else { BinOp::CaseEq };
                let Some(all) = pairs
                    .into_iter()
                    .map(|(x, y)| Expr::new(ExprKind::Binary(eq, Box::new(x), Box::new(y)), e.line))
                    .reduce(|acc, c| Expr::new(ExprKind::Binary(BinOp::LAnd, Box::new(acc), Box::new(c)), e.line))
                else {
                    return Ok(None);
                };
                return Ok(Some(match op {
                    BinOp::Ne | BinOp::CaseNe => Expr::new(ExprKind::Unary(UnOp::LNot, Box::new(all)), e.line),
                    _ => all,
                }));
            }
        }
        if !arrayish(a) || !arrayish(b) {
            return Ok(None);
        }
        // (an operand that is no fixed-size array is left to the other paths, also to report
        // it)
        let (Ok(Some(ArrayElems { sig: Some(sa), shape: da, elems: ea, .. })), Ok(Some(ArrayElems { sig: Some(sb), shape: db, elems: eb, .. }))) = (self.array_elems(a, sid), self.array_elems(b, sid)) else {
            return Ok(None);
        };
        // (IEEE 1800-2017 7.6: arrays of equivalent types, the same number of elements in
        // each dimension)
        let (ia, ib) = (self.sig(sa), self.sig(sb));
        if da != db || ia.width != ib.width || ia.real != ib.real || ia.string != ib.string {
            return self.err(format!("arrays '{}' and '{}' of different shapes or element types are compared", ia.name, ib.name));
        }
        if ea.len() > 4096 {
            return self.err("a comparison of arrays of more than 4096 elements is not supported");
        }
        let eq = if matches!(op, BinOp::Eq | BinOp::Ne) { BinOp::Eq } else { BinOp::CaseEq };
        let all = ea
            .into_iter()
            .zip(eb)
            .map(|(x, y)| Expr::new(ExprKind::Binary(eq, Box::new(x), Box::new(y)), e.line))
            .reduce(|acc, c| Expr::new(ExprKind::Binary(BinOp::LAnd, Box::new(acc), Box::new(c)), e.line))
            .unwrap();
        Ok(Some(match op {
            BinOp::Ne | BinOp::CaseNe => Expr::new(ExprKind::Unary(UnOp::LNot, Box::new(all)), e.line),
            _ => all,
        }))
    }

    /// Compile `e` to a value of width `w`, with expression signedness `s` (IEEE context
    /// propagation).
    pub(crate) fn expr(&mut self, e: &Expr, sid: usize, w: u32, s: bool) -> R<u32> {
        self.at(e.line, |c| c.expr_here(e, sid, w, s))
    }

    /// (`expr`, at the expression's location)
    fn expr_here(&mut self, e: &Expr, sid: usize, w: u32, s: bool) -> R<u32> {
        // (SystemVerilog allows a select of a concatenation, IEEE 1800-2017 A.8.4; Verilog-2005
        // does not)
        if self.dialect.v2005 {
            if let ExprKind::Index(a, _) | ExprKind::Range(a, ..) | ExprKind::IndexedRange(a, ..) = &e.kind {
                if matches!(a.kind, ExprKind::Concat(_) | ExprKind::Repl(..)) {
                    return self.err("a bit or part select of a concatenation is not Verilog-2005 (SystemVerilog allows it)");
                }
            }
        }
        if let Some(x) = self.type_cast(e, sid)? {
            return self.expr(&x, sid, w, s);
        }
        if let Some((n, sc)) = self.class_member(e, sid)? {
            return self.expr(&n, sc, w, s);
        }
        // (a call with an unpacked array result compared: made now, its result named)
        if let ExprKind::Binary(op @ (BinOp::Eq | BinOp::Ne | BinOp::CaseEq | BinOp::CaseNe), a, b) = &e.kind {
            if self.call_ret_array(a, sid)? || self.call_ret_array(b, sid)? {
                let a2 = self.array_call(a, sid)?.unwrap_or_else(|| (**a).clone());
                let b2 = self.array_call(b, sid)?.unwrap_or_else(|| (**b).clone());
                let x = Expr::new(ExprKind::Binary(*op, Box::new(a2), Box::new(b2)), e.line);
                return self.expr(&x, sid, w, s);
            }
        }
        if let Some(x) = self.array_equality(e, sid)? {
            return self.expr(&x, sid, w, s);
        }
        if let Some(x) = self.typename_str(e, sid)? {
            return self.expr(&x, sid, w, s);
        }
        if let Some(x) = self.sampled_call(e, sid)? {
            return self.expr(&x, sid, w, s);
        }
        // a property of an object, a method's result, null
        if !self.classes.list.is_empty() || matches!(&e.kind, ExprKind::Null | ExprKind::New(_) | ExprKind::MethodCall(..)) {
            if let Some((v, t)) = self.obj_value(e, sid)? {
                return self.dyn_to_vec(v, t, w, s);
            }
            if let Some(x) = self.prop_elem_select(e, sid)? {
                return self.expr(&x, sid, w, s);
            }
        }
        // a string member of a struct where a vector is needed: its characters
        if !self.code.str_raw && self.member_type(e, sid) == Some(Type::Str) {
            return self.str_to_vec(e, sid, w);
        }
        if let Some(n) = self.md_norm(e, sid) {
            return self.expr(&n, sid, w, s);
        }
        // a character of a string property (`obj.s[i]`)
        if let ExprKind::Index(a, i) = &e.kind {
            if matches!(a.kind, ExprKind::Member(..)) && matches!(self.type_of(a, sid), Ok(Type::Str)) {
                let h = self.str_expr(a, sid)?;
                let iv = self.expr(i, sid, 32, true)?;
                let d = self.str_op(ferrooxide_rt::StrOp::Getc, h, iv, NONE, 0);
                return Ok(self.resize(d, 8, w, false));
            }
        }
        let ty = self.type_of(e, sid)?;
        if !self.code.str_ids.is_empty() || matches!(&e.kind, ExprKind::SysCall(n, _) if n == "$sformatf" || n == "$psprintf" || n == "$__tostring") {
            // a string where a vector is needed: its characters
            if !self.code.str_raw && ty.is_str() {
                return self.str_to_vec(e, sid, w);
            }
            // s[i] of a string: its character; s.len() and co.
            if let ExprKind::Index(a, i) = &e.kind {
                if self.is_string_scalar(a, sid) {
                    let h = self.str_expr(a, sid)?;
                    let iv = self.expr(i, sid, 32, true)?;
                    let d = self.str_op(ferrooxide_rt::StrOp::Getc, h, iv, NONE, 0);
                    return Ok(self.resize(d, 8, w, false));
                }
            }
            if let ExprKind::Call(name, args) = &e.kind {
                if let Some((base, m)) = self.str_method(name, sid) {
                    if let Some((mw, ms)) = Self::str_method_width(m) {
                        let d = self.str_method_call(&base, m, args, sid)?;
                        return Ok(self.resize(d, mw, w, s && ms));
                    }
                }
            }
        }
        // a real expression where an integer is needed: round
        if ty.is_real() {
            let v = self.rexpr(e, sid)?;
            let d = self.tmp(w);
            self.emit(Instr::RToI { d, s: v, w, trunc: false });
            return Ok(d);
        }
        // an element or a method call of a queue or dynamic array
        if self.sigs.has_dyn {
            if let Some((v, t)) = self.dyn_value(e, sid)? {
                return self.dyn_to_vec(v, t, w, s);
            }
        }
        // constant folding
        if !self.code.pb.last().map(|p| p.proc == NONE).unwrap_or(true) && self.is_const(e, sid) {
            if let Some(c) = self.const_str_cmp(e, sid) {
                return Ok(self.const_slot(&c.resize(w, s)));
            }
            if !matches!(&e.kind, ExprKind::Num(_) | ExprKind::Ident(_)) {
                // evaluate in the context width and signedness (operands are extended first)
                self.code.pb.push(PState { proc: NONE, ..Default::default() });
                let r = self.expr(e, sid, w, s).and_then(|x| self.finish_subs().map(|_| x));
                let st = self.pop_pb();
                let slot = r?;
                if !st.code.is_empty() {
                    if let Err(m) = rt::vm::eval_const(&st.code, &mut self.prog.mem, &self.prog.signals) {
                        return self.err(m);
                    }
                }
                let c = self.read_const(slot, w, s);
                return Ok(self.const_slot(&c));
            }
        }
        if let Some(m) = self.type_cmp(e, sid)? {
            return Ok(self.const_slot(&Const::from_i64(m as i64, 1, false).resize(w, false)));
        }
        match &e.kind {
            ExprKind::CondMatches(c, a, b) => {
                let x = self.cond_matches(c, a, b, sid)?;
                self.expr(&x, sid, w, s)
            }
            ExprKind::Type(_) => self.err("a data type is not a value"),
            ExprKind::Matched(_) => self.err("`.matched` is only allowed in a sequence"),
            ExprKind::Cast(..) => unreachable!("converted first (type_cast)"),
            ExprKind::ClassMember { class, name } => self.err(format!("'{class}::{name}' is not a value here")),
            ExprKind::Randomize { .. } => {
                let r = self.randomize(e, sid)?;
                Ok(self.resize(r, 32, w, true))
            }
            ExprKind::ArrayWith { method, .. } => self.err(format!("array method '{method}' with `with` is not supported for this array (only for queues, dynamic arrays and one-dimensional fixed-size arrays of vectors, reals, strings or class handles)")),
            ExprKind::Member(..) => self.member_error(e, sid),
            ExprKind::Pattern(..) => {
                let r = self.typed_pattern(e, sid)?;
                self.expr(&r, sid, w, s)
            }
            ExprKind::Tagged(m, _) => self.err(format!("`tagged {m}` needs a tagged union target here")),
            ExprKind::Unchecked(x) => self.expr(x, sid, w, s),
            ExprKind::TagIs(a, m) => {
                let r = self.tag_is(a, m, sid)?;
                self.expr(&r, sid, w, s)
            }
            ExprKind::NewArray(..) | ExprKind::Last => self.type_of(e, sid).map(|_| NONE),
            ExprKind::IncDec { prefix, inc, e: t } => {
                let (tw, ts) = self.type_of(t, sid)?.ws();
                let r = self.inc_dec(*prefix, *inc, t, sid, false)?;
                Ok(self.resize(r, tw, w, s && ts))
            }
            ExprKind::AssignExpr { lhs, rhs } => {
                let (tw, ts) = self.type_of(lhs, sid)?.ws();
                self.assign_expr(lhs, rhs, sid)?;
                let r = self.expr(lhs, sid, tw, ts)?;
                let d = self.tmp(tw);
                self.emit(Instr::Copy { d, s: r, w: tw });
                Ok(self.resize(d, tw, w, s && ts))
            }
            ExprKind::Null | ExprKind::New(_) | ExprKind::NewTyped(..) | ExprKind::NewCopy(_) | ExprKind::MethodCall(..) | ExprKind::StaticCall(..) => {
                self.err("no classes are declared")
            }
            ExprKind::EmptyArg => self.err("an empty argument is allowed only in a call of a function or task"),
            ExprKind::NamedArg(..) => self.err("a named argument is allowed only in a call of a function or task"),
            ExprKind::Num(n) => {
                let c = Const::number_in(n, w, s).or_else(|m| self.err(m))?;
                Ok(self.const_slot(&c))
            }
            ExprKind::Real(_) => self.err("real numbers are not supported"),
            ExprKind::Str(st) => {
                let c = Const::from_str_lit(st).resize(w, false);
                Ok(self.const_slot(&c))
            }
            ExprKind::Ident(_) | ExprKind::Hier(_) => match self.resolve_base(e, sid)? {
                Some(Base::Sig(sg)) => {
                    let i = self.sig(sg).clone();
                    if i.depth > 0 {
                        return self.err(format!("array '{}' used without index", i.name));
                    }
                    Ok(self.resize(i.slot, i.width, w, s))
                }
                Some(Base::Real(_)) => unreachable!("real handled above"),
                Some(Base::Const(c)) => {
                    let c = c.resize(w, s);
                    Ok(self.const_slot(&c))
                }
                None => unreachable!(),
            },
            ExprKind::Index(a, i) => {
                if let Some(arr) = self.array_of(a, sid) {
                    let info = self.sig(arr).clone();
                    if self.is_const(i, sid) {
                        // (an index with x/z bits reads x)
                        let e = self.const_index(i, sid)?.map_or(-1, |v| v - info.arr_lo);
                        if e < 0 || e >= info.depth as i64 {
                            let c = self.const_slot(&Const::fill('x', info.width));
                            return Ok(self.resize(c, info.width, w, s));
                        }
                        if !info.sparse {
                            let es = info.slot + e as u32 * rt::words(info.width);
                            return Ok(self.resize(es, info.width, w, s));
                        }
                    }
                    let ix = self.index_of(i, sid, false, -info.arr_lo)?;
                    let d = self.tmp(info.width);
                    self.emit(Instr::ArrRead { d, sig: arr, ix });
                    return Ok(self.resize(d, info.width, w, s));
                }
                let (bs, bw, msb, lsb) = self.vec_base(a, sid)?;
                let (neg, k) = Self::bit_map(msb, lsb);
                let d = self.tmp(1);
                if self.is_const(i, sid) {
                    let iv = self.const_eval(i, sid)?;
                    match iv.to_i64() {
                        Some(iv) => {
                            let off = if neg { k - iv } else { iv + k };
                            if off >= 0 && off < bw as i64 {
                                self.emit(Instr::Slice { d, s: bs, sw: bw, lsb: off as u32, w: 1 });
                            } else {
                                let c = self.const_slot(&Const::fill('x', 1));
                                return Ok(self.resize(c, 1, w, false));
                            }
                        }
                        None => {
                            let c = self.const_slot(&Const::fill('x', 1));
                            return Ok(self.resize(c, 1, w, false));
                        }
                    }
                } else {
                    let ix = self.index_of(i, sid, neg, k)?;
                    self.emit(Instr::DynSlice { d, s: bs, sw: bw, ix, w: 1 });
                }
                Ok(self.resize(d, 1, w, false))
            }
            ExprKind::Range(a, m, l) => {
                let (Some(mv), Some(lv)) = (self.select_bound(m, sid)?, self.select_bound(l, sid)?) else {
                    // an x/z bound: x (IEEE 1800-2017 11.5.1), over the whole context width,
                    // since the select has no known width
                    let n = rt::nw(w);
                    let mut a = vec![u64::MAX; n];
                    if !w.is_multiple_of(64) {
                        a[n - 1] = (1u64 << (w % 64)) - 1;
                    }
                    let x = Const { w, signed: false, a: a.clone(), b: a };
                    return Ok(self.const_slot(&x));
                };
                let (bs, bw, msb, lsb) = self.vec_base(a, sid)?;
                let (neg, k) = Self::bit_map(msb, lsb);
                let pw = ((mv - lv).abs() + 1) as u32;
                // the less significant end of the select is `lv` in a range of the same direction
                let off = if neg { k - lv } else { lv + k };
                let d = self.tmp(pw);
                if off >= 0 && off + pw as i64 <= bw as i64 {
                    self.emit(Instr::Slice { d, s: bs, sw: bw, lsb: off as u32, w: pw });
                } else {
                    let c = self.const_slot(&Const::from_i64(off, 64, true));
                    let ix = Index { slot: c, w: 64, signed: true, neg: false, k: 0 };
                    self.emit(Instr::DynSlice { d, s: bs, sw: bw, ix, w: pw });
                }
                Ok(self.resize(d, pw, w, false))
            }
            ExprKind::IndexedRange(a, base, width, up) => {
                if !self.is_const_expr(width, sid) {
                    return self.err("the width of an indexed part-select is not a constant expression");
                }
                let pw = self.const_int(width, sid)?;
                if pw <= 0 {
                    return self.err(format!("the width of an indexed part-select is {pw}; it must be positive"));
                }
                let pw = pw as u32;
                let (bs, bw, msb, lsb) = self.vec_base(a, sid)?;
                let (neg, k) = Self::index_part_map(msb, lsb, pw, *up);
                let d = self.tmp(pw);
                let ix = self.index_of(base, sid, neg, k)?;
                self.emit(Instr::DynSlice { d, s: bs, sw: bw, ix, w: pw });
                Ok(self.resize(d, pw, w, false))
            }
            ExprKind::Unary(op, a) => match op {
                UnOp::Plus => self.expr(a, sid, w, s),
                UnOp::Neg | UnOp::Not => {
                    let v = self.expr(a, sid, w, s)?;
                    let d = self.tmp(w);
                    let op = if *op == UnOp::Neg { RU::Neg } else { RU::Not };
                    self.emit(Instr::Un { op, d, s: v, w });
                    Ok(d)
                }
                _ => {
                    let (v, vw) = if *op == UnOp::LNot { self.truth(a, sid)? } else { self.self_expr(a, sid).map(|x| (x.0, x.1))? };
                    let op = match op {
                        UnOp::LNot => RedOp::Nor,
                        UnOp::RedAnd => RedOp::And,
                        UnOp::RedOr => RedOp::Or,
                        UnOp::RedXor => RedOp::Xor,
                        UnOp::RedNand => RedOp::Nand,
                        UnOp::RedNor => RedOp::Nor,
                        _ => RedOp::Xnor,
                    };
                    let d = self.tmp(1);
                    self.emit(Instr::Red { op, d, s: v, w: vw });
                    Ok(self.resize(d, 1, w, false))
                }
            },
            ExprKind::Binary(op, a, b) => self.binary(*op, a, b, sid, w, s),
            ExprKind::Cond(c, t, f) => {
                let (cv, cw) = self.truth(c, sid)?;
                if has_call(t) || has_call(f) {
                    // branches with function calls (recursion!): only the selected side runs;
                    // an unknown condition evaluates both and blends them
                    let d = self.tmp(w);
                    let not_true = self.emit(Instr::Jz { c: cv, w: cw, to: 0 });
                    let tv = self.expr(t, sid, w, s)?;
                    self.emit(Instr::Copy { d, s: tv, w });
                    let end1 = self.emit(Instr::Jmp { to: 0 });
                    let h = self.here();
                    self.patch(not_true, h);
                    let nc = self.tmp(1);
                    self.emit(Instr::Red { op: RedOp::Nor, d: nc, s: cv, w: cw });
                    let unknown = self.emit(Instr::Jz { c: nc, w: 1, to: 0 });
                    let fv = self.expr(f, sid, w, s)?;
                    self.emit(Instr::Copy { d, s: fv, w });
                    let end2 = self.emit(Instr::Jmp { to: 0 });
                    let h = self.here();
                    self.patch(unknown, h);
                    let tv = self.expr(t, sid, w, s)?;
                    let fv = self.expr(f, sid, w, s)?;
                    self.emit(Instr::Mux { d, c: cv, cw, t: tv, f: fv, w });
                    let h = self.here();
                    self.patch(end1, h);
                    self.patch(end2, h);
                    return Ok(d);
                }
                let tv = self.expr(t, sid, w, s)?;
                let fv = self.expr(f, sid, w, s)?;
                let d = self.tmp(w);
                self.emit(Instr::Mux { d, c: cv, cw, t: tv, f: fv, w });
                Ok(d)
            }
            ExprKind::Stream { left, slice, items } => self.stream(*left, slice.as_deref(), items, sid, w),
            ExprKind::Concat(v) => {
                let mut parts = Vec::new();
                let mut tw = 0;
                for x in v {
                    if self.type_of(x, sid)?.is_real() {
                        return self.err("a real value in a concatenation");
                    }
                    if self.zero_repl(x, sid)? {
                        continue;
                    }
                    let (xs, xw, _) = self.self_expr(x, sid)?;
                    if xw == 0 {
                        continue;
                    }
                    parts.push((xs, xw));
                    tw += xw;
                }
                if tw == 0 {
                    return self.err("a concatenation of zero width (its only operands are replications with a zero count)");
                }
                let d = self.tmp(tw);
                self.emit_concat(d, tw, &parts);
                Ok(self.resize(d, tw, w, false))
            }
            ExprKind::Repl(n, v) => {
                let n = self.const_int(n, sid)?;
                // (a zero count is allowed only for an operand of a concatenation, which skips
                // it: IEEE 1800-2017 11.4.12.1)
                if n == 0 {
                    return self.err("a replication with a zero count is allowed only in a concatenation with other operands");
                }
                if n < 0 {
                    return self.err(format!("a replication with a negative count ({n})"));
                }
                let mut one = Vec::new();
                for x in v {
                    if self.zero_repl(x, sid)? {
                        continue;
                    }
                    let (xs, xw, _) = self.self_expr(x, sid)?;
                    one.push((xs, xw));
                }
                if one.iter().all(|p| p.1 == 0) {
                    return self.err("a replication of zero width (its only operands are replications with a zero count)");
                }
                let mut parts = Vec::new();
                for _ in 0..n.max(0) {
                    parts.extend_from_slice(&one);
                }
                let tw: u32 = parts.iter().map(|p| p.1).sum();
                if tw == 0 {
                    return Ok(self.const_slot(&Const::zero(w)));
                }
                let d = self.tmp(tw);
                self.emit_concat(d, tw, &parts);
                Ok(self.resize(d, tw, w, false))
            }
            ExprKind::Call(name, args) => {
                let (slot, rw, rs) = self.call(name, args, sid, false)?;
                let Some(slot) = slot else {
                    return self.err(format!("void function '{name}' has no value"));
                };
                // copy the result: the return variable is shared between calls
                let d = self.tmp(rw);
                self.emit(Instr::Copy { d, s: slot, w: rw });
                Ok(self.resize(d, rw, w, s && rs))
            }
            ExprKind::SysCall(name, args) => self.sys_func(name, args, sid, w, s),
            ExprKind::SizeCast { e: x, .. } => {
                // the operand is evaluated as if assigned to a variable of the cast's width
                let (cw, _) = self.type_of(e, sid)?.ws();
                let (ew, es) = match self.type_of(x, sid)? {
                    Type::Real => (cw, true),
                    t => t.ws(),
                };
                let ctx = cw.max(ew);
                let v = self.expr(x, sid, ctx, es)?;
                let v = self.resize(v, ctx, cw, false);
                Ok(self.resize(v, cw, w, s))
            }
            ExprKind::DelayList { .. } => self.err("a delay list is not a value"),
        }
    }

    /// `e` is a replication with a zero count: an operand of a concatenation that adds
    /// nothing. Its operands are checked but not evaluated (the replication is ignored,
    /// IEEE 1800-2017 11.4.12.1: no function in it is called).
    fn zero_repl(&mut self, e: &Expr, sid: usize) -> R<bool> {
        let ExprKind::Repl(n, v) = &e.kind else { return Ok(false) };
        if self.const_int(n, sid)? != 0 {
            return Ok(false);
        }
        for x in v {
            self.type_of(x, sid)?;
        }
        Ok(true)
    }

    /// A streaming concatenation (IEEE 1800-2017 11.4.14) as a `w`-bit value: the items as
    /// one stream; `<<` cuts it into blocks of the slice size from its right end and reverses
    /// their order. A wider target gets the stream left-justified (11.4.14.2).
    fn stream(&mut self, left: bool, slice: Option<&Expr>, items: &[Expr], sid: usize, w: u32) -> R<u32> {
        if self.sigs.has_dyn {
            if let Some(v) = self.stream_dyn(left, slice, items, sid, w)? {
                return Ok(v);
            }
        }
        for x in items {
            if !matches!(self.type_of(x, sid)?, Type::Vec { .. }) {
                return self.err("a streaming concatenation of this type (only integral items) is not supported");
            }
        }
        let cat: Expr = ExprKind::Concat(items.to_vec()).into();
        let (v, sw, _) = self.self_expr(&cat, sid)?;
        let v = if left {
            let k = self.stream_slice(slice, sid)?;
            let mut parts = Vec::new();
            let mut lsb = 0u32;
            while lsb < sw {
                let bw = (k as u32).min(sw - lsb);
                let t = self.tmp(bw);
                self.emit(Instr::Slice { d: t, s: v, sw, lsb, w: bw });
                parts.push((t, bw));
                lsb += bw;
            }
            let d = self.tmp(sw);
            self.emit_concat(d, sw, &parts);
            d
        } else {
            v
        };
        if w > sw {
            let z = self.const_slot(&Const::zero(w - sw));
            let d = self.tmp(w);
            self.emit_concat(d, w, &[(v, sw), (z, w - sw)]);
            return Ok(d);
        }
        if w < sw {
            return self.err(format!("a streaming concatenation of {sw} bits where {w} bits are expected"));
        }
        Ok(v)
    }

    /// A streaming concatenation as an assignment target (IEEE 1800-2017 11.4.14.3): the
    /// value's leftmost bits as a stream; `<<` undoes the reordering, the blocks taken from
    /// the stream's left end.
    pub(crate) fn stream_assign(&mut self, left: bool, slice: Option<&Expr>, items: &[Expr], rhs: &Expr, mode: rt::StoreMode, sid: usize) -> R<()> {
        if self.sigs.has_dyn && self.stream_unpack_dyn(left, slice, items, rhs, mode, sid)? {
            return Ok(());
        }
        let cat: Expr = ExprKind::Concat(items.to_vec()).into();
        let w = self.type_of(&cat, sid)?.width();
        let (v, rw, _) = self.self_expr(rhs, sid)?;
        if rw < w {
            return self.err(format!("a streaming concatenation of {w} bits is assigned only {rw} bits"));
        }
        let mut v = v;
        if rw > w {
            let t = self.tmp(w);
            self.emit(Instr::Slice { d: t, s: v, sw: rw, lsb: rw - w, w });
            v = t;
        }
        if left {
            let k = self.stream_slice(slice, sid)? as u32;
            let mut parts = Vec::new();
            let mut hi = w;
            while hi > 0 {
                let bw = k.min(hi);
                let t = self.tmp(bw);
                self.emit(Instr::Slice { d: t, s: v, sw: w, lsb: hi - bw, w: bw });
                parts.push((t, bw));
                hi -= bw;
            }
            parts.reverse();
            let d = self.tmp(w);
            self.emit_concat(d, w, &parts);
            v = d;
        }
        self.store_value(&crate::stmt::Lhs::Expr(&cat, sid), v, w, mode)
    }

    /// The block size of a `<<` streaming concatenation (default 1).
    pub(crate) fn stream_slice(&mut self, slice: Option<&Expr>, sid: usize) -> R<i64> {
        let k = match slice {
            None => 1,
            Some(Expr { kind: ExprKind::Type(t), .. }) => self.expr_dt(t, sid)?.packed.width(),
            Some(e) => self.const_int(e, sid)?,
        };
        if k <= 0 {
            return self.err("the slice size of a streaming concatenation must be positive");
        }
        Ok(k)
    }

    /// Concatenation (parts msb-first). Two ≤64-bit parts use one Concat; otherwise the value is
    /// built from zero with one Insert per part, which the fast paths handle at any width.
    pub(crate) fn emit_concat(&mut self, d: u32, tw: u32, parts: &[(u32, u32)]) {
        if tw <= 64 && parts.len() == 2 {
            self.emit(Instr::Concat { d, w: tw, parts: parts.to_vec().into_boxed_slice() });
            return;
        }
        let zero = self.const_slot(&Const::zero(tw));
        self.emit(Instr::Copy { d, s: zero, w: tw });
        let mut off = 0;
        for &(s, pw) in parts.iter().rev() {
            self.emit(Instr::Insert { d, dw: tw, s, sw: pw, off });
            off += pw;
        }
    }

    /// For a `[b +: pw]` (`up`) or `[b -: pw]` select of a vector declared `[msb:lsb]`: the `(neg,
    /// k)` of the `Index` that gives the offset of the lowest bit selected.
    pub(crate) fn index_part_map(msb: i64, lsb: i64, pw: u32, up: bool) -> (bool, i64) {
        let pw = pw as i64;
        if msb >= lsb {
            if up {
                (false, -lsb)
            } else {
                (false, -lsb - pw + 1)
            }
        } else if up {
            (true, lsb - pw + 1)
        } else {
            (true, lsb)
        }
    }

    /// Compile a binary operation into a `w`-bit value (`s`: signed).
    fn binary(&mut self, op: B, a: &Expr, b: &Expr, sid: usize, w: u32, s: bool) -> R<u32> {
        match op {
            B::Add | B::Sub | B::Mul | B::Div | B::Mod | B::And | B::Or | B::Xor | B::Xnor => {
                let av = self.expr(a, sid, w, s)?;
                let bv = self.expr(b, sid, w, s)?;
                let rop = match op {
                    B::Add => RB::Add,
                    B::Sub => RB::Sub,
                    B::Mul => RB::Mul,
                    B::Div => {
                        if s {
                            RB::DivS
                        } else {
                            RB::Div
                        }
                    }
                    B::Mod => {
                        if s {
                            RB::ModS
                        } else {
                            RB::Mod
                        }
                    }
                    B::And => RB::And,
                    B::Or => RB::Or,
                    B::Xor => RB::Xor,
                    _ => RB::Xnor,
                };
                let d = self.tmp(w);
                self.emit(Instr::Bin { op: rop, d, a: av, b: bv, w });
                Ok(d)
            }
            B::Pow => {
                let av = self.expr(a, sid, w, s)?;
                let (bv, bw, bs) = self.self_expr(b, sid)?;
                let d = self.tmp(w);
                self.emit(Instr::Pow { d, a: av, b: bv, w, bw, signed: bs });
                Ok(d)
            }
            B::Shl | B::AShl | B::Shr | B::AShr => {
                let av = self.expr(a, sid, w, s)?;
                let (bv, bw, _) = self.self_expr(b, sid)?;
                let sop = match op {
                    B::Shl | B::AShl => ShOp::Shl,
                    B::Shr => ShOp::Shr,
                    _ => {
                        if s {
                            ShOp::AShr
                        } else {
                            ShOp::Shr
                        }
                    }
                };
                let d = self.tmp(w);
                self.emit(Instr::Shift { op: sop, d, a: av, w, b: bv, bw });
                Ok(d)
            }
            B::LAnd | B::LOr if has_call(b) => {
                // short-circuit (IEEE 1800 11.4.7): the right side runs only when the left
                // does not decide the result (it is unknown, or 1 for &&, 0 for ||)
                let (av, aw) = self.truth(a, sid)?;
                let d = self.tmp(1);
                self.emit(Instr::Red { op: RedOp::Bool, d, s: av, w: aw });
                let decided = if op == B::LAnd {
                    let nz = self.tmp(1);
                    self.emit(Instr::Red { op: RedOp::Nor, d: nz, s: d, w: 1 });
                    nz
                } else {
                    d
                };
                let to_b = self.emit(Instr::Jz { c: decided, w: 1, to: 0 });
                let end = self.emit(Instr::Jmp { to: 0 });
                let h = self.here();
                self.patch(to_b, h);
                let (bv, bw) = self.truth(b, sid)?;
                let tb = self.tmp(1);
                self.emit(Instr::Red { op: RedOp::Bool, d: tb, s: bv, w: bw });
                let rop = if op == B::LAnd { RB::And } else { RB::Or };
                self.emit(Instr::Bin { op: rop, d, a: d, b: tb, w: 1 });
                let h = self.here();
                self.patch(end, h);
                Ok(self.resize(d, 1, w, false))
            }
            B::LAnd | B::LOr => {
                let (av, aw) = self.truth(a, sid)?;
                let (bv, bw) = self.truth(b, sid)?;
                let ta = self.tmp(1);
                self.emit(Instr::Red { op: RedOp::Bool, d: ta, s: av, w: aw });
                let tb = self.tmp(1);
                self.emit(Instr::Red { op: RedOp::Bool, d: tb, s: bv, w: bw });
                let d = self.tmp(1);
                let rop = if op == B::LAnd { RB::And } else { RB::Or };
                self.emit(Instr::Bin { op: rop, d, a: ta, b: tb, w: 1 });
                Ok(self.resize(d, 1, w, false))
            }
            _ => {
                // comparisons
                let (ta, tb) = (self.type_of(a, sid)?, self.type_of(b, sid)?);
                if let (Type::Dyn { elem, .. }, _) | (_, Type::Dyn { elem, .. }) = (ta, tb) {
                    if !matches!(op, B::Eq | B::Ne | B::CaseEq | B::CaseNe) {
                        return self.err("queues and dynamic arrays can only be compared with == and !=");
                    }
                    let d = self.dyn_compare(matches!(op, B::Ne | B::CaseNe), a, b, elem, sid)?;
                    return Ok(self.resize(d, 1, w, false));
                }
                if op == B::InsideEq {
                    let op = if ta.is_str() || tb.is_str() || ta.is_real() || tb.is_real() { B::Eq } else { B::WildEq };
                    return self.binary(op, a, b, sid, w, s);
                }
                if matches!(op, B::WildEq | B::WildNe) && (ta.is_str() || tb.is_str() || ta.is_real() || tb.is_real()) {
                    return self.err("the operands of ==? and !=? must be integral, not real or string");
                }
                if ta.is_str() || tb.is_str() {
                    let cop = match op {
                        B::Eq | B::CaseEq | B::WildEq => CmpOp::Eq,
                        B::Ne | B::CaseNe | B::WildNe => CmpOp::Ne,
                        B::Lt => CmpOp::Lt,
                        B::Le => CmpOp::Le,
                        B::Gt => CmpOp::Gt,
                        _ => CmpOp::Ge,
                    };
                    let d = self.str_compare(cop, a, b, sid)?;
                    return Ok(self.resize(d, 1, w, false));
                }
                if ta.is_real() || tb.is_real() {
                    let (ra, rb) = (self.rexpr(a, sid)?, self.rexpr(b, sid)?);
                    let cop = match op {
                        B::Eq | B::CaseEq | B::WildEq => CmpOp::Eq,
                        B::Ne | B::CaseNe | B::WildNe => CmpOp::Ne,
                        B::Lt => CmpOp::Lt,
                        B::Le => CmpOp::Le,
                        B::Gt => CmpOp::Gt,
                        _ => CmpOp::Ge,
                    };
                    let d = self.tmp(1);
                    self.emit(Instr::RCmp { op: cop, d, a: ra, b: rb });
                    return Ok(self.resize(d, 1, w, false));
                }
                let (wa, sa) = ta.ws();
                let (wb, sb) = tb.ws();
                let ow = wa.max(wb);
                let os = sa && sb;
                let av = self.expr(a, sid, ow, os)?;
                let bv = self.expr(b, sid, ow, os)?;
                let cop = match (op, os) {
                    (B::Eq, _) => CmpOp::Eq,
                    (B::Ne, _) => CmpOp::Ne,
                    (B::CaseEq, _) => CmpOp::CaseEq,
                    (B::CaseNe, _) => CmpOp::CaseNe,
                    (B::WildEq, _) => CmpOp::WildEq,
                    (B::WildNe, _) => CmpOp::WildNe,
                    (B::Lt, false) => CmpOp::Lt,
                    (B::Le, false) => CmpOp::Le,
                    (B::Gt, false) => CmpOp::Gt,
                    (B::Ge, false) => CmpOp::Ge,
                    (B::Lt, true) => CmpOp::LtS,
                    (B::Le, true) => CmpOp::LeS,
                    (B::Gt, true) => CmpOp::GtS,
                    (B::Ge, true) => CmpOp::GeS,
                    _ => unreachable!(),
                };
                let d = self.tmp(1);
                self.emit(Instr::Cmp { op: cop, d, a: av, b: bv, w: ow });
                Ok(self.resize(d, 1, w, false))
            }
        }
    }

    /// The stochastic queue tasks and $q_full (IEEE 1364-2005 17.6): the inputs, then the
    /// variables that get the outputs; returns the slot of $q_full's 32-bit value.
    pub(crate) fn stoch_q(&mut self, name: &str, args: &[Expr], sid: usize) -> R<u32> {
        use rt::StochOp as Q;
        let (op, nin, nout) = match name {
            "$q_initialize" => (Q::Init, 3, 1),
            "$q_add" => (Q::Add, 3, 1),
            "$q_remove" => (Q::Remove, 1, 3),
            "$q_full" => (Q::Full, 1, 1),
            _ => (Q::Exam, 2, 2),
        };
        if args.len() != nin + nout {
            return self.err(format!("{name} needs {} arguments", nin + nout));
        }
        let mut ins = Vec::new();
        for a in &args[..nin] {
            let v = self.expr(a, sid, 32, true)?;
            // (copies: the outputs are written after all inputs are read)
            let d = self.tmp(32);
            self.emit(Instr::Copy { d, s: v, w: 32 });
            ins.push(d);
        }
        // ($q_full: its value, then the status)
        let nvals = nout + (op == Q::Full) as usize;
        let outs: Vec<u32> = (0..nvals).map(|_| self.tmp(32)).collect();
        // outputs that the task leaves alone keep their variable's value
        for (a, &o) in args[nin..].iter().zip(&outs[(op == Q::Full) as usize..]) {
            let v = self.expr(a, sid, 32, true)?;
            self.emit(Instr::Copy { d: o, s: v, w: 32 });
        }
        let texp = self.texp(sid);
        self.emit(Instr::Sys(Box::new(rt::SysTask::StochQ { op, ins, outs: outs.clone(), texp })));
        for (a, &o) in args[nin..].iter().zip(&outs[(op == Q::Full) as usize..]) {
            self.store_value(&stmt::Lhs::Expr(a, sid), o, 32, rt::StoreMode::Blocking)?;
        }
        Ok(if op == Q::Full { outs[0] } else { NONE })
    }

    /// File input functions; returns the slot of the 32-bit result.
    pub(crate) fn file_read(&mut self, name: &str, args: &[Expr], sid: usize) -> R<u32> {
        use rt::FileRead as F;
        let min = match name {
            "$fgetc" | "$feof" | "$ftell" | "$rewind" => 1,
            "$fseek" => 3,
            _ => 2,
        };
        if args.len() < min {
            return self.err(format!("{name} needs {min} arguments"));
        }
        let fd_at = |me: &mut Self, i: usize| -> R<(u32, u32)> { Ok((me.expr(&args[i], sid, 32, false)?, 32)) };
        let scope = self.scopes[sid].name.clone();
        let d = self.tmp(32);
        let loc = self.loc().to_string();
        let sys = |kind, src| Instr::Sys(Box::new(rt::SysTask::FileRead { kind, d, src, scope: scope.clone(), loc: loc.clone() }));
        match name {
            "$fgetc" | "$feof" | "$ftell" | "$rewind" => {
                let src = fd_at(self, 0)?;
                let kind = match name {
                    "$fgetc" => F::Getc,
                    "$feof" => F::Eof,
                    "$ftell" => F::Tell,
                    _ => F::Rewind,
                };
                self.emit(sys(kind, src));
            }
            "$ungetc" => {
                let c = self.expr(&args[0], sid, 32, false)?;
                let src = fd_at(self, 1)?;
                self.emit(sys(F::Ungetc { c }, src));
            }
            "$fseek" => {
                let src = fd_at(self, 0)?;
                let off = self.expr(&args[1], sid, 32, true)?;
                let op = self.expr(&args[2], sid, 32, false)?;
                self.emit(sys(F::Seek { off, op }, src));
            }
            "$fread" => {
                let src = fd_at(self, 1)?;
                if let Some(sig) = self.array_of(&args[0], sid) {
                    // (an empty argument, `$fread(mem, fd, , n)`, is left out)
                    let mut opt = |i: usize| -> R<Option<(u32, u32)>> {
                        match args.get(i) {
                            None => Ok(None),
                            Some(Expr { kind: ExprKind::Str(s), .. }) if s.is_empty() => Ok(None),
                            Some(e) => Ok(Some((self.expr(e, sid, 32, true)?, 32))),
                        }
                    };
                    let (start, count) = (opt(2)?, opt(3)?);
                    self.emit(sys(F::FreadMem { sig, start, count }, src));
                } else {
                    if args.len() > 2 {
                        return self.err("$fread: a start or count needs an array");
                    }
                    let t = self.type_of(&args[0], sid)?;
                    if t.is_real() || t.is_str() {
                        return self.err("$fread needs an integral variable or an array");
                    }
                    let vw = t.width();
                    let val = self.expr(&args[0], sid, vw, false)?;
                    // (a copy: the bytes read go in place of the variable's bits)
                    let v = self.tmp(vw);
                    self.emit(Instr::Copy { d: v, s: val, w: vw });
                    let val = v;
                    self.emit(sys(F::Fread { val, w: vw }, src));
                    let jz = self.emit(Instr::Jz { c: d, w: 32, to: 0 });
                    self.store_value(&stmt::Lhs::Expr(&args[0], sid), val, vw, rt::StoreMode::Blocking)?;
                    let h = self.here();
                    self.patch(jz, h);
                }
            }
            "$ferror" => {
                let src = fd_at(self, 0)?;
                let t = self.type_of(&args[1], sid)?;
                let vw = t.width();
                let val = self.tmp(vw.max(64));
                self.emit(sys(F::Error { val, w: if t.is_str() { 0 } else { vw } }, src));
                self.store_value(&stmt::Lhs::Expr(&args[1], sid), val, vw, rt::StoreMode::Blocking)?;
            }
            "$fgets" => {
                let t = self.type_of(&args[0], sid)?;
                let vw = t.width();
                let val = self.tmp(vw.max(64));
                let src = fd_at(self, 1)?;
                // (into a string: the whole line, w 0)
                self.emit(sys(F::Gets { val, w: if t.is_str() { 0 } else { vw } }, src));
                let jz = self.emit(Instr::Jz { c: d, w: 32, to: 0 });
                self.store_value(&stmt::Lhs::Expr(&args[0], sid), val, vw, rt::StoreMode::Blocking)?;
                let h = self.here();
                self.patch(jz, h);
            }
            _ => {
                // $fscanf(fd, fmt, vars...) / $sscanf(str, fmt, vars...)
                let string = name == "$sscanf";
                let src = if string {
                    let (s, w, _) = self.self_expr(&args[0], sid)?;
                    (s, w)
                } else {
                    fd_at(self, 0)?
                };
                let Some(f) = args.get(1) else {
                    return self.err(format!("{name} needs a format"));
                };
                let fmt = self.file_name(f, sid)?;
                let mut outs = Vec::new();
                for v in &args[2..] {
                    let t = self.type_of(v, sid)?;
                    let (real, w) = (t.is_real(), t.width());
                    let val = self.tmp(w);
                    let ok = self.tmp(1);
                    outs.push(rt::ScanOut { val, w, real, str: t.is_str(), ok });
                }
                self.emit(sys(F::Scan { string, fmt, outs: outs.clone() }, src));
                // assign the variables that got a value
                for (v, o) in args[2..].iter().zip(&outs) {
                    let jz = self.emit(Instr::Jz { c: o.ok, w: 1, to: 0 });
                    self.store_value(&stmt::Lhs::Expr(v, sid), o.val, o.w, rt::StoreMode::Blocking)?;
                    let h = self.here();
                    self.patch(jz, h);
                }
            }
        }
        Ok(d)
    }

    /// Compile a system function call into a `w`-bit value.
    fn sys_func(&mut self, name: &str, args: &[Expr], sid: usize, w: u32, s: bool) -> R<u32> {
        match name {
            "$time" | "$stime" | "$__ticks" => {
                let d = self.tmp(64);
                // $__ticks: the simulation time in ticks of the precision
                let e = if name == "$__ticks" { 0 } else { self.texp(sid) };
                self.emit(Instr::SysF { f: SysFn::Time(e), d });
                let own = if name == "$stime" { 32 } else { 64 };
                let d = self.resize(d, 64, own, false);
                Ok(self.resize(d, own, w, false))
            }
            // the `std::process` class (std.sv): the running process's id, a process's state
            "$__process_self" => {
                let d = self.tmp(64);
                self.emit(Instr::Proc { op: rt::ProcOp::Self_, d, a: NONE });
                Ok(self.resize(d, 64, w, false))
            }
            "$__process_status" => {
                let Some(id) = args.first() else { return self.err("$__process_status needs a process") };
                let a = self.expr(id, sid, 64, false)?;
                let d = self.tmp(32);
                self.emit(Instr::Proc { op: rt::ProcOp::Status, d, a });
                Ok(self.resize(d, 32, w, false))
            }
            "$random" | "$urandom" => {
                let d = self.tmp(32);
                let f = match args.first().map(|a| &a.kind) {
                    Some(ExprKind::Ident(n)) => match self.lookup(n, sid) {
                        Some(Sym::Sig(sg)) if name == "$random" => SysFn::RandomSeed(sg),
                        Some(Sym::Sig(sg)) => SysFn::UrandomSeed(sg),
                        _ => return self.err(format!("{name} seed must be a variable")),
                    },
                    _ => {
                        if name == "$random" {
                            SysFn::Random
                        } else {
                            SysFn::Urandom
                        }
                    }
                };
                self.emit(Instr::SysF { f, d });
                Ok(self.resize(d, 32, w, s))
            }
            "$dist_uniform" | "$dist_normal" | "$dist_exponential" | "$dist_poisson" | "$dist_chi_square" | "$dist_t" | "$dist_erlang" => {
                let (kind, n) = match name {
                    "$dist_uniform" => (rt::Dist::Uniform, 3),
                    "$dist_normal" => (rt::Dist::Normal, 3),
                    "$dist_exponential" => (rt::Dist::Exponential, 2),
                    "$dist_poisson" => (rt::Dist::Poisson, 2),
                    "$dist_chi_square" => (rt::Dist::ChiSquare, 2),
                    "$dist_t" => (rt::Dist::T, 2),
                    _ => (rt::Dist::Erlang, 3),
                };
                if args.len() != n {
                    return self.err(format!("{name} takes {n} arguments"));
                }
                // (IEEE 1800-2017 20.15: the seed is an inout argument, an integer variable)
                let seed = match &args[0].kind {
                    ExprKind::Ident(v) => match self.lookup(v, sid) {
                        Some(Sym::Sig(sg)) if self.sig(sg).depth == 0 && !self.sig_type(sg).is_real() && !matches!(self.sig_type(sg), Type::Str | Type::Class(_) | Type::Dyn { .. }) => sg,
                        _ => return self.err(format!("the seed of {name} must be an integral variable")),
                    },
                    _ => return self.err(format!("the seed of {name} must be an integral variable")),
                };
                let a = self.expr(&args[1], sid, 32, true)?;
                let a = {
                    // keep it: the second argument's evaluation may reuse scratch slots
                    let k = self.ptmp(32);
                    self.emit(Instr::Copy { d: k, s: a, w: 32 });
                    k
                };
                let b = if n == 3 { self.expr(&args[2], sid, 32, true)? } else { NONE };
                let d = self.tmp(32);
                self.emit(Instr::SysF { f: SysFn::Dist { kind, seed, a, b }, d });
                Ok(self.resize(d, 32, w, s))
            }
            "$urandom_range" => {
                let Some(max) = args.first() else { return self.err("$urandom_range needs a maximum") };
                let a = self.expr(max, sid, 32, false)?;
                let a = {
                    // keep it: the minimum's evaluation may reuse scratch slots
                    let k = self.tmp(32);
                    self.emit(Instr::Copy { d: k, s: a, w: 32 });
                    k
                };
                let b = match args.get(1) {
                    Some(e) => self.expr(e, sid, 32, false)?,
                    None => self.const_slot(&Const::from_i64(0, 32, false)),
                };
                let d = self.tmp(32);
                self.emit(Instr::SysF { f: SysFn::UrandomRange(a, b), d });
                Ok(self.resize(d, 32, w, s))
            }
            "$signed" | "$unsigned" => {
                // (IEEE 1800-2017 11.7: an integral argument)
                if self.type_of(&args[0], sid)?.is_real() {
                    return self.err(format!("the argument of {name} is real; it must be integral"));
                }
                let (v, vw, _) = self.self_expr(&args[0], sid)?;
                Ok(self.resize(v, vw, w, s))
            }
            "$__str" => self.expr(&args[0], sid, w, s),
            // any bit x or z: the reduction xor is x exactly then
            "$isunknown" => {
                let Some(a) = args.first() else { return self.err("$isunknown needs an argument") };
                let x = ExprKind::Num(ferrooxide_front::ast::Number { size: Some(1), signed: false, base: 2, based: true, digits: "x".into(), fill: false });
                let e = ExprKind::Binary(BinOp::CaseEq, Box::new(ExprKind::Unary(UnOp::RedXor, Box::new(a.clone())).into()), Box::new(x.into())).into();
                self.expr(&e, sid, w, s)
            }
            "$countones" | "$onehot" | "$onehot0" => {
                let Some(a) = args.first() else { return self.err(format!("{name} needs an argument")) };
                let (v, vw, _) = self.self_expr(a, sid)?;
                let (mode, ow) = match name { "$countones" => (0, 32), "$onehot" => (1, 1), _ => (2, 1) };
                let d = self.tmp(ow);
                self.emit(Instr::Ones { d, s: v, w: vw, mode });
                Ok(self.resize(d, ow, w, false))
            }
            // array queries (IEEE 1800-2017 20.7)
            "$left" | "$right" | "$low" | "$high" | "$size" | "$increment" | "$dimensions" | "$unpacked_dimensions" => {
                let Some(a) = args.first() else { return self.err(format!("{name} needs an argument")) };
                if args.len() > 2 {
                    return self.err(format!("{name} takes an array and a dimension"));
                }
                let k = match args.get(1) {
                    Some(d) if !self.is_const_expr(d, sid) => return self.err(format!("{name}: the dimension must be a constant")),
                    Some(d) => self.const_int(d, sid)?,
                    None => 1,
                };
                // fixed-size unpacked and packed dimensions, from the declared types
                if let Some((dims, nun)) = self.query_dims(a, sid)? {
                    let v = match name {
                        "$dimensions" => Some(dims.len() as i64),
                        "$unpacked_dimensions" => Some(nun as i64),
                        _ => (k >= 1).then(|| dims.get(k as usize - 1)).flatten().map(|&(l, r)| match name {
                            "$left" => l,
                            "$right" => r,
                            "$low" => l.min(r),
                            "$high" => l.max(r),
                            "$size" => (l - r).abs() + 1,
                            _ => if l >= r { 1 } else { -1 },
                        }),
                    };
                    // (a dimension out of range: x, 20.7)
                    return Ok(match v {
                        Some(v) => self.const_slot(&Const::from_i64(v, w, s)),
                        None => self.const_slot(&Const::fill('x', w)),
                    });
                }
                // the size of a string: its length
                if name == "$size" && k == 1 && matches!(self.type_of(a, sid)?, Type::Str) {
                    let len: Expr = match &a.kind {
                        ExprKind::Ident(n) => ExprKind::Call(format!("{n}.len"), vec![]).into(),
                        _ => ExprKind::MethodCall(Box::new(a.clone()), "len".into(), vec![]).into(),
                    };
                    return self.expr(&len, sid, w, s);
                }
                if k != 1 {
                    return self.err(format!("{name}: the dimension is out of range"));
                }
                // a queue or dynamic array: [0:size-1] at run time
                if let Type::Dyn { .. } = self.type_of(a, sid)? {
                    let size = match &a.kind {
                        ExprKind::Ident(n) => ExprKind::Call(format!("{n}.size"), vec![]),
                        ExprKind::Hier(p) => ExprKind::Call(format!("{}.size", p.join(".")), vec![]),
                        // (a property, an element of an array of arrays)
                        ExprKind::Member(..) | ExprKind::Index(..) => ExprKind::MethodCall(Box::new(a.clone()), "size".into(), vec![]),
                        _ => return self.err(format!("{name} of this array is not supported")),
                    };
                    let last = ExprKind::Binary(BinOp::Sub, Box::new(size.clone().into()), Box::new(ExprKind::Num(ferrooxide_front::ast::dec(1)).into()));
                    let zero = ExprKind::Num(ferrooxide_front::ast::dec(0));
                    let e = match name {
                        "$size" => size,
                        "$left" | "$low" => zero,
                        "$right" | "$high" => last,
                        "$increment" => ExprKind::Unary(ferrooxide_front::ast::UnOp::Neg, Box::new(ExprKind::Num(ferrooxide_front::ast::dec(1)).into())),
                        "$dimensions" | "$unpacked_dimensions" => {
                            return self.err(format!("{name} of a queue or dynamic array is not supported"));
                        }
                        _ => unreachable!(),
                    };
                    return self.expr(&e.into(), sid, w, s);
                }
                let range = match &a.kind {
                    ExprKind::Ident(n) => self.param_range(n, sid),
                    _ => None,
                };
                let (l, r) = match range {
                    Some(lr) => lr,
                    None => (self.type_of(a, sid)?.width() as i64 - 1, 0),
                };
                let v = match name {
                    "$left" => l,
                    "$right" => r,
                    "$low" => l.min(r),
                    "$high" => l.max(r),
                    "$size" => (l - r).abs() + 1,
                    "$increment" => if l >= r { 1 } else { -1 },
                    "$dimensions" => 1,
                    _ => 0,
                };
                Ok(self.const_slot(&Const::from_i64(v, w, s)))
            }
            "$countbits" => {
                if args.len() < 2 {
                    return self.err("$countbits needs an expression and at least one control bit");
                }
                let (v, vw, _) = self.self_expr(&args[0], sid)?;
                let mut ctl = Vec::new();
                for c in &args[1..] {
                    ctl.push(self.self_expr(c, sid)?.0);
                }
                let d = self.tmp(32);
                self.emit(Instr::CountBits { d, s: v, w: vw, ctl: ctl.into_boxed_slice() });
                Ok(self.resize(d, 32, w, false))
            }
            "$q_full" => {
                let d = self.stoch_q(name, args, sid)?;
                Ok(self.resize(d, 32, w, true))
            }
            "$isunbounded" => {
                let [a] = args else { return self.err("$isunbounded needs one argument") };
                let u = self.is_unbounded(a, sid);
                if !u && !self.is_const(a, sid) {
                    return self.err("the argument of $isunbounded must be a constant expression");
                }
                Ok(self.const_slot(&Const::from_i64(u as i64, w, false)))
            }
            "$clog2" => {
                let (v, vw, _) = self.self_expr(&args[0], sid)?;
                let d = self.tmp(32);
                self.emit(Instr::Clog2 { d, s: v, w: vw });
                Ok(self.resize(d, 32, w, false))
            }
            "$bits" => {
                // a type (IEEE 1800-2017 20.6.2: a bit-stream type, 6.24.3)
                if let Some(ExprKind::Type(t)) = args.first().map(|a| &a.kind) {
                    let r = self.expr_dt(t, sid)?;
                    if matches!(r.ty, Type::Real | Type::Event) {
                        return self.err("$bits of a real or event type (not a bit-stream type)");
                    }
                    let n: i64 = r.unpacked.iter().map(|(a, b)| (a - b).abs() + 1).product();
                    return Ok(self.const_slot(&Const::from_i64(n * r.packed.width(), w, false)));
                }
                // a type parameter
                if let Some(ExprKind::Ident(n)) = args.first().map(|a| &a.kind) {
                    if let Some(Sym::Type(t)) = self.lookup(n, sid) {
                        if let Some(e) = &t.error {
                            return self.err(e.to_string());
                        }
                        let bw = t.bits();
                        return Ok(self.const_slot(&Const::from_i64(bw, w, false)));
                    }
                }
                // a concatenation: the sum of its elements' (also of names declared after a
                // parameter whose value asks)
                if let Some(ExprKind::Concat(v) | ExprKind::Repl(_, v)) = args.first().map(|a| &a.kind) {
                    let mut n = 0;
                    for x in v {
                        n += self.const_int(&Expr::new(ExprKind::SysCall("$bits".into(), vec![x.clone()]), x.line), sid)?;
                    }
                    if let Some(ExprKind::Repl(k, _)) = args.first().map(|a| &a.kind) {
                        n *= self.const_int(k, sid)?;
                    }
                    return Ok(self.const_slot(&Const::from_i64(n, w, false)));
                }
                // a fixed-size array or a vector (also one declared after a parameter whose
                // value asks): the bits of all its dimensions
                let later_m = self.later_members(&args[0], sid);
                let a = later_m.as_ref().unwrap_or(&args[0]);
                let mut root = a;
                while let ExprKind::Member(x, _) | ExprKind::Index(x, _) = &root.kind {
                    root = x;
                }
                let later = matches!(&root.kind, ExprKind::Ident(n) if self.lookup(n, sid).is_none());
                if later || matches!(self.type_of(a, sid)?, Type::Vec { .. }) {
                    if let Some((dims, _)) = self.query_dims(a, sid)? {
                        let n: i64 = dims.iter().map(|(l, r)| (l - r).abs() + 1).product();
                        return Ok(self.const_slot(&Const::from_i64(n, w, false)));
                    }
                }
                let t = self.type_of(a, sid)?;
                // (IEEE 1800-2017 20.6.2: of a bit-stream type, 6.24.3)
                if matches!(t, Type::Real | Type::Event) {
                    return self.err("$bits of a real or event value (not a bit-stream type)");
                }
                let (bw, _) = t.ws();
                Ok(self.const_slot(&Const::from_i64(bw as i64, w, false)))
            }
            "$fopen" => {
                let file = match args.first() {
                    Some(e) => self.file_name(e, sid)?,
                    None => return self.err("$fopen needs a file name"),
                };
                let mode = match args.get(1).map(|a| &a.kind) {
                    Some(ExprKind::Str(m)) => m.clone(),
                    Some(_) => return self.err("$fopen mode must be a string literal"),
                    // no mode: a multichannel descriptor
                    None => String::new(),
                };
                let d = self.tmp(32);
                self.emit(Instr::Sys(Box::new(rt::SysTask::FOpen { d, dw: 32, file, mode })));
                Ok(self.resize(d, 32, w, false))
            }
            "$test$plusargs" => {
                let Some(p) = args.first() else {
                    return self.err("$test$plusargs needs a string");
                };
                let prefix = self.file_name(p, sid)?;
                let d = self.tmp(1);
                self.emit(Instr::Sys(Box::new(rt::SysTask::TestPlusargs { d, prefix })));
                Ok(self.resize(d, 1, w, false))
            }
            "$value$plusargs" => {
                let (Some(f), Some(var)) = (args.first(), args.get(1)) else {
                    return self.err("$value$plusargs needs a format string and a variable");
                };
                if matches!(&f.kind, ExprKind::Str(s) if !s.contains('%')) {
                    return self.err("$value$plusargs format has no conversion");
                }
                let fmt = self.file_name(f, sid)?;
                let t = self.type_of(var, sid)?;
                let (real, vw) = (t.is_real(), t.width());
                let val = self.tmp(vw);
                let d = self.tmp(1);
                // (a string variable gets the text as it is)
                let rw = if t == Type::Str { 0 } else { vw };
                self.emit(Instr::Sys(Box::new(rt::SysTask::ValuePlusargs { d, fmt, val, w: rw, real })));
                // assign the variable only when the plusarg was found
                let jz = self.emit(Instr::Jz { c: d, w: 1, to: 0 });
                self.store_value(&stmt::Lhs::Expr(var, sid), val, vw, rt::StoreMode::Blocking)?;
                let h = self.here();
                self.patch(jz, h);
                Ok(self.resize(d, 1, w, false))
            }
            "$cast" => {
                let ok = self.dyn_cast(args, sid)?;
                Ok(self.resize(ok, 1, w, false))
            }
            "$fgetc" | "$ungetc" | "$fgets" | "$fread" | "$ferror" | "$feof" | "$ftell" | "$fseek" | "$rewind" | "$fscanf" | "$sscanf" => {
                let d = self.file_read(name, args, sid)?;
                Ok(self.resize(d, 32, w, true))
            }
            "$rtoi" => {
                let v = self.rexpr(&args[0], sid)?;
                let d = self.tmp(32);
                self.emit(Instr::RToI { d, s: v, w: 32, trunc: true });
                Ok(self.resize(d, 32, w, true))
            }
            "$shortrealtobits" => {
                let [a] = args else { return self.err("$shortrealtobits takes one argument") };
                let v = self.rexpr(a, sid)?;
                let d = self.tmp(64);
                self.emit(Instr::RBin { op: rt::RealOp::ToShortBits, d, a: v, b: v });
                Ok(self.resize(d, 32, w, false))
            }
            "$realtobits" => {
                let v = self.rexpr(&args[0], sid)?;
                let d = self.tmp(64);
                self.emit(Instr::Copy { d, s: v, w: 64 });
                Ok(self.resize(d, 64, w, false))
            }
            // (internal) `$__tag_check(other, v, m)`: `v`, a member `m` of a tagged union; when
            // `other` (the tag names another member) a run-time error first
            "$__tag_check" => {
                let [c, v, Expr { kind: ExprKind::Str(m), .. }] = args else { unreachable!() };
                let (cv, cw) = self.truth(c, sid)?;
                let ok = self.emit(Instr::Jz { c: cv, w: cw, to: 0 });
                let scope = self.scopes[sid].name.clone();
                let msg = format!("ERROR: {}: member '{m}' of a tagged union is read while the tag is another member\n       Time: %0d  Scope: %m", self.loc().replace('%', "%%"));
                let a = [Some(ExprKind::Str(msg).into()), Some(ExprKind::SysCall("$__ticks".into(), Vec::new()).into())];
                let fa = self.fmt_args(&a, sid)?;
                let texp = self.texp(sid);
                self.emit(Instr::Sys(Box::new(rt::SysTask::Display { nl: true, args: fa, scope, fd: None, texp, radix: 'd' })));
                self.emit(Instr::Sys(Box::new(rt::SysTask::Finish { loc: String::new(), stop: false, fatal: true })));
                let h = self.here();
                self.patch(ok, h);
                self.expr(v, sid, w, s)
            }
            // (internal: the handle of a new array of the value, for an array member in an
            // assignment pattern; the second argument indexes its type in `Sigs::nested`)
            "$__dynbits" => {
                let ExprKind::Num(n) = &args[1].kind else { unreachable!() };
                let (kind, elem) = self.sigs.nested[n.digits.parse::<usize>().unwrap()];
                let h = self.dyn_owned(&args[0], kind, elem, sid)?;
                Ok(self.resize(h, 64, w, false))
            }
            // (internal: a string's handle, for a string member in an assignment pattern)
            "$__strbits" => {
                let h = self.str_expr(&args[0], sid)?;
                Ok(self.resize(h, 64, w, false))
            }
            n => match rt::vpi::systf(n) {
                Some(info) => {
                    let a: Vec<Option<Expr>> = args.iter().cloned().map(Some).collect();
                    let r = self.vpi_systf_call(n, info, &a, true, sid)?.unwrap();
                    Ok(self.resize(r.slot, r.width, w, r.signed && s))
                }
                None => self.err(format!("unsupported system function '{name}'")),
            },
        }
    }

    /// `$cast(dest, src)` (IEEE 1800-2017 6.24.2, 8.16): assigns src to dest when the value
    /// fits dest's type — an enum target takes only the values of its constants, a class
    /// handle only null or an object of its class or a derived one; any other target takes
    /// src converted as by a cast. The slot of the 1-bit outcome (dest is unchanged on 0).
    pub(crate) fn dyn_cast(&mut self, args: &[Expr], sid: usize) -> R<u32> {
        let [dest, src] = args else { return self.err("$cast needs a destination and a source") };
        let one = self.const_slot(&Const::from_i64(1, 1, false));
        let ty = self.type_of(dest, sid)?;
        // the outcome, and the value to store (none: assign src as a whole)
        let (ok, v) = if let Type::Class(c) = ty {
            let Type::Class(x) = self.type_of(src, sid)? else {
                return self.err("$cast of a value that is not an object to a class handle");
            };
            if x == NONE || self.derives(x, c) {
                (one, None)
            } else {
                // a downcast: the object's class at run time is c or one derived from it
                let h = self.handle_value(src, sid)?;
                let cls = self.tmp(32);
                self.emit(Instr::Obj { op: rt::ObjOp::Class, d: cls, a: h, b: NONE, off: 0, w: 0 });
                let mut any = self.tmp(1);
                let null = self.const_slot(&Const::from_i64(u32::MAX as i64, 32, false));
                self.emit(Instr::Cmp { op: rt::CmpOp::Eq, d: any, a: cls, b: null, w: 32 });
                for d in 0..self.classes.list.len() as u32 {
                    if self.derives(d, c) {
                        let k = self.const_slot(&Const::from_i64(d as i64, 32, false));
                        let e = self.tmp(1);
                        self.emit(Instr::Cmp { op: rt::CmpOp::Eq, d: e, a: cls, b: k, w: 32 });
                        let o = self.tmp(1);
                        self.emit(Instr::Bin { op: rt::BinOp::Or, d: o, a: any, b: e, w: 1 });
                        any = o;
                    }
                }
                (any, Some((h, 64)))
            }
        } else if let crate::enums::EnumOf::Id(id) = self.enum_of(dest, sid)? {
            let vals = self.enum_values(id);
            let w = ty.width();
            let v = self.value_for(src, sid, w, ty, None)?;
            let mut any = self.tmp(1);
            let zero = self.const_slot(&Const::zero(1));
            self.emit(Instr::Copy { d: any, s: zero, w: 1 });
            for k in vals {
                let k = self.const_slot(&k.resize(w, false));
                let e = self.tmp(1);
                self.emit(Instr::Cmp { op: rt::CmpOp::CaseEq, d: e, a: v, b: k, w });
                let o = self.tmp(1);
                self.emit(Instr::Bin { op: rt::BinOp::Or, d: o, a: any, b: e, w: 1 });
                any = o;
            }
            (any, Some((v, w)))
        } else {
            (one, None)
        };
        let skip = self.emit(Instr::Jz { c: ok, w: 1, to: 0 });
        match v {
            Some((v, w)) => self.store_value(&stmt::Lhs::Expr(dest, sid), v, w, rt::StoreMode::Blocking)?,
            None => {
                let st = Stmt::Assign { lhs: dest.clone(), rhs: src.clone(), nonblocking: false, timing: None, line: self.line };
                self.stmt(&st, sid)?;
            }
        }
        let h = self.here();
        self.patch(skip, h);
        Ok(ok)
    }

    // ------------------------------------------------------------------ real numbers
    /// Compile an expression as a real value: slot holding f64 bits (unknown word 0).
    pub(crate) fn rexpr(&mut self, e: &Expr, sid: usize) -> R<u32> {
        self.at(e.line, |c| c.rexpr_here(e, sid))
    }

    /// (`rexpr`, at the expression's location)
    fn rexpr_here(&mut self, e: &Expr, sid: usize) -> R<u32> {
        if let Some(x) = self.type_cast(e, sid)? {
            return self.rexpr(&x, sid);
        }
        if let Some(n) = self.md_norm(e, sid) {
            return self.rexpr(&n, sid);
        }
        if let Some(x) = self.sampled_call(e, sid)? {
            return self.rexpr(&x, sid);
        }
        if let ExprKind::IncDec { prefix, inc, e: t } = &e.kind {
            if self.type_of(t, sid)?.is_real() {
                return self.inc_dec(*prefix, *inc, t, sid, true);
            }
        }
        if let ExprKind::AssignExpr { lhs, rhs } = &e.kind {
            if self.type_of(lhs, sid)?.is_real() {
                self.assign_expr(lhs, rhs, sid)?;
                let r = self.rexpr(lhs, sid)?;
                let d = self.tmp(64);
                self.emit(Instr::Copy { d, s: r, w: 64 });
                return Ok(d);
            }
        }
        if !self.type_of(e, sid)?.is_real() {
            let (s, w, signed) = self.self_expr(e, sid)?;
            let d = self.tmp(64);
            self.emit(Instr::IToR { d, s, w, signed });
            return Ok(d);
        }
        // a real element of a queue or dynamic array, a real property of an object
        if self.sigs.has_dyn {
            if let Some((v, _)) = self.dyn_value(e, sid)? {
                return Ok(v);
            }
        }
        if !self.classes.list.is_empty() {
            if let Some((v, _)) = self.obj_value(e, sid)? {
                return Ok(v);
            }
        }
        let rconst = |c: &mut Self, r: f64| c.const_slot(&Const { w: 64, signed: false, a: vec![r.to_bits()], b: vec![0] });
        if let ExprKind::Call(name, args) = &e.kind {
            if let Some((base, m)) = self.str_method(name, sid) {
                return self.str_method_call(&base, m, args, sid);
            }
        }
        match &e.kind {
            ExprKind::Real(r) => Ok(rconst(self, *r)),
            ExprKind::Ident(_) | ExprKind::Hier(_) => match self.resolve_base(e, sid)? {
                Some(Base::Sig(s)) => Ok(self.sig(s).slot),
                Some(Base::Real(r)) => Ok(rconst(self, r)),
                _ => self.err("not a real value"),
            },
            ExprKind::Index(a, i) => {
                let arr = self.array_of(a, sid).unwrap();
                let info = self.sig(arr).clone();
                if self.is_const(i, sid) {
                    let e = self.const_index(i, sid)?.map_or(-1, |v| v - info.arr_lo);
                    if e >= 0 && e < info.depth as i64 && !info.sparse {
                        return Ok(info.slot + e as u32 * rt::words(64));
                    }
                    if e < 0 || e >= info.depth as i64 {
                        return Ok(rconst(self, 0.0));
                    }
                }
                let ix = self.index_of(i, sid, false, -info.arr_lo)?;
                let d = self.tmp(64);
                self.emit(Instr::ArrRead { d, sig: arr, ix });
                Ok(d)
            }
            ExprKind::Unary(UnOp::Plus, a) => self.rexpr(a, sid),
            ExprKind::Unary(_, a) => {
                let v = self.rexpr(a, sid)?;
                let d = self.tmp(64);
                self.emit(Instr::RNeg { d, s: v });
                Ok(d)
            }
            ExprKind::Binary(op, a, b) => {
                let (va, vb) = (self.rexpr(a, sid)?, self.rexpr(b, sid)?);
                let rop = match op {
                    B::Add => rt::RealOp::Add,
                    B::Sub => rt::RealOp::Sub,
                    B::Mul => rt::RealOp::Mul,
                    B::Div => rt::RealOp::Div,
                    _ => rt::RealOp::Pow,
                };
                let d = self.tmp(64);
                self.emit(Instr::RBin { op: rop, d, a: va, b: vb });
                Ok(d)
            }
            ExprKind::Cond(c, t, f) => {
                let (cv, cw) = self.truth(c, sid)?;
                let (tv, fv) = (self.rexpr(t, sid)?, self.rexpr(f, sid)?);
                let d = self.tmp(64);
                self.emit(Instr::Mux { d, c: cv, cw, t: tv, f: fv, w: 64 });
                Ok(d)
            }
            ExprKind::Call(name, args) => {
                let (slot, _, _) = self.call(name, args, sid, false)?;
                let d = self.tmp(64);
                self.emit(Instr::Copy { d, s: slot.unwrap(), w: 64 });
                Ok(d)
            }
            ExprKind::SysCall(name, args) => match name.as_str() {
                "$realtime" => {
                    let d = self.tmp(64);
                    let e = self.texp(sid);
                    self.emit(Instr::SysF { f: SysFn::RealTime(e), d });
                    Ok(d)
                }
                "$sqrt" | "$ln" | "$log10" | "$exp" | "$floor" | "$ceil" | "$sin" | "$cos" | "$tan" | "$asin" | "$acos" | "$atan" | "$sinh" | "$cosh" | "$tanh" | "$asinh" | "$acosh" | "$atanh" | "$atan2" | "$hypot" | "$pow" => {
                    let op = match name.as_str() {
                        "$sqrt" => rt::RealOp::Sqrt,
                        "$ln" => rt::RealOp::Ln,
                        "$log10" => rt::RealOp::Log10,
                        "$exp" => rt::RealOp::Exp,
                        "$floor" => rt::RealOp::Floor,
                        "$ceil" => rt::RealOp::Ceil,
                        "$sin" => rt::RealOp::Sin,
                        "$cos" => rt::RealOp::Cos,
                        "$tan" => rt::RealOp::Tan,
                        "$asin" => rt::RealOp::Asin,
                        "$acos" => rt::RealOp::Acos,
                        "$atan" => rt::RealOp::Atan,
                        "$sinh" => rt::RealOp::Sinh,
                        "$cosh" => rt::RealOp::Cosh,
                        "$tanh" => rt::RealOp::Tanh,
                        "$asinh" => rt::RealOp::Asinh,
                        "$acosh" => rt::RealOp::Acosh,
                        "$atanh" => rt::RealOp::Atanh,
                        "$atan2" => rt::RealOp::Atan2,
                        "$hypot" => rt::RealOp::Hypot,
                        "$pow" => rt::RealOp::Pow,
                        _ => unreachable!(),
                    };
                    let two = matches!(op, rt::RealOp::Atan2 | rt::RealOp::Hypot | rt::RealOp::Pow);
                    if args.len() != 1 + two as usize {
                        return self.err(format!("{name} needs {} argument(s)", 1 + two as usize));
                    }
                    let a = self.rexpr(&args[0], sid)?;
                    let a = {
                        // keep it while the second argument is evaluated
                        let k = self.tmp(64);
                        self.emit(Instr::Copy { d: k, s: a, w: 64 });
                        k
                    };
                    let b = if two { self.rexpr(&args[1], sid)? } else { a };
                    let d = self.tmp(64);
                    self.emit(Instr::RBin { op, d, a, b });
                    Ok(d)
                }
                // (a cast to real: a real stays as it is)
                "$__toreal" if self.type_of(&args[0], sid)?.is_real() => self.rexpr(&args[0], sid),
                "$itor" | "$__toreal" => {
                    let a = args.first().ok_or_else(|| self.mkerr("$itor needs an argument".into()))?;
                    let (s, w, signed) = self.self_expr(a, sid)?;
                    let d = self.tmp(64);
                    self.emit(Instr::IToR { d, s, w, signed });
                    Ok(d)
                }
                "$bitstoshortreal" => {
                    let [a] = args.as_slice() else { return self.err("$bitstoshortreal takes one argument") };
                    let v = self.expr(a, sid, 32, false)?;
                    let k = self.tmp(64);
                    self.emit(Instr::Copy { d: k, s: v, w: 32 });
                    let d = self.tmp(64);
                    self.emit(Instr::RBin { op: rt::RealOp::FromShortBits, d, a: k, b: k });
                    Ok(d)
                }
                n if rt::vpi::systf(n).is_some() => {
                    let info = rt::vpi::systf(n).unwrap();
                    let a: Vec<Option<Expr>> = args.iter().cloned().map(Some).collect();
                    // (a real function: integral results are converted before)
                    Ok(self.vpi_systf_call(n, info, &a, true, sid)?.unwrap().slot)
                }
                _ => {
                    // $bitstoreal
                    let a = args.first().ok_or_else(|| self.mkerr(format!("{name} needs an argument")))?;
                    let v = self.expr(a, sid, 64, false)?;
                    let d = self.tmp(64);
                    self.emit(Instr::Copy { d, s: v, w: 64 });
                    Ok(d)
                }
            },
            _ => self.err("unsupported real expression"),
        }
    }

    /// Evaluate a constant real expression at elaboration time.
    pub(crate) fn const_real(&mut self, e: &Expr, sid: usize) -> R<f64> {
        if let ExprKind::Real(r) = &e.kind {
            return Ok(*r);
        }
        self.code.pb.push(PState { proc: NONE, ..Default::default() });
        let r = self.rexpr(e, sid).and_then(|x| self.finish_subs().map(|_| x));
        let st = self.pop_pb();
        let slot = r?;
        if !st.code.is_empty() {
            if let Err(m) = rt::vm::eval_const(&st.code, &mut self.prog.mem, &self.prog.signals) {
                return self.err(m);
            }
        }
        Ok(f64::from_bits(self.prog.mem[slot as usize]))
    }

    /// The value for an assignment to a target of type `ty`, `lw` bits wide, with layout
    /// `layout` (for an assignment pattern).
    pub(crate) fn value_for(&mut self, rhs: &Expr, sid: usize, lw: u32, ty: Type, layout: Option<&Packed>) -> R<u32> {
        // (an array member's layout is its handle's: a pattern is the array's)
        let layout = layout.filter(|p| p.dyn_arr.is_none());
        let r = self.with_target(rhs, layout, sid)?;
        let rhs = r.as_ref().unwrap_or(rhs);
        match ty {
            Type::Real => self.rexpr(rhs, sid),
            Type::Str => self.str_expr(rhs, sid),
            Type::Dyn { kind, elem } => self.dyn_owned(rhs, kind, elem, sid),
            Type::Class(c) => self.handle_for(rhs, c, sid),
            Type::Event => self.event_value(rhs, sid),
            Type::Vec { .. } => self.rhs_value(rhs, sid, lw),
        }
    }

    /// A delay in the scope's time unit converted to simulation ticks (slot of a 64-bit value).
    pub(crate) fn delay_ticks(&mut self, d: &Expr, sid: usize) -> R<u32> {
        if let ExprKind::DelayList { delays, .. } = &d.kind {
            // (rise, fall, ...) where one delay is needed: the first
            return self.delay_ticks(&delays[0], sid);
        }
        let exp = self.texp(sid);
        // a real delay is rounded to the module's precision, then scaled to simulation ticks
        let sc = &self.scopes[sid];
        let to_prec = (sc.tunit - sc.tprec).clamp(0, 18) as u8;
        let post = (sc.tprec - self.gprec).clamp(0, 18) as u8;
        if self.type_of(d, sid)?.is_real() {
            if self.is_const(d, sid) {
                // a negative delay is a two's-complement time value (IEEE 1364-2005 9.7.1)
                let r = self.const_real(d, sid)? * 10f64.powi(to_prec as i32);
                let t = if r.is_finite() { r.round() as i64 } else { 0 };
                let t = t.wrapping_mul(10i64.pow(post as u32));
                return Ok(self.const_slot(&Const::from_i64(t, 64, false)));
            }
            let v = self.rexpr(d, sid)?;
            let t = self.tmp(64);
            self.emit(Instr::RToTicks { d: t, s: v, exp: to_prec, post });
            return Ok(t);
        }
        let v = self.expr(d, sid, 64, false)?;
        if exp == 0 {
            return Ok(v);
        }
        let k = self.const_slot(&Const::from_i64(10i64.pow(exp as u32), 64, false));
        let t = self.tmp(64);
        self.emit(Instr::Bin { op: rt::BinOp::Mul, d: t, a: v, b: k, w: 64 });
        Ok(t)
    }

    /// Rise, fall and turn-off delays (ticks) as one 192-bit value for `StoreMode::Inertial`;
    /// a missing turn-off delay is all ones (the runtime takes the smaller of rise and fall).
    pub(crate) fn delays3(&mut self, d: &Expr, sid: usize) -> R<u32> {
        let (ds, lsb_rule): (Vec<Expr>, bool) = match &d.kind {
            ExprKind::DelayList { delays, lsb_picks } => (delays.clone(), *lsb_picks),
            _ => (vec![d.clone()], false),
        };
        let out = self.tmp(256);
        let mut init = Const::zero(256);
        if lsb_rule {
            init.a[3] = 1;
        }
        let z = self.const_slot(&init);
        self.emit(Instr::Copy { d: out, s: z, w: 256 });
        for k in 0..3 {
            let t = match ds.get(k).or(if ds.len() == 1 { ds.first() } else { None }) {
                Some(e) => self.delay_ticks(e, sid)?,
                None => self.const_slot(&Const::from_i64(-1, 64, true)),
            };
            self.emit(Instr::Insert { d: out, dw: 256, s: t, sw: 64, off: 64 * k as u32 });
        }
        Ok(out)
    }

    /// A file name argument: a string literal, or a variable holding the characters.
    pub(crate) fn file_name(&mut self, e: &Expr, sid: usize) -> R<rt::FileName> {
        if let ExprKind::Str(s) = &e.kind {
            return Ok(rt::FileName::Lit(s.clone()));
        }
        if self.type_of(e, sid)?.is_str() {
            return Ok(rt::FileName::SVar { s: self.str_expr(e, sid)? });
        }
        let (s, w, _) = self.self_expr(e, sid)?;
        Ok(rt::FileName::Val { s, w })
    }
}
