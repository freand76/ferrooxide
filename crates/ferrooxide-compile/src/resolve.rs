//! Data types as written (`ast::DataType`) resolved by the compiler (R4 slice 2): built-in
//! types, packed dimensions, signing, structs and unions, enums, type names (typedefs in
//! the compiler's scopes, type parameters, classes), virtual interfaces and `type(e)`.
//!
//! `FX_R4CHECK=1` compares the result with the layout the lowering's `SvType` gives, for
//! each declaration, and reports the differences on stderr (`FX_R4DEBUG=1`: with the
//! scopes searched and their typedefs); nothing else uses it yet.

use crate::types::{Fields, Leaf, Packed, Type};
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

    fn eval_dims(&mut self, dims: &[Range], sid: usize) -> R<Vec<(i64, i64)>> {
        dims.iter().map(|(a, b)| Ok((self.const_int(a, sid)?, self.const_int(b, sid)?))).collect()
    }

    /// The type `t` as written, in scope `sid`.
    pub(crate) fn resolve_dt(&mut self, t: &DataType, sid: usize) -> R<Resolved> {
        let plain = |ty: Type, packed: Packed| Resolved { ty, packed, unpacked: vec![], heap: vec![] };
        let packed = self.eval_dims(&t.packed, sid)?;
        let vec_of = |p: Packed| {
            let w = p.width() as u32;
            Resolved { ty: Type::Vec { w, signed: p.signed }, packed: p, unpacked: vec![], heap: vec![] }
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
                p.enum_names = Some(Rc::new(et.names.clone()));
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
                        // (the named type's dimensions come first, as in `SvType`)
                        let own = self.eval_dims(&td.dims, ts)?;
                        r.unpacked.extend(own);
                        r.heap = td.heap.clone();
                        r
                    }
                    Some(Named::Param(sv)) => {
                        // (an array or queue type: its element type and its dimensions)
                        let mut el = (*sv).clone();
                        el.unpacked.clear();
                        el.heap = None;
                        el.inner_heap = None;
                        let p = crate::types::packed_of(&el);
                        let ty = self.resolved_type(&el, sid)?;
                        let unpacked = self.eval_dims(&sv.unpacked, sid)?;
                        let heap = sv.heap.iter().chain(&sv.inner_heap).cloned().collect();
                        Resolved { ty, packed: p, unpacked, heap }
                    }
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

impl<'a> Compiler<'a> {
    /// `FX_R4CHECK`: compares the type of declaration `name` (the lowering's `old`, whose
    /// layout is `layout`) with the resolution of `dt`, the type as written; reports a
    /// difference on stderr.
    /// `decl_heap`: the declarator is a queue, dynamic or associative array (which may be
    /// the typedef's, there only when the type was a type parameter's).
    pub(crate) fn r4check(&mut self, name: &str, old: &ferrooxide_front::lower::SvType, dt: Option<&DataType>, layout: Option<&Packed>, sid: usize, decl_heap: bool) {
        use ferrooxide_front::ast::NetKind;
        let Some(dt) = dt else { return };
        self.r4.compared += 1;
        // a static property (`C$x`, a variable of the scope that declares class C): its
        // type is written in the class
        let sid = match name.split_once('$').and_then(|(c, _)| self.hier.pkg_scopes.get(c)) {
            Some(&cs) if self.classes.of_scope.contains_key(&cs) => cs,
            _ => sid,
        };
        let saved_line = self.line;
        // (of a type parameter: the type it has here)
        let resolved;
        let old = match old.param.is_some() {
            true => match self.resolve_type(old, sid) {
                Ok(mut t) => {
                    // (with the declaration's own array dimensions, which a type
                    // parameter's resolution leaves out)
                    if old.heap.is_some() {
                        t.heap = old.heap.clone();
                        t.inner_heap = old.inner_heap.clone();
                    }
                    resolved = t;
                    &resolved
                }
                Err(_) => return,
            },
            false => old,
        };
        let new = self.resolve_dt(dt, sid);
        self.line = saved_line;
        let diff = match new {
            Err(e) => Some(format!("not resolved: {}", e.msg)),
            Ok(new) => (|| {
                match old.kind {
                    NetKind::Real if new.ty != Type::Real => return Some(format!("real, now {:?}", new.ty)),
                    NetKind::String if new.ty != Type::Str => return Some(format!("string, now {:?}", new.ty)),
                    NetKind::Event if new.ty != Type::Event => return Some(format!("event, now {:?}", new.ty)),
                    NetKind::Class => {
                        let quiet = self.classes.quiet.replace(true);
                        let c = old.class.as_deref().and_then(|c| self.find_class(c, sid));
                        self.classes.quiet.set(quiet);
                        if c.is_none_or(|c| new.ty != Type::Class(c)) {
                            return Some(format!("class {:?}, now {:?}", old.class, new.ty));
                        }
                    }
                    _ => {}
                }
                let old_heaps = old.heap.is_some() as usize + old.inner_heap.is_some() as usize;
                if old_heaps != new.heap.len() && !(old_heaps == 0 && decl_heap) {
                    return Some(format!("{} heap dimensions, now {}", old.heap.is_some() as usize + old.inner_heap.is_some() as usize, new.heap.len()));
                }
                let mut ou = Vec::new();
                for (a, b) in &old.unpacked {
                    match (self.const_int(a, sid), self.const_int(b, sid)) {
                        (Ok(a), Ok(b)) => ou.push((a, b)),
                        _ => return Some("unpacked dimensions not evaluated".into()),
                    }
                }
                if ou != new.unpacked {
                    return Some(format!("unpacked {ou:?}, now {:?}", new.unpacked));
                }
                let p = layout?;
                self.packed_diff(p, &new.packed, sid)
            })(),
        };
        self.line = saved_line;
        if let Some(d) = diff {
            self.r4.differ += 1;
            if std::env::var_os("FX_R4DEBUG").is_some() {
                let mut x = Some(sid);
                while let Some(k) = x {
                    let mut tds: Vec<&String> = self.scopes[k].typedefs.keys().collect();
                    tds.sort();
                    eprintln!("  scope {} typedefs {:?} class {:?}", self.scopes[k].name, tds, self.classes.of_scope.get(&k));
                    x = self.scopes[k].parent;
                }
            }
            eprintln!("R4CHECK {}: '{name}': {d} (in {})", self.loc(), self.scopes[sid].name);
        }
    }

    /// `r4check` of declaration `d`.
    pub(crate) fn r4check_decl(&mut self, d: &Decl, layout: Option<&Packed>, sid: usize) {
        if self.r4.check {
            let name = d.names.first().map(|n| n.name.as_str()).unwrap_or("");
            let decl_heap = d.names.first().is_some_and(|n| n.heap.is_some());
            self.r4check(name, &d.ty, d.dt.as_deref(), layout, sid, decl_heap);
        }
    }

    /// The first difference between layouts `a` (the lowering's) and `b`.
    fn packed_diff(&self, a: &Packed, b: &Packed, sid: usize) -> Option<String> {
        if a.dims != b.dims {
            return Some(format!("dims {:?}, now {:?}", a.dims, b.dims));
        }
        if a.signed != b.signed {
            return Some(format!("signed {}, now {}", a.signed, b.signed));
        }
        if a.int_kind != b.int_kind {
            return Some(format!("int_kind {}, now {}", a.int_kind, b.int_kind));
        }
        if a.two_state != b.two_state {
            return Some(format!("two_state {}, now {}", a.two_state, b.two_state));
        }
        if a.leaf != b.leaf {
            return Some(format!("leaf {:?}, now {:?}", a.leaf, b.leaf));
        }
        if a.enum_names.as_deref() != b.enum_names.as_deref() {
            return Some(format!("enum {:?}, now {:?}", a.enum_names, b.enum_names));
        }
        if a.class.is_some() != b.class.is_some() {
            return Some(format!("class {:?}, now {:?}", a.class, b.class));
        }
        if let (Some(x), Some(y)) = (&a.class, &b.class) {
            let quiet = self.classes.quiet.replace(true);
            let (cx, cy) = (self.find_class(x, sid), self.find_class(y, sid));
            self.classes.quiet.set(quiet);
            if cx != cy {
                return Some(format!("class {x}, now {y}"));
            }
        }
        match (&a.fields, &b.fields) {
            (None, None) => None,
            (Some(x), Some(y)) => {
                if (x.union, x.tagged) != (y.union, y.tagged) {
                    return Some(format!("union/tagged {:?}, now {:?}", (x.union, x.tagged), (y.union, y.tagged)));
                }
                if x.fields.len() != y.fields.len() {
                    return Some(format!("{} members, now {}", x.fields.len(), y.fields.len()));
                }
                for ((n, p), (m, q)) in x.fields.iter().zip(&y.fields) {
                    if n != m {
                        return Some(format!("member {n}, now {m}"));
                    }
                    if let Some(d) = self.packed_diff(p, q, sid) {
                        return Some(format!("member {n}: {d}"));
                    }
                }
                None
            }
            _ => Some(format!("struct {}, now {}", a.fields.is_some(), b.fields.is_some())),
        }
    }
}
