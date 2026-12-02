//! Data types as written (`ast::DataType`) resolved by the compiler (R4): built-in types,
//! packed dimensions, signing, structs and unions, enums, type names (typedefs in the
//! compiler's scopes, type parameters, classes), virtual interfaces and `type(e)`; and from
//! them the types of declarations (`decl_ty`: kind, sign, packed ranges, layout).
//!
//! `FX_R4CHECK=1` (`R4Check`) is the switch for comparing a computation the lowering still
//! does with the compiler's before a slice of R4 moves it (`tests/r4check.py`); no
//! comparison is in place at the moment.

use crate::types::{Fields, Leaf, Packed, Type};
use ferrooxide_front::lower::SvType;
use crate::{Compiler, Sym, R};
use ferrooxide_front::ast::*;
use std::rc::Rc;

/// A resolved data type.
#[derive(Clone, Debug)]
pub(crate) struct Resolved {
    /// the value's type (of an unpacked array type: its element's)
    pub(crate) ty: Type,
    /// its layout as a member of a struct: real, string and class handle values are 64-bit
    /// leaves
    pub(crate) packed: Packed,
    /// unpacked dimensions of a typedef (`typedef logic [7:0] T [4];`), outermost first
    pub(crate) unpacked: Vec<(i64, i64)>,
    /// a typedef of a queue, dynamic or associative array: its kinds, outermost first
    pub(crate) heap: Vec<HeapKind>,
    /// given by a type parameter
    pub(crate) param: bool,
}

/// Where a type name leads.
enum Named {
    /// a typedef, declared in this scope
    Typedef(Rc<Typedef>, usize),
    /// a type parameter's type (resolved, its dimensions numbers)
    Param(Rc<ferrooxide_front::lower::SvType>),
}

fn vec_packed(dims: Vec<(i64, i64)>, signed: bool, int_kind: bool) -> Packed {
    Packed { dims, signed, int_kind, fields: None, leaf: Leaf::Bits, enum_names: None, class: None, two_state: false }
}

/// A 64-bit leaf (a real, a string handle, a class handle).
fn leaf64(leaf: Leaf, signed: bool, class: Option<String>) -> Packed {
    Packed { leaf, class, two_state: true, ..vec_packed(vec![(63, 0)], signed, true) }
}

impl<'a> Compiler<'a> {
    /// Declares the typedefs of a scope (resolved where they are used).
    pub(crate) fn declare_typedefs(&mut self, tds: &[Rc<Typedef>], sid: usize) {
        for t in tds {
            self.scopes[sid].typedefs.insert(t.name.clone(), t.clone());
        }
    }

    /// The typedef or type parameter `name` (in scope `scope`: `p::T`) visible from `sid`.
    fn find_type_name(&self, scope: Option<&str>, name: &str, mut sid: usize) -> Option<Named> {
        let here = |c: &Self, mut s: usize| -> Option<Named> {
            loop {
                if let Some(t) = c.scopes[s].typedefs.get(name) {
                    return Some(Named::Typedef(t.clone(), s));
                }
                if let Some(Sym::Type(t)) = c.scopes[s].syms.get(name) {
                    return Some(Named::Param(t.clone()));
                }
                // a class scope: then its base classes' (while the class is declared, its
                // base is known by name only)
                let id = *c.classes.of_scope.get(&s)?;
                let ci = &c.classes.list[id as usize];
                let b = match ci.base {
                    Some(b) => b,
                    None => {
                        let n = ci.decl.base.as_deref()?;
                        let quiet = c.classes.quiet.replace(true);
                        let b = c.find_class(n, s);
                        c.classes.quiet.set(quiet);
                        b?
                    }
                };
                s = c.classes.list[b as usize].scope;
                if s == crate::class::UNDECLARED {
                    return None;
                }
            }
        };
        if let Some(p) = scope {
            return here(self, self.qualifier_scope(p, sid)?);
        }
        loop {
            if let Some(n) = here(self, sid) {
                return Some(n);
            }
            if let Some(n) = self.scopes[sid].name_imports.get(name).and_then(|&p| here(self, p)) {
                return Some(n);
            }
            for &p in &self.scopes[sid].imports {
                if let Some(n) = here(self, p) {
                    return Some(n);
                }
            }
            sid = self.scopes[sid].parent?;
        }
    }

    /// The scope that qualifier `p` of `p::T` names: a package or class, also the package
    /// whose items are being declared (before it is known by its name).
    fn qualifier_scope(&self, p: &str, sid: usize) -> Option<usize> {
        if let Some(s) = self.prefix_scope(p, sid) {
            return Some(s);
        }
        let mut x = Some(sid);
        while let Some(k) = x {
            if self.scopes[k].name == p {
                return Some(k);
            }
            x = self.scopes[k].parent;
        }
        None
    }

    /// `Resolved` of a type the lowering resolved (its dimensions numbers): a type
    /// parameter's.
    fn resolved_sv(&mut self, sv: &ferrooxide_front::lower::SvType, sid: usize) -> R<Resolved> {
        // (an array or queue type: its element type and its dimensions)
        let mut el = sv.clone();
        el.unpacked.clear();
        el.heap = None;
        el.inner_heap = None;
        let p = crate::types::packed_of(&el);
        let ty = self.resolved_type(&el, sid)?;
        let unpacked = self.eval_dims(&sv.unpacked, sid)?;
        let heap = sv.heap.iter().chain(&sv.inner_heap).cloned().collect();
        Ok(Resolved { ty, packed: p, unpacked, heap, param: false })
    }

    fn eval_dims(&mut self, dims: &[Range], sid: usize) -> R<Vec<(i64, i64)>> {
        dims.iter().map(|(a, b)| Ok((self.const_int(a, sid)?, self.const_int(b, sid)?))).collect()
    }

    /// The type `t` as written, in scope `sid`.
    pub(crate) fn resolve_dt(&mut self, t: &DataType, sid: usize) -> R<Resolved> {
        let plain = |ty: Type, packed: Packed| Resolved { ty, packed, unpacked: vec![], heap: vec![], param: false };
        let packed = self.eval_dims(&t.packed, sid)?;
        let vec_of = |p: Packed| {
            let w = p.width() as u32;
            Resolved { ty: Type::Vec { w, signed: p.signed }, packed: p, unpacked: vec![], heap: vec![], param: false }
        };
        Ok(match &t.kind {
            TypeKind::Implicit => vec_of(vec_packed(packed, t.signed.unwrap_or(false), false)),
            TypeKind::Int(k) => {
                let two_state = !matches!(k, IntKw::Logic | IntKw::Reg | IntKw::Integer | IntKw::Time);
                let (signed, iw) = match k {
                    IntKw::Logic | IntKw::Reg | IntKw::Bit => (false, None),
                    IntKw::Int => (true, Some(32)),
                    IntKw::Integer => (true, Some(32)),
                    IntKw::Byte => (true, Some(8)),
                    IntKw::Shortint => (true, Some(16)),
                    IntKw::Longint => (true, Some(64)),
                    IntKw::Time => (false, Some(64)),
                };
                let mut dims = Vec::new();
                if let Some(w) = iw {
                    dims.push((w - 1, 0));
                }
                dims.extend(packed);
                vec_of(Packed { two_state, ..vec_packed(dims, t.signed.unwrap_or(signed), iw.is_some()) })
            }
            TypeKind::Real(_) => plain(Type::Real, leaf64(Leaf::Real, true, None)),
            TypeKind::String => plain(Type::Str, leaf64(Leaf::Str, false, None)),
            TypeKind::Chandle => vec_of(Packed { two_state: true, ..vec_packed(vec![(63, 0)], false, true) }),
            TypeKind::Event => plain(Type::Event, vec_packed(vec![], false, false)),
            // (a member of a tagged union without a value: 0 bits)
            TypeKind::Void => {
                let p = Packed { fields: Some(Rc::new(Fields { union: false, tagged: false, fields: vec![] })), two_state: true, ..vec_packed(vec![], false, false) };
                vec_of(p)
            }
            TypeKind::Struct(st) => {
                let mut fields = Vec::new();
                for m in &st.members {
                    let r = self.resolve_dt(&m.ty, sid)?;
                    let mut p = r.packed;
                    if !m.dims.is_empty() {
                        // an array member of an unpacked struct: a packed array of its
                        // elements
                        let mut outer = self.eval_dims(&m.dims, sid)?;
                        p.int_kind = false;
                        if p.fields.is_none() && p.dims.is_empty() {
                            p.dims.push((0, 0));
                        }
                        outer.append(&mut p.dims);
                        p.dims = outer;
                    }
                    fields.push((m.name.clone(), p));
                }
                let two_state = fields.iter().all(|x| x.1.two_state);
                let f = Fields { union: st.union, tagged: st.tagged, fields };
                vec_of(Packed { fields: Some(Rc::new(f)), two_state, ..vec_packed(packed, t.signed.unwrap_or(false), false) })
            }
            TypeKind::Enum(et) => {
                let mut p = match &et.base {
                    None => Packed { two_state: true, ..vec_packed(vec![(31, 0)], true, true) },
                    // (an implicit base: `enum [3:0]`, `enum signed`)
                    Some(b) => self.resolve_dt(b, sid)?.packed,
                };
                p.enum_names = Some(et.names.clone());
                if !packed.is_empty() {
                    let mut outer = packed;
                    p.int_kind = false;
                    outer.append(&mut p.dims);
                    p.dims = outer;
                }
                vec_of(p)
            }
            TypeKind::Named { scope, name } => {
                let mut r = match self.find_type_name(scope.as_deref(), name, sid) {
                    Some(Named::Typedef(td, ts)) => {
                        let mut r = self.resolve_dt(&td.ty, ts)?;
                        // (an array of elements of the named type: its own dimensions are
                        // outer, IEEE 1800-2017 7.4.5)
                        let mut own = self.eval_dims(&td.dims, ts)?;
                        // (of a type parameter's type: an array type of its own)
                        if r.param && (!own.is_empty() || !td.heap.is_empty()) {
                            if !r.unpacked.is_empty() || !r.heap.is_empty() {
                                return self.err(format!("typedef '{name}': an array of a type parameter's array type is not supported"));
                            }
                            r.param = false;
                        }
                        own.append(&mut r.unpacked);
                        r.unpacked = own;
                        if !td.heap.is_empty() {
                            r.heap = td.heap.clone();
                        }
                        r
                    }
                    Some(Named::Param(sv)) => Resolved { param: true, ..self.resolved_sv(&sv, sid)? },
                    None => {
                        let full = match scope {
                            Some(p) => format!("{p}::{name}"),
                            None => name.clone(),
                        };
                        let quiet = self.classes.quiet.replace(true);
                        let mut c = self.find_class(&full, sid);
                        let mut full = full;
                        // (`p::C` in package p itself)
                        if let (None, Some(ps)) = (c, scope.as_deref().and_then(|p| self.qualifier_scope(p, sid))) {
                            c = self.find_class(name, ps);
                            full = name.clone();
                        }
                        self.classes.quiet.set(quiet);
                        match c {
                            Some(c) => plain(Type::Class(c), leaf64(Leaf::Bits, false, Some(full))),
                            None => return self.err(format!("unknown type '{full}'")),
                        }
                    }
                };
                if let Some(s) = t.signed {
                    r.packed.signed = s;
                    if let Type::Vec { signed, .. } = &mut r.ty {
                        *signed = s;
                    }
                }
                // dimensions after a type name are outer to the type's own
                if !packed.is_empty() {
                    let mut outer = packed;
                    r.packed.int_kind = false;
                    outer.append(&mut r.packed.dims);
                    r.packed.dims = outer;
                    r.ty = Type::Vec { w: r.packed.width() as u32, signed: r.packed.signed };
                }
                r
            }
            TypeKind::VirtualInterface(n) => {
                let full = format!("virtual {n}");
                match self.find_class(&full, sid) {
                    Some(c) => plain(Type::Class(c), leaf64(Leaf::Bits, false, Some(full))),
                    None => return self.err(format!("unknown interface '{n}'")),
                }
            }
            TypeKind::Resolved(sv) => {
                let sv = self.resolve_type(sv, sid)?;
                self.resolved_sv(&sv, sid)?
            }
            TypeKind::TypeOf(e) => {
                // a variable (also `v++`, `v = x`): its declared type
                let mut v = &**e;
                while let ExprKind::IncDec { e, .. } | ExprKind::AssignExpr { lhs: e, .. } = &v.kind {
                    v = e;
                }
                if let ExprKind::Ident(n) = &v.kind {
                    if let Some(Sym::Sig(s)) = self.lookup(n, sid) {
                        if let Some(p) = self.layout(s) {
                            let ty = self.sigs.types[s as usize];
                            return Ok(plain(ty, (*p).clone()));
                        }
                    }
                }
                match self.type_of(e, sid)? {
                    Type::Vec { w, signed } => vec_of(vec_packed(vec![(w as i64 - 1, 0)], signed, false)),
                    Type::Real => plain(Type::Real, leaf64(Leaf::Real, true, None)),
                    Type::Str => plain(Type::Str, leaf64(Leaf::Str, false, None)),
                    other => return self.err(format!("type() of a value of type {other:?} is not supported")),
                }
            }
        })
    }
}

/// The state of `FX_R4CHECK`.
#[derive(Default)]
pub(crate) struct R4Check {
    pub(crate) check: bool,
    /// declarations compared, and those that differed
    pub(crate) compared: u32,
    pub(crate) differ: u32,
}

/// A declaration's type resolved (R4 slice 3): what declarations of signals, variables,
/// ports and properties take from it.
#[derive(Clone, Debug)]
pub(crate) struct DeclTy {
    /// the kind: a net (`Wire`), or the variable kind the data type gives
    pub(crate) kind: NetKind,
    pub(crate) signed: bool,
    /// the first packed range (None: none, or an integer type's implicit one); a struct:
    /// its whole width
    pub(crate) range: Option<(i64, i64)>,
    /// further packed dimensions (none for a struct)
    pub(crate) packed: Vec<(i64, i64)>,
    /// the resolved data type
    pub(crate) r: Resolved,
}

impl<'a> Compiler<'a> {
    /// The type of declaration `d` in scope `sid`, from the type as written.
    pub(crate) fn decl_ty(&mut self, d: &Decl, sid: usize) -> R<DeclTy> {
        let dt = &*d.ty;
        // a static property (`C$x`, a variable of the scope that declares class C): its
        // type is written in the class
        let name = d.names.first().map_or("", |n| n.name.as_str());
        let sid = match name.split_once('$').and_then(|(c, _)| self.hier.pkg_scopes.get(c)) {
            Some(&cs) if self.classes.of_scope.contains_key(&cs) => cs,
            _ => sid,
        };
        let r = self.resolve_dt(dt, sid)?;
        let net = d.is_net;
        let p = &r.packed;
        let kind = match r.ty {
            Type::Real => NetKind::Real,
            Type::Str => NetKind::String,
            Type::Event => NetKind::Event,
            Type::Class(_) => NetKind::Class,
            Type::Dyn { .. } => return self.err("a declaration of a dynamic type"),
            Type::Vec { .. } if net => NetKind::Wire,
            Type::Vec { w, .. } if p.int_kind && p.fields.is_none() && p.dims.len() == 1 => match (p.two_state, w) {
                (true, w) => NetKind::Int(w),
                (false, 64) => NetKind::Time,
                (false, _) => NetKind::Integer,
            },
            Type::Vec { .. } if p.two_state => NetKind::Bit,
            Type::Vec { .. } => NetKind::Reg,
        };
        let (range, packed) = match r.ty {
            Type::Vec { w, .. } if p.fields.is_some() => (Some((w as i64 - 1, 0)), vec![]),
            Type::Vec { .. } if p.int_kind && !net => (None, vec![]),
            Type::Vec { .. } => (p.dims.first().copied(), p.dims.iter().skip(1).copied().collect()),
            _ => (None, vec![]),
        };
        let signed = match r.ty {
            Type::Vec { signed, .. } => signed,
            _ => p.signed,
        };
        Ok(DeclTy { kind, signed, range, packed, r })
    }
}

impl<'a> Compiler<'a> {
    /// The declaration of the struct, union or enum type `t` (in scope `sid`), which tells
    /// such types apart (None: no such type).
    fn type_origin(&self, t: &DataType, sid: usize) -> Option<usize> {
        match &t.kind {
            TypeKind::Struct(st) => Some(Rc::as_ptr(st) as usize),
            TypeKind::Enum(et) => Some(Rc::as_ptr(&et.names) as usize),
            TypeKind::Named { scope, name } => match self.find_type_name(scope.as_deref(), name, sid)? {
                Named::Typedef(td, ts) => self.type_origin(&td.ty, ts),
                Named::Param(sv) => sv_origin(&sv),
            },
            TypeKind::Resolved(sv) => sv_origin(sv),
            _ => None,
        }
    }

    /// Declarations `a` (in scope `sa`) and `b` (in `sb`) have matching types (IEEE
    /// 1800-2017 6.22.1): ports of a method and of the method it overrides.
    pub(crate) fn decl_types_match(&mut self, a: &Decl, sa: usize, b: &Decl, sb: usize) -> R<bool> {
        if self.type_origin(&a.ty, sa) != self.type_origin(&b.ty, sb) {
            return Ok(false);
        }
        let (x, y) = (self.decl_ty(a, sa)?, self.decl_ty(b, sb)?);
        if !x.r.heap.is_empty() || !y.r.heap.is_empty() {
            return self.err("matching of queue, dynamic or associative array types is not supported");
        }
        let norm = |k: NetKind| if k == NetKind::Wire { NetKind::Reg } else { k };
        let same_enum = match (&x.r.packed.enum_names, &y.r.packed.enum_names) {
            (Some(p), Some(q)) => Rc::ptr_eq(p, q),
            (p, q) => p.is_none() && q.is_none(),
        };
        Ok(norm(x.kind) == norm(y.kind)
            && x.r.ty == y.r.ty
            && same_enum
            && x.r.packed.int_kind == y.r.packed.int_kind
            && x.r.packed.dims == y.r.packed.dims
            && x.r.unpacked == y.r.unpacked)
    }
}

impl<'a> Compiler<'a> {
    /// Declarator `dl` of a declaration of type `t` with the type's unpacked dimensions
    /// after its own (`typedef int a_t[4]; a_t v[2];` is `int v[2][4]`, IEEE 1800-2017
    /// 7.4.5), or the type's queue, dynamic or
    /// associative dimensions after its own (`typedef int q_t[$]; q_t m[string];`).
    pub(crate) fn full_declarator<'d>(&self, t: &DeclTy, dl: &'d Declarator) -> R<std::borrow::Cow<'d, Declarator>> {
        let r = &t.r;
        // (a type parameter's array type is the type's own concern)
        if r.param || (r.unpacked.is_empty() && r.heap.is_empty()) {
            return Ok(std::borrow::Cow::Borrowed(dl));
        }
        let mut heaps: Vec<HeapKind> = dl.heap.iter().chain(&dl.inner).cloned().collect();
        if !r.heap.is_empty() {
            if !dl.dims.is_empty() || !r.unpacked.is_empty() {
                return self.err("a fixed-size array of queues or dynamic arrays is not supported");
            }
            heaps.extend(r.heap.iter().cloned());
        }
        if !heaps.is_empty() && !r.unpacked.is_empty() {
            return self.err("a queue or dynamic array of unpacked arrays is not supported");
        }
        let num = |v: i64| -> Expr {
            let n = ExprKind::Num(dec(v.unsigned_abs()));
            if v < 0 { ExprKind::Unary(UnOp::Neg, Box::new(n.into())).into() } else { n.into() }
        };
        let mut dims = dl.dims.clone();
        dims.extend(r.unpacked.iter().map(|&(a, b)| (num(a), num(b))));
        let heap = (!heaps.is_empty()).then(|| heaps.remove(0));
        Ok(std::borrow::Cow::Owned(Declarator { dims, heap, inner: heaps, ..dl.clone() }))
    }
}

/// `type_origin` of a type the lowering resolved.
fn sv_origin(sv: &ferrooxide_front::lower::SvType) -> Option<usize> {
    match (&sv.fields, &sv.enum_names) {
        (Some(f), _) => Some(Rc::as_ptr(f) as *const u8 as usize),
        (None, Some(n)) => Some(Rc::as_ptr(n) as usize),
        _ => None,
    }
}

impl DeclTy {
    /// The vector of a variable of this type: its range, sign, and the packed dimensions
    /// of one with several (then the range is that of the flat vector, [W-1:0]).
    pub(crate) fn var_vector(&self) -> (i64, i64, bool, Option<Vec<(i64, i64)>>) {
        let (mut m, mut l) = self.range.unwrap_or((0, 0));
        let mut signed = self.signed;
        match self.kind {
            NetKind::Integer => {
                (m, l) = (31, 0);
                signed = true;
            }
            NetKind::Int(n) if self.range.is_none() => (m, l) = (n as i64 - 1, 0),
            NetKind::Time | NetKind::Real | NetKind::String | NetKind::Class => (m, l) = (63, 0),
            _ => {}
        }
        if self.packed.is_empty() {
            return (m, l, signed, None);
        }
        let mut dims = vec![(m, l)];
        dims.extend(self.packed.iter().copied());
        let w: i64 = dims.iter().map(|(a, b)| (a - b).abs() + 1).product();
        (w - 1, 0, signed, Some(dims))
    }

    /// The class of a class handle type's name (None: no class type).
    pub(crate) fn class_name(&self) -> Option<&str> {
        self.r.packed.class.as_deref()
    }

    /// The layout of a signal of this type (none for real, string and event).
    pub(crate) fn layout(&self) -> Option<Packed> {
        match self.r.ty {
            Type::Real | Type::Str | Type::Event => None,
            _ => Some(self.r.packed.clone()),
        }
    }
}

impl<'a> Compiler<'a> {
    /// Type `t` of an expression (of a cast, a typed pattern, a type key, `$bits(T)`, ...)
    /// resolved from its form as written in scope `sid`.
    pub(crate) fn expr_dt(&mut self, t: &Rc<SvType>, sid: usize) -> R<Resolved> {
        let r = self.resolve_dt(&DataType::of_sv(t, Loc::NONE), sid)?;
        if self.r4.check {
            self.r4check_expr(t, &r, sid);
        }
        Ok(r)
    }

    /// `FX_R4CHECK`: compares `r` with the lowering's type `t` (layout, unpacked dimensions,
    /// queue kinds).
    fn r4check_expr(&mut self, t: &SvType, r: &Resolved, sid: usize) {
        self.r4.compared += 1;
        let saved_line = self.line;
        let diff = (|| -> Option<String> {
            let old = match self.resolve_type(t, sid) {
                Ok(o) => o,
                Err(e) => return Some(format!("old not resolved: {}", e.msg)),
            };
            let mut el = old.clone();
            el.unpacked.clear();
            el.heap = None;
            el.inner_heap = None;
            let norm = |p: &Packed| {
                let mut p = p.clone();
                p.two_state = false;
                format!("{p:?}")
            };
            let (po, pn) = (norm(&crate::types::packed_of(&el)), norm(&r.packed));
            // (a real or string: no layout of its own outside a struct)
            let atom = |k: NetKind| matches!(k, NetKind::Real | NetKind::String);
            if atom(el.kind) || matches!(r.ty, Type::Real | Type::Str) {
                if atom(el.kind) != matches!(r.ty, Type::Real | Type::Str) {
                    return Some(format!("kind {:?}, now {:?}", el.kind, r.ty));
                }
            } else if po != pn {
                return Some(format!("layout {po}, now {pn}"));
            }
            let mut uo = Vec::new();
            for (a, b) in &old.unpacked {
                uo.push((self.const_int(a, sid).ok()?, self.const_int(b, sid).ok()?));
            }
            if uo != r.unpacked {
                return Some(format!("unpacked {uo:?}, now {:?}", r.unpacked));
            }
            let ho = old.heap.iter().chain(&old.inner_heap).count();
            if ho != r.heap.len() {
                return Some(format!("{ho} queue dimensions, now {}", r.heap.len()));
            }
            None
        })();
        self.line = saved_line;
        if let Some(diff) = diff {
            self.r4.differ += 1;
            eprintln!("R4CHECK {}: type {}: {diff} (in {})", self.loc(), ferrooxide_front::dump::sv_type(t), self.scopes[sid].name);
        }
    }

    /// `T'(x)` (IEEE 1800-2017 6.24.1) as the conversion it is: to a string, to a real, else
    /// `$__cast(width, sign, x)` with the assignment patterns of `x` of type T. None if `e`
    /// is no cast to a type.
    pub(crate) fn type_cast(&mut self, e: &Expr, sid: usize) -> R<Option<Expr>> {
        let ExprKind::Cast(t, x) = &e.kind else { return Ok(None) };
        let r = self.expr_dt(t, sid)?;
        let plain = r.unpacked.is_empty() && r.heap.is_empty();
        let call = |n: &str, args: Vec<Expr>| Expr::new(ExprKind::SysCall(n.into(), args), e.line);
        Ok(Some(match r.ty {
            Type::Str if plain => call("$__tostring", vec![(**x).clone()]),
            Type::Real if plain => call("$__toreal", vec![(**x).clone()]),
            _ => {
                let signed = match r.ty {
                    Type::Vec { signed, .. } => signed,
                    _ => r.packed.signed,
                };
                let num = |v: i64| Expr::from(ExprKind::Num(dec(v as u64)));
                call("$__cast", vec![num(r.packed.width()), num(signed as i64), typed_patterns(x, t)])
            }
        }))
    }
}

/// `x` with its assignment patterns of type `t` (also in a conditional's branches).
fn typed_patterns(x: &Expr, t: &Rc<SvType>) -> Expr {
    let kind = match &x.kind {
        ExprKind::Pattern(None, items) => ExprKind::Pattern(Some(t.clone()), items.clone()),
        ExprKind::Cond(c, a, b) => ExprKind::Cond(c.clone(), Box::new(typed_patterns(a, t)), Box::new(typed_patterns(b, t))),
        k => k.clone(),
    };
    Expr::new(kind, x.line)
}
