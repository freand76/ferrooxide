//! The dimensions of a value for the array query functions (IEEE 1800-2017 20.7): its
//! fixed-size unpacked dimensions, then its packed ones, each (left, right), from the types
//! the compiler gave the signal, member or property.

use crate::resolve::Resolved;
use crate::types::{Leaf, Packed, Type};
use crate::*;

/// The packed dimensions of a value of layout `p`: a struct is one more dimension of its
/// whole width (IEEE 1800-2017 7.2.1).
pub(crate) fn packed_dims(p: &Packed) -> Dims {
    let mut d = p.dims.clone();
    if p.fields.is_some() {
        d.push((p.leaf_width() - 1, 0));
    }
    d
}

/// (left, right) of a dimension stored as (lowest index, size, descending).
fn left_right((lo, n, desc): UnpackedDim) -> (i64, i64) {
    let hi = lo + n as i64 - 1;
    if desc {
        (hi, lo)
    } else {
        (lo, hi)
    }
}

impl<'a> Compiler<'a> {
    /// The dimensions of `e`, unpacked first, and how many of them are unpacked; None where
    /// the types do not tell (a queue, dynamic or associative array, an expression).
    pub(crate) fn query_dims(&mut self, e: &Expr, sid: usize) -> R<Option<(Dims, usize)>> {
        if let Some(x) = self.later_members(e, sid) {
            return self.query_dims(&x, sid);
        }
        // (an array member of a struct: no bits of its handle)
        if matches!(self.member_type(e, sid), Some(Type::Dyn { .. })) {
            return Ok(None);
        }
        let mut base = e;
        let mut nidx = 0;
        while let ExprKind::Index(a, _) = &base.kind {
            base = a;
            nidx += 1;
        }
        let (mut unpacked, packed) = match &base.kind {
            // a variable not declared yet (in a parameter value): from its declaration
            ExprKind::Ident(n) if self.lookup(n, sid).is_none() => match self.later_decl_dims(n, sid)? {
                Some(d) => d,
                None => return Ok(None),
            },
            ExprKind::Ident(_) | ExprKind::Hier(_) => {
                let Some(crate::expr::Base::Sig(s)) = self.resolve_base(base, sid)? else { return Ok(None) };
                let ty = self.sig_type(s);
                let info = self.sig(s).clone();
                let unpacked = self.sig_unpacked(s);
                let packed = match ty {
                    Type::Vec { .. } => match (self.sigs.packed_dims.get(&s), self.layout(s)) {
                        (Some(d), _) => d.clone(),
                        (None, Some(l)) if l.fields.is_some() => packed_dims(&l),
                        (None, l) if info.width > 1 || l.as_ref().is_some_and(|l| !l.dims.is_empty()) => vec![(info.msb, info.lsb)],
                        _ => vec![],
                    },
                    // (a string's size is its length)
                    Type::Str if unpacked.len() <= nidx => return Ok(None),
                    Type::Real | Type::Str | Type::Event | Type::Class(_) => vec![],
                    _ => return Ok(None),
                };
                (unpacked, packed)
            }
            // a member of a variable declared later (a port, in a parameter value)
            ExprKind::Member(..) if nidx == 0 && self.later_member(e, sid)?.is_some() => {
                let p = self.later_member(e, sid)?.unwrap();
                return Ok(Some((packed_dims(&p), 0)));
            }
            // a property of an object
            ExprKind::Member(h, name) if matches!(self.type_of(h, sid)?, Type::Class(c) if c != NONE) => {
                let Type::Class(c) = self.type_of(h, sid)? else { unreachable!() };
                let p = self.prop(c, name)?;
                let unpacked = p.dims.iter().zip(&p.desc).map(|(&(lo, n), &d)| left_right((lo, n, d))).collect();
                if matches!(p.ty, Type::Dyn { .. }) {
                    return Ok(None);
                }
                let packed = match self.prop_packed(c, name)? {
                    Some(d) => d,
                    None => match (&p.layout, p.ty) {
                        (Some(l), _) => packed_dims(l),
                        (None, Type::Vec { w, .. }) if w > 1 => vec![(w as i64 - 1, 0)],
                        (None, _) => vec![],
                    },
                };
                (unpacked, packed)
            }
            // a member of a struct (or an element of a packed array in one)
            ExprKind::Member(..) => {
                let Some(Ok(w)) = self.struct_walk(e, sid, false) else { return Ok(None) };
                let Some(p) = w.ty else { return Ok(None) };
                return Ok(Some((packed_dims(&p), 0)));
            }
            _ => return Ok(None),
        };
        let nun = unpacked.len();
        unpacked.extend(packed);
        if nidx > unpacked.len() {
            return Ok(None);
        }
        unpacked.drain(..nidx);
        Ok(Some((unpacked, nun.saturating_sub(nidx))))
    }

    /// The (unpacked, packed) dimensions of integral variable `name` declared in generate
    /// scope `sid`, an enclosing one or the module, from its declaration.
    #[allow(clippy::type_complexity)]
    fn later_decl_dims(&mut self, name: &str, sid: usize) -> R<Option<(Dims, Dims)>> {
        let mut found = None;
        let mut s = Some(sid);
        while let Some(x) = s {
            let module = self.hier.scope_module.get(&x).map(|m| &m.items[..]);
            let lists = self.hier.scope_items.get(&x).into_iter().flatten().copied();
            found = module.into_iter().chain(lists).flat_map(|its| its.iter()).find_map(|it| match it {
                Item::Decl(d) => d.names.iter().find(|n| n.name == name).map(|n| (d, n)),
                _ => None,
            });
            // (not past the module)
            if found.is_some() || self.hier.scope_module.contains_key(&x) {
                break;
            }
            s = self.scopes[x].parent;
        }
        let Some((d, dl)) = found else { return Ok(None) };
        let t = self.decl_ty(d, sid)?;
        let full = self.full_declarator(&t, dl)?;
        if full.heap.is_some() {
            return Ok(None);
        }
        let mut unpacked = Vec::new();
        for (a, b) in &full.dims {
            unpacked.push((self.const_int(a, sid)?, self.const_int(b, sid)?));
        }
        // (integral values only)
        let Type::Vec { .. } = t.r.ty else { return Ok(None) };
        Ok(Some((unpacked, packed_dims(&t.r.packed))))
    }

    /// The packed dimensions of property `name` of class `c` (or a base class), from its
    /// declaration.
    fn prop_packed(&mut self, mut c: u32, name: &str) -> R<Option<Dims>> {
        loop {
            let ci = &self.classes.list[c as usize];
            let (decl, base, scope) = (ci.decl, ci.base, ci.scope);
            if let Some(d) = decl.props.iter().find(|d| d.names.iter().any(|n| n.name == name)) {
                let t = self.decl_ty(d, scope)?;
                return Ok(match t.r.ty {
                    Type::Vec { .. } => Some(packed_dims(&t.r.packed)),
                    _ => None,
                });
            }
            let Some(b) = base else { return Ok(None) };
            c = b;
        }
    }

    /// The fixed-size unpacked dimensions of signal `s`, (left, right) each.
    pub(crate) fn sig_unpacked(&self, s: u32) -> Dims {
        let info = self.sig(s);
        match self.sigs.md_dims.get(&s) {
            Some(d) => d.iter().map(|&d| left_right(d)).collect(),
            None if info.depth > 0 => vec![left_right((info.arr_lo, info.depth, self.sigs.desc_arrays.contains(&s)))],
            None => vec![],
        }
    }

    /// The type of `e` for `type(e)` and `$typename(e)` (IEEE 1800-2017 6.23, 20.6.1): a
    /// variable's (or an element's, a subarray's, a member's) declared type, otherwise the
    /// self-determined type of the expression.
    pub(crate) fn typeof_resolved(&mut self, e: &Expr, sid: usize) -> R<Resolved> {
        let mut v = e;
        // (also `v++`, `v = x`: the variable's type)
        while let ExprKind::IncDec { e, .. } | ExprKind::AssignExpr { lhs: e, .. } = &v.kind {
            v = e;
        }
        let mk = |ty: Type, packed: Packed, unpacked: Dims| Resolved { ty, packed, unpacked, heap: vec![], param: false, origin: None, error: None };
        let mut base = v;
        let mut nidx = 0;
        while let ExprKind::Index(a, _) = &base.kind {
            base = a;
            nidx += 1;
        }
        let sym = match &base.kind {
            ExprKind::Ident(n) => self.lookup(n, sid),
            ExprKind::Hier(p) => self.lookup_hier(p, sid),
            _ => None,
        };
        if let Some(Sym::Sig(s)) = sym {
            let unpacked = self.sig_unpacked(s);
            if let (Some(p), true) = (self.layout(s), nidx <= unpacked.len()) {
                return Ok(mk(self.sigs.types[s as usize], (*p).clone(), unpacked[nidx..].to_vec()));
            }
        }
        // a property of an object (or an element of an array property)
        if let ExprKind::Member(h, name) = &base.kind {
            if let Ok(Type::Class(c)) = self.type_of(h, sid) {
                if c != NONE {
                    let p = self.prop(c, name)?;
                    if let (Some(l), true) = (&p.layout, nidx <= p.dims.len()) {
                        let unpacked: Dims = p.dims.iter().zip(&p.desc).map(|(&(lo, n), &d)| left_right((lo, n, d))).collect();
                        return Ok(mk(p.ty, (**l).clone(), unpacked[nidx..].to_vec()));
                    }
                }
            }
        }
        if let ExprKind::Member(..) = &v.kind {
            if let Some(Ok(w)) = self.struct_walk(v, sid, false) {
                if let Some(p) = w.ty {
                    return Ok(mk(self.type_of(v, sid)?, p, vec![]));
                }
            }
        }
        let leaf = |leaf: Leaf, signed: bool, class: Option<String>| Packed { leaf, class, two_state: true, int_kind: true, ..Packed::vector(vec![(63, 0)], signed, false) };
        Ok(match self.type_of(v, sid)? {
            Type::Vec { w, signed } => {
                let p = Packed { two_state: self.two_state_expr(v, sid), ..Packed::vector(vec![(w as i64 - 1, 0)], signed, false) };
                mk(Type::Vec { w, signed }, p, vec![])
            }
            Type::Real => mk(Type::Real, leaf(Leaf::Real, true, None), vec![]),
            Type::Str => mk(Type::Str, leaf(Leaf::Str, false, None), vec![]),
            Type::Class(c) => {
                let name = (c != NONE).then(|| self.classes.list[c as usize].decl.name.clone());
                mk(Type::Class(c), leaf(Leaf::Bits, false, name), vec![])
            }
            other => return self.err(format!("type() of a value of type {other:?} is not supported")),
        })
    }

    /// The integral expression `e` has a 2-state type (IEEE 1800-2017 11.8.1: the operands
    /// are; the case equalities give 0 or 1).
    fn two_state_expr(&self, e: &Expr, sid: usize) -> bool {
        match &e.kind {
            ExprKind::Ident(_) | ExprKind::Hier(_) | ExprKind::Index(..) => {
                let mut b = e;
                while let ExprKind::Index(a, _) = &b.kind {
                    b = a;
                }
                let sym = match &b.kind {
                    ExprKind::Ident(n) => self.lookup(n, sid),
                    ExprKind::Hier(p) => self.lookup_hier(p, sid),
                    _ => None,
                };
                matches!(sym, Some(Sym::Sig(s)) if self.sigs.two_state.contains(&s))
            }
            ExprKind::Member(..) => matches!(self.struct_walk(e, sid, false), Some(Ok(w)) if w.ty.as_ref().is_some_and(|p| p.two_state)),
            ExprKind::Unary(_, a) => self.two_state_expr(a, sid),
            ExprKind::Binary(BinOp::CaseEq | BinOp::CaseNe, _, _) => true,
            ExprKind::Binary(_, a, b) => self.two_state_expr(a, sid) && self.two_state_expr(b, sid),
            _ => false,
        }
    }

    /// The layout of member chain `e` (`p.m.n`) of a variable declared later in the module
    /// of scope `sid` (a port, in a parameter value).
    fn later_member(&mut self, e: &Expr, sid: usize) -> R<Option<Packed>> {
        match &e.kind {
            ExprKind::Ident(n) if self.lookup(n, sid).is_none() => {
                let Some(m) = self.hier.scope_module.get(&sid).copied() else { return Ok(None) };
                let found = m.items.iter().find_map(|it| match it {
                    Item::Decl(d) if d.names.iter().any(|x| x.name == *n && x.dims.is_empty() && x.heap.is_none()) => Some(d),
                    _ => None,
                });
                let Some(d) = found else { return Ok(None) };
                let t = self.decl_ty(d, sid)?;
                Ok((t.r.unpacked.is_empty() && t.r.heap.is_empty() && t.r.packed.fields.is_some()).then_some(t.r.packed))
            }
            ExprKind::Member(a, m) => {
                let Some(p) = self.later_member(a, sid)? else { return Ok(None) };
                let Some(f) = p.fields.as_ref().filter(|_| p.dims.is_empty()) else { return Ok(None) };
                Ok(f.fields.iter().find(|x| x.0 == *m).map(|x| x.1.clone()))
            }
            _ => Ok(None),
        }
    }
}


