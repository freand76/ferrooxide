//! Data types as written (`ast::DataType`) resolved by the compiler (R4): built-in types,
//! packed dimensions, signing, structs and unions, enums, type names (typedefs in the
//! compiler's scopes, type parameters, classes), virtual interfaces and `type(e)`; and from
//! them the types of declarations (`decl_ty`: kind, sign, packed ranges, layout).

use crate::types::{DynKind, Elem, Fields, Leaf, Packed, Type};
use crate::{rt, Compiler, Sym, NONE, R};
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
    /// the value of a type parameter: the declaration of its struct, union or enum type
    /// (`type_origin`, kept with the value)
    pub(crate) origin: Option<usize>,
    /// a type parameter's default that does not resolve: the error, reported where the
    /// parameter is used (a class never used may name an undeclared type)
    pub(crate) error: Option<Rc<str>>,
}

impl Resolved {
    /// A type parameter's default that does not resolve (`error`).
    pub(crate) fn failed(msg: String) -> Resolved {
        let packed = Packed::vector(vec![(0, 0)], false, false);
        Resolved { ty: Type::Vec { w: 1, signed: false }, packed, unpacked: vec![], heap: vec![], param: false, origin: None, error: Some(msg.into()) }
    }

    /// `$bits` of the type: the packed width times the unpacked dimensions.
    pub(crate) fn bits(&self) -> i64 {
        self.unpacked.iter().map(|(a, b)| (a - b).abs() + 1).product::<i64>() * self.packed.width()
    }
}

/// Where a type name leads.
pub(crate) enum Named {
    /// a typedef, declared in this scope
    Typedef(Rc<Typedef>, usize),
    /// a type parameter's type
    Param(Rc<Resolved>),
}


/// A 64-bit leaf (a real, a string handle, a class handle).
fn leaf64(leaf: Leaf, signed: bool, class: Option<String>) -> Packed {
    Packed { leaf, class, two_state: true, ..Packed::vector(vec![(63, 0)], signed, true) }
}

impl<'a> Compiler<'a> {
    /// The layout of a struct member that is a queue, dynamic or associative array (kinds
    /// `heap` of the declarator, then those of its type `r`): a 64-bit handle.
    fn dyn_member(&mut self, st: &StructType, heap: &[HeapKind], r: &Resolved, sid: usize) -> R<Packed> {
        if st.packed || st.union {
            return self.err("a member of a packed struct or of a union cannot be a queue, dynamic or associative array");
        }
        let kinds: Vec<HeapKind> = heap.iter().chain(&r.heap).cloned().collect();
        if !r.unpacked.is_empty() || r.packed.fields.is_some() {
            return self.err("a queue, dynamic or associative array of structs or unpacked arrays as a struct member is not supported");
        }
        let elem = match r.ty {
            Type::Vec { w, signed } => Elem { w, signed, leaf: Leaf::Bits, two_state: r.packed.two_state, class: NONE, nested: NONE },
            Type::Real => Self::elem_of(NetKind::Real, 64, true),
            Type::Str => Self::elem_of(NetKind::String, 64, false),
            Type::Class(c) => Elem { w: 64, signed: false, leaf: Leaf::Bits, two_state: true, class: c, nested: NONE },
            _ => return self.err("a queue, dynamic or associative array of this element type as a struct member is not supported"),
        };
        let elem = self.nest_elem(elem, &kinds[1..], sid)?;
        let kind = self.dyn_kind(&kinds[0], sid)?;
        if elem.leaf == Leaf::Str || matches!(kind, DynKind::Assoc(rt::KeyKind::Str)) {
            self.intern(b"");
        }
        self.sigs.has_dyn = true;
        Ok(Packed { dyn_arr: Some((kind, elem)), ..leaf64(Leaf::Bits, false, None) })
    }

    /// Declares the typedefs of a scope (resolved where they are used).
    pub(crate) fn declare_typedefs(&mut self, tds: &[Rc<Typedef>], sid: usize) {
        for t in tds {
            self.scopes[sid].typedefs.insert(t.name.clone(), t.clone());
        }
    }

    /// The typedef or type parameter `name` declared in scope `s` (a class: also in its
    /// base classes).
    pub(crate) fn type_name_in(&self, name: &str, mut s: usize) -> Option<Named> {
        loop {
            if let Some(t) = self.scopes[s].typedefs.get(name) {
                return Some(Named::Typedef(t.clone(), s));
            }
            if let Some(Sym::Type(t)) = self.scopes[s].syms.get(name) {
                return Some(Named::Param(t.clone()));
            }
            // a class scope: then its base classes' (while the class is declared, its base
            // is known by name only)
            let id = *self.classes.of_scope.get(&s)?;
            let ci = &self.classes.list[id as usize];
            let b = match ci.base {
                Some(b) => b,
                None if ci.decl.base_params.is_some() => return None,
                None => {
                    let n = ci.decl.base.as_deref()?;
                    let quiet = self.classes.quiet.replace(true);
                    let b = self.find_class(n, s);
                    self.classes.quiet.set(quiet);
                    b?
                }
            };
            s = self.classes.list[b as usize].scope;
            if s == crate::class::UNDECLARED {
                return None;
            }
        }
    }

    /// The typedef or type parameter `name` (in scope `scope`: `p::T`) visible from `sid`.
    pub(crate) fn find_type_name(&self, scope: Option<&str>, name: &str, mut sid: usize) -> Option<Named> {
        let here = |c: &Self, s: usize| c.type_name_in(name, s);
        if let Some(p) = scope {
            return here(self, self.member_scope(self.qualifier_scope(p, sid)?, name));
        }
        loop {
            if let Some(n) = here(self, sid) {
                return Some(n);
            }
            if let Some(n) = self.scopes[sid].name_import(name).and_then(|&p| here(self, p)) {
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

    /// The scope that declares the typedef or type parameter `name` visible from `sid`.
    fn type_name_scope(&self, name: &str, mut sid: usize) -> Option<usize> {
        loop {
            if self.type_name_in(name, sid).is_some() {
                return Some(sid);
            }
            if let Some(&p) = self.scopes[sid].name_import(name).filter(|&&p| self.type_name_in(name, p).is_some()) {
                return Some(p);
            }
            if let Some(&p) = self.scopes[sid].imports.iter().find(|&&p| self.type_name_in(name, p).is_some()) {
                return Some(p);
            }
            sid = self.scopes[sid].parent?;
        }
    }

    /// Outside a parameterized class, `C::T` needs parameter values (IEEE 1800-2017 8.25.1).
    fn check_class_prefix(&self, p: &str, sid: usize) -> R<()> {
        if self.enclosing_class_scope(sid).is_some_and(|(_, n)| n == p) {
            return Ok(());
        }
        let Some(&c) = self.visible_class_scope(p, sid).and_then(|cs| self.classes.of_scope.get(&cs)) else { return Ok(()) };
        let ci = &self.classes.list[c as usize];
        if !ci.decl.params.is_empty() && ci.name == ci.decl.name && p == ci.name {
            return self.err(format!("'{p}' is a parameterized class: '{p}::' needs parameter values here ('{p} #(...)::')"));
        }
        Ok(())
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

    /// Queue, dynamic or associative dimension `h` of a typedef in scope `ts`, its key type
    /// in a form that means the same in any scope (a vector or string key; others as
    /// written).
    fn heap_here(&mut self, h: &HeapKind, ts: usize) -> HeapKind {
        let HeapKind::Assoc(Some(k)) = h else { return h.clone() };
        let line = self.line;
        let r = self.resolve_dt(k, ts);
        self.line = line;
        let Ok(r) = r else { return h.clone() };
        let p = &r.packed;
        let plain = r.unpacked.is_empty() && r.heap.is_empty() && p.fields.is_none() && p.enum_names.is_none() && p.class.is_none();
        let dt = match r.ty {
            Type::Str => DataType::of(TypeKind::String, Loc::NONE),
            Type::Vec { w, signed } if plain => {
                let kw = if p.two_state { IntKw::Bit } else { IntKw::Logic };
                DataType::int(kw, Some(signed), vec![num_range((w as i64 - 1, 0))], Loc::NONE)
            }
            // (a type name the typedef's package declares or imports: of that package)
            _ => match &k.kind {
                TypeKind::Named { scope: None, name } => {
                    let Some(ds) = self.type_name_scope(name, ts) else { return h.clone() };
                    let Some(p) = self.hier.pkg_scopes.iter().find(|x| *x.1 == ds).map(|x| x.0.clone()) else { return h.clone() };
                    DataType { kind: TypeKind::Named { scope: Some(p), name: name.clone() }, ..(**k).clone() }
                }
                _ => return h.clone(),
            },
        };
        HeapKind::Assoc(Some(Rc::new(dt)))
    }

    /// Evaluate constant ranges.
    fn eval_dims(&mut self, dims: &[Range], sid: usize) -> R<Vec<(i64, i64)>> {
        dims.iter().map(|(a, b)| Ok((self.const_int(a, sid)?, self.const_int(b, sid)?))).collect()
    }

    /// The type `t` as written, in scope `sid`.
    pub(crate) fn resolve_dt(&mut self, t: &DataType, sid: usize) -> R<Resolved> {
        let plain = |ty: Type, packed: Packed| Resolved { ty, packed, unpacked: vec![], heap: vec![], param: false, origin: None, error: None };
        let packed = self.eval_dims(&t.packed, sid)?;
        let vec_of = |p: Packed| {
            let w = p.width() as u32;
            Resolved { ty: Type::Vec { w, signed: p.signed }, packed: p, unpacked: vec![], heap: vec![], param: false, origin: None, error: None }
        };
        Ok(match &t.kind {
            TypeKind::Implicit => vec_of(Packed::vector(packed, t.signed.unwrap_or(false), false)),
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
                vec_of(Packed { two_state, ..Packed::vector(dims, t.signed.unwrap_or(signed), iw.is_some()) })
            }
            TypeKind::Real(k) => plain(Type::Real, Packed { short_real: *k == RealKw::Shortreal, ..leaf64(Leaf::Real, true, None) }),
            TypeKind::String => plain(Type::Str, leaf64(Leaf::Str, false, None)),
            TypeKind::Chandle => vec_of(Packed { two_state: true, ..Packed::vector(vec![(63, 0)], false, true) }),
            TypeKind::Event => plain(Type::Event, Packed::vector(vec![], false, false)),
            // (a member of a tagged union without a value: 0 bits)
            TypeKind::Void => {
                let p = Packed { fields: Some(Rc::new(Fields { union: false, tagged: false, packed: true, fields: vec![], defaults: vec![], rand: vec![] })), two_state: true, ..Packed::vector(vec![], false, false) };
                vec_of(p)
            }
            TypeKind::Struct(st) => {
                let mut fields = Vec::new();
                for m in &st.members {
                    let r = self.resolve_dt(&m.ty, sid)?;
                    let unpacked_struct = r.packed.fields.as_ref().is_some_and(|f| !f.packed);
                    // IEEE 1800-2017 7.2.1: the members of a packed struct are integral
                    if st.packed && matches!(r.ty, Type::Real | Type::Str | Type::Class(_) | Type::Event) {
                        return self.at(m.line, |c| c.err("a member of a packed struct or union must be of an integral type"));
                    }
                    if st.packed && (unpacked_struct || !r.unpacked.is_empty() || !r.heap.is_empty()) {
                        return self.at(m.line, |c| c.err("a member of a packed struct or union cannot be an unpacked struct or array"));
                    }
                    if !m.heap.is_empty() || !r.heap.is_empty() {
                        let p = self.at(m.line, |c| c.dyn_member(st, &m.heap, &r, sid))?;
                        fields.push((m.name.clone(), p));
                        continue;
                    }
                    if !m.dims.is_empty() && (matches!(r.ty, Type::Real | Type::Str | Type::Class(_) | Type::Event) || unpacked_struct || !r.unpacked.is_empty() || !r.heap.is_empty()) {
                        return self.at(m.line, |c| c.err("an unpacked struct member array of this element type is not supported"));
                    }
                    let mut p = r.packed;
                    if !m.dims.is_empty() {
                        // an array member of an unpacked struct: a packed array of its
                        // elements
                        let mut outer = self.eval_dims(&m.dims, sid)?;
                        let elem = Rc::new(p.clone());
                        p.int_kind = false;
                        if p.fields.is_none() && p.dims.is_empty() {
                            p.dims.push((0, 0));
                        }
                        outer.append(&mut p.dims);
                        p.dims = outer;
                        p.unpacked_elem = Some(elem);
                    }
                    fields.push((m.name.clone(), p));
                }
                // (IEEE 1800-2017 7.2.2: no defaults in a struct that contains a union)
                if let Some(m) = st.members.iter().find(|m| m.default.is_some()) {
                    if fields.iter().any(|f| f.1.fields.as_ref().is_some_and(|f| f.union)) {
                        return self.at(m.line, |c| c.err("a member of a struct that contains a union cannot have a default value"));
                    }
                }
                let two_state = fields.iter().all(|x| x.1.two_state);
                let defaults = st.members.iter().map(|m| m.default.clone()).collect();
                let rand = st.members.iter().map(|m| m.rand).collect();
                let f = Fields { union: st.union, tagged: st.tagged, packed: st.packed, fields, defaults, rand };
                vec_of(Packed { fields: Some(Rc::new(f)), two_state, ..Packed::vector(packed, t.signed.unwrap_or(false), false) })
            }
            TypeKind::Enum(et) => {
                let mut p = match &et.base {
                    None => Packed { two_state: true, ..Packed::vector(vec![(31, 0)], true, true) },
                    // (an implicit base: `enum [3:0]`, `enum signed`)
                    Some(b) => {
                        // an integer atom type, or an integer vector type with at most one
                        // packed dimension (IEEE 1800-2017 6.19)
                        let r = self.resolve_dt(b, sid)?;
                        let why = if !matches!(r.ty, Type::Vec { .. }) || matches!(b.kind, TypeKind::Chandle) {
                            Some("is not an integer type")
                        } else if r.packed.fields.is_some() {
                            Some("is a struct or union")
                        } else if r.packed.enum_names.is_some() {
                            Some("is an enum")
                        } else if !r.unpacked.is_empty() || !r.heap.is_empty() {
                            Some("is an array")
                        } else if r.packed.dims.len() > 1 {
                            Some("has more than one packed dimension")
                        } else {
                            None
                        };
                        if let Some(why) = why {
                            return self.at(b.line, |c| c.err(format!("the base type of an enum {why}")));
                        }
                        r.packed
                    }
                };
                p.enum_names = Some(et.names.clone());
                p.enum_dims = p.dims.len();
                if !packed.is_empty() {
                    let mut outer = packed;
                    p.int_kind = false;
                    outer.append(&mut p.dims);
                    p.dims = outer;
                }
                vec_of(p)
            }
            TypeKind::Named { scope, name } => {
                if let Some(p) = scope {
                    self.check_class_prefix(p, sid)?;
                    // (`C::T` where class C is declared later in its scope: declared now)
                    let quiet = self.classes.quiet.replace(true);
                    let c = self.find_class(p, sid);
                    self.classes.quiet.set(quiet);
                    if let Some(c) = c.filter(|&c| self.classes.list[c as usize].scope == crate::class::UNDECLARED) {
                        self.declare_now(c)?;
                    }
                }
                let mut r = match self.find_type_name(scope.as_deref(), name, sid) {
                    Some(Named::Typedef(td, ts)) => {
                        // (IEEE 1800-2017 6.18: a type defined through itself)
                        let key = (ts, td.name.clone());
                        if self.typedefs_resolving.contains(&key) {
                            return self.err(format!("typedef '{}' is defined through itself", td.name));
                        }
                        self.typedefs_resolving.push(key);
                        let r = self.resolve_dt(&td.ty, ts);
                        self.typedefs_resolving.pop();
                        let mut r = r?;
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
                        if !td.heap.is_empty() && (!r.unpacked.is_empty() || !r.heap.is_empty() || td.heap.len() > 2) {
                            return self.err(format!("typedef '{name}': an array of queues or dynamic arrays is not supported"));
                        }
                        own.append(&mut r.unpacked);
                        r.unpacked = own;
                        if !td.heap.is_empty() {
                            r.heap = td.heap.iter().map(|h| self.heap_here(h, ts)).collect();
                        }
                        r
                    }
                    Some(Named::Param(p)) => match &p.error {
                        Some(e) => return self.err(e.to_string()),
                        None => Resolved { param: true, ..(*p).clone() },
                    },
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
                        // (the parameter of `std::mailbox` has a type as default: an untyped
                        // mailbox would take only those values)
                        if let Some(c) = c.filter(|_| full == "mailbox") {
                            let ci = &self.classes.list[c as usize];
                            if !ci.decl.params.is_empty() && ci.name == ci.decl.name && self.enclosing_class_scope(sid).is_none_or(|(_, n)| n != "mailbox") {
                                return self.err("an untyped mailbox is not supported (give its type: `mailbox #(T)`)");
                            }
                        }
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
                // dimensions after a type name are outer to the type's own (of a packed type
                // only, IEEE 1800-2017 7.4.1)
                if !packed.is_empty() {
                    if !matches!(r.ty, Type::Vec { .. }) || !r.unpacked.is_empty() || !r.heap.is_empty() {
                        return self.err(format!("packed dimensions after type '{name}', which is not a packed integral type"));
                    }
                    let mut outer = packed;
                    r.packed.int_kind = false;
                    outer.append(&mut r.packed.dims);
                    r.packed.dims = outer;
                    r.ty = Type::Vec { w: r.packed.width() as u32, signed: r.packed.signed };
                }
                r
            }
            TypeKind::SpecMember { class, name } => {
                // `C #(..)::T`: typedef T in the specialization's scope
                let cn = self.class_ref(class, sid)?;
                if let Some(c) = self.find_class(&cn, sid) {
                    self.ensure_declared(c)?;
                }
                let named = DataType { kind: TypeKind::Named { scope: Some(cn), name: name.clone() }, ..t.clone() };
                return self.resolve_dt(&named, sid);
            }
            TypeKind::Spec { scope, name, args } => {
                let full = match scope {
                    Some(p) => format!("{p}::{name}"),
                    None => name.clone(),
                };
                let c = self.specialize(&full, args, sid)?;
                if !packed.is_empty() {
                    return self.err("packed dimensions after a class type");
                }
                plain(Type::Class(c), leaf64(Leaf::Bits, false, Some(format!("$class#{c}"))))
            }
            TypeKind::VirtualInterface(n) => {
                let full = format!("virtual {n}");
                match self.find_class(&full, sid) {
                    Some(c) => plain(Type::Class(c), leaf64(Leaf::Bits, false, Some(full))),
                    None => return self.err(format!("unknown interface '{n}'")),
                }
            }
            TypeKind::TypeOf(e) => self.typeof_resolved(e, sid)?,
            TypeKind::IfaceMember { port, name } => {
                let Some(is) = self.iface_port_scope(port, sid) else {
                    return self.err(format!("'{port}' is not an interface port here"));
                };
                let named = DataType { kind: TypeKind::Named { scope: None, name: name.clone() }, ..t.clone() };
                return self.resolve_dt(&named, is);
            }
        })
    }

    /// The scope of the interface instance that interface port `port` of the module around
    /// scope `sid` connects.
    fn iface_port_scope(&self, port: &str, mut sid: usize) -> Option<usize> {
        loop {
            if let Some(&c) = self.scopes[sid].children.get(port) {
                return Some(c);
            }
            sid = self.scopes[sid].parent?;
        }
    }
}

/// A declaration's type resolved (R4 slice 3): what declarations of signals, variables,
/// ports and properties take from it.
#[derive(Clone, Debug)]
pub(crate) struct DeclTy {
    /// the kind: a net (`Wire`), or the variable kind the data type gives
    pub(crate) kind: NetKind,
    /// signed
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
        let net = d.is_net || self.nettype_of(&d.ty, sid)?;
        self.dt_decl_ty(&d.ty, net, sid)
    }

    /// Data type `dt` names a user-defined nettype (IEEE 1800-2017 6.6.7): a declaration of
    /// it is a net of the nettype's data type, with one driver only.
    pub(crate) fn nettype_of(&self, dt: &DataType, sid: usize) -> R<bool> {
        let TypeKind::Named { scope, name } = &dt.kind else { return Ok(false) };
        if !dt.packed.is_empty() || dt.signed.is_some() {
            return Ok(false);
        }
        match self.find_type_name(scope.as_deref(), name, sid) {
            Some(Named::Typedef(td, _)) => match td.nettype {
                Some(true) => self.err("a net of a nettype with a resolution function is not supported"),
                Some(false) => Ok(true),
                None => Ok(false),
            },
            _ => Ok(false),
        }
    }

    /// The declaration type of data type `dt` (of a net: `net`) in scope `sid`.
    pub(crate) fn dt_decl_ty(&mut self, dt: &DataType, net: bool, sid: usize) -> R<DeclTy> {
        let r = self.resolve_dt(dt, sid)?;
        // (IEEE 1800-2017 6.7.1: a net holds a 4-state integral or real value, or an
        // unpacked array or struct of them)
        if net && (matches!(r.ty, Type::Class(_)) || !r.heap.is_empty()) {
            return self.err("a net cannot be of a class, dynamic array, queue or associative array type");
        }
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

/// A value parameter's type resolved (`parameter T P = v`, IEEE 1800-2017 6.20.2).
pub(crate) struct ParamTy {
    /// the declared type (None: the value's type)
    pub(crate) r: Option<Resolved>,
    /// `integer`, `int` (and an enum of those): 32 bits, signed, no range of its own
    pub(crate) integer: bool,
    /// a `real`
    pub(crate) real: bool,
    /// a `string`
    pub(crate) string: bool,
    /// the range of a vector value: the declared one, the whole width of a struct or of
    /// several packed dimensions, [0:0] for a scalar `bit` or `logic`
    pub(crate) range: Option<(i64, i64)>,
    /// signed
    pub(crate) signed: bool,
    /// a 2-state type
    pub(crate) two_state: bool,
}

impl ParamTy {
    /// A struct type or one with several packed dimensions: its layout.
    pub(crate) fn layout(&self) -> Option<&Resolved> {
        self.r.as_ref().filter(|r| matches!(r.ty, Type::Vec { .. }) && (r.packed.fields.is_some() || r.packed.dims.len() > 1))
    }
}

impl<'a> Compiler<'a> {
    /// The type of value parameter `p` (declared in scope `sid`).
    pub(crate) fn param_ty(&mut self, p: &ParamDecl, sid: usize) -> R<ParamTy> {
        let Some(t) = &p.ty else {
            return Ok(ParamTy { r: None, integer: false, real: false, string: false, range: None, signed: p.signed, two_state: false });
        };
        let r = self.resolve_dt(t, sid)?;
        if !p.unpacked.is_empty() && matches!(r.ty, Type::Real | Type::Str) {
            return self.err("an unpacked array parameter without an integral data type is not supported");
        }
        let pk = &r.packed;
        let array = !p.unpacked.is_empty() || !r.unpacked.is_empty();
        let integer = matches!(r.ty, Type::Vec { w: 32, .. }) && pk.int_kind && pk.fields.is_none() && pk.dims.len() == 1;
        let range = match r.ty {
            _ if array || integer => None,
            Type::Vec { w, .. } if pk.fields.is_some() || pk.dims.len() > 1 => Some((w as i64 - 1, 0)),
            Type::Vec { .. } => Some(pk.dims.first().copied().unwrap_or((0, 0))),
            _ => None,
        };
        let (signed, two_state) = match r.ty {
            Type::Vec { signed, .. } => (signed, pk.two_state),
            _ => (false, false),
        };
        Ok(ParamTy { integer, real: r.ty == Type::Real, string: r.ty == Type::Str, range, signed, two_state, r: Some(r) })
    }
}

impl<'a> Compiler<'a> {
    /// The type of the result of function `f` declared in scope `def_scope` (None: a task or
    /// a void function).
    pub(crate) fn ret_ty(&mut self, f: &SubroutineDecl, def_scope: usize) -> R<Option<Rc<DeclTy>>> {
        let key = (f as *const SubroutineDecl, def_scope);
        if let Some(t) = self.subr.ret_tys.get(&key) {
            return Ok(t.clone());
        }
        let t = match &f.ret {
            None => None,
            Some(dt) => {
                let t = self.dt_decl_ty(dt, false, def_scope)?;
                if t.kind == NetKind::Event {
                    return self.err("a function returning an event is not supported");
                }
                Some(Rc::new(t))
            }
        };
        self.subr.ret_tys.insert(key, t.clone());
        Ok(t)
    }

    /// Function `f` (declared in scope `def_scope`) returns an unpacked array (through its
    /// result variable).
    pub(crate) fn ret_array(&mut self, f: &SubroutineDecl, def_scope: usize) -> bool {
        let Some(dt) = &f.ret else { return false };
        // (a type name may name an array type: else no need to resolve)
        if !matches!(dt.kind, TypeKind::Named { .. }) {
            return false;
        }
        let line = self.line;
        let r = self.resolve_dt(dt, def_scope);
        self.line = line;
        r.is_ok_and(|r| !r.unpacked.is_empty() && r.heap.is_empty())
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
                Named::Param(p) => p.origin,
            },
            TypeKind::SpecMember { class, name } => {
                let named = DataType { kind: TypeKind::Named { scope: Some(self.class_ref_ro(class, sid)?), name: name.clone() }, ..t.clone() };
                self.type_origin(&named, sid)
            }
            TypeKind::IfaceMember { port, name } => {
                let named = DataType { kind: TypeKind::Named { scope: None, name: name.clone() }, ..t.clone() };
                self.type_origin(&named, self.iface_port_scope(port, sid)?)
            }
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
    /// The initializer of declarator `dl` of declaration `d` in scope `sid`: as written, or
    /// the member defaults of its struct type (`full_declarator`).
    pub(crate) fn init_of(&mut self, d: &Decl, dl: &Declarator, sid: usize) -> R<Option<Expr>> {
        if dl.init.is_some() {
            return Ok(dl.init.clone());
        }
        let t = self.decl_ty(d, sid)?;
        Ok(self.full_declarator(&t, dl)?.init.clone())
    }

    /// A declarator with the defaults of its struct type's members as its initializer, when it has
    /// none.
    pub(crate) fn full_declarator<'d>(&self, t: &DeclTy, dl: &'d Declarator) -> R<std::borrow::Cow<'d, Declarator>> {
        let r = &t.r;
        // a variable of a struct type with member defaults and no initializer starts with
        // them (IEEE 1800-2017 7.2.2)
        let defaults = match (&dl.init, &r.ty) {
            (None, Type::Vec { .. }) => r.packed.member_defaults(),
            _ => None,
        };
        // (a type parameter's array type is the type's own concern)
        if r.param || (r.unpacked.is_empty() && r.heap.is_empty()) {
            let Some(init) = defaults else { return Ok(std::borrow::Cow::Borrowed(dl)) };
            if dl.heap.is_some() {
                return self.err("member defaults in the elements of a queue, dynamic or associative array are not supported");
            }
            let mut init = init;
            for _ in &dl.dims {
                init = ExprKind::Pattern(None, vec![PatItem::Default(init)]).into();
            }
            return Ok(std::borrow::Cow::Owned(Declarator { init: Some(init), ..dl.clone() }));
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
        let mut init = dl.init.clone();
        if let Some(mut x) = defaults {
            if heap.is_some() {
                return self.err("member defaults in the elements of a queue, dynamic or associative array are not supported");
            }
            for _ in &dims {
                x = ExprKind::Pattern(None, vec![PatItem::Default(x)]).into();
            }
            init = Some(x);
        }
        Ok(std::borrow::Cow::Owned(Declarator { dims, heap, inner: heaps, init, ..dl.clone() }))
    }
}

impl DeclTy {
    /// The vector of a variable of this type: its range, sign, and the packed dimensions
    /// of one with several (then the range is that of the flat vector, [W-1:0]).
    pub(crate) fn var_vector(&self) -> (i64, i64, bool, Option<crate::Dims>) {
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
    pub(crate) fn expr_dt(&mut self, t: &DataType, sid: usize) -> R<Resolved> {
        self.resolve_dt(t, sid)
    }

    /// `T'(x)` (IEEE 1800-2017 6.24.1) as the conversion it is: to a string, to a real, to an
    /// unpacked type the value with its assignment patterns of type T, else a size cast with
    /// those patterns. None if `e` is no cast to a type.
    pub(crate) fn type_cast(&mut self, e: &Expr, sid: usize) -> R<Option<Expr>> {
        let ExprKind::Cast(t, x) = &e.kind else { return Ok(None) };
        let r = self.expr_dt(t, sid)?;
        let plain = r.unpacked.is_empty() && r.heap.is_empty() && r.packed.dyn_arr.is_none();
        let call = |n: &str, args: Vec<Expr>| Expr::new(ExprKind::SysCall(n.into(), args), e.line);
        Ok(Some(match r.ty {
            Type::Str if plain => call("$__tostring", vec![(**x).clone()]),
            Type::Real if plain => call("$__toreal", vec![(**x).clone()]),
            // an unpacked array, queue or dynamic array type: the value as it is (its patterns
            // of the type), no size cast to the element's width
            _ if !plain => typed_patterns(x, t),
            _ => {
                let signed = match r.ty {
                    Type::Vec { signed, .. } => signed,
                    _ => r.packed.signed,
                };
                let width = Box::new(Expr::from(ExprKind::Num(dec(r.packed.width() as u64))));
                let sign = if signed { CastSign::Signed } else { CastSign::Unsigned };
                Expr::new(ExprKind::SizeCast { width, sign, e: Box::new(typed_patterns(x, t)) }, e.line)
            }
        }))
    }
}

/// `x` with its assignment patterns of type `t` (also in a conditional's branches).
fn typed_patterns(x: &Expr, t: &Rc<DataType>) -> Expr {
    let kind = match &x.kind {
        ExprKind::Pattern(None, items) => ExprKind::Pattern(Some(t.clone()), items.clone()),
        ExprKind::Cond(c, a, b) => ExprKind::Cond(c.clone(), Box::new(typed_patterns(a, t)), Box::new(typed_patterns(b, t))),
        k => k.clone(),
    };
    Expr::new(kind, x.line)
}

impl<'a> Compiler<'a> {
    /// The value of a type parameter: type `t` (written in scope `sid`) resolved, with the
    /// declaration of its struct or enum type and a class named by its number (so that it
    /// is found from any scope).
    pub(crate) fn type_value(&mut self, t: &DataType, sid: usize) -> R<Rc<Resolved>> {
        let mut r = self.resolve_dt(t, sid)?;
        // (another type parameter's value: the same value)
        r.param = false;
        r.origin = self.type_origin(t, sid);
        if let Type::Class(c) = r.ty {
            r.packed.class = Some(format!("$class#{c}"));
        }
        Ok(Rc::new(r))
    }

    /// Whether types `x` (in scope `sx`) and `y` (in `sy`) match (IEEE 1800-2017 6.22.1):
    /// the same built-in type, packed and unpacked dimensions and signing, or the same
    /// enum, struct or class.
    pub(crate) fn types_match(&mut self, dx: &DataType, sx: usize, dy: &DataType, sy: usize) -> R<bool> {
        if self.type_origin(dx, sx) != self.type_origin(dy, sy) {
            return Ok(false);
        }
        let (rx, ry) = (self.resolve_dt(dx, sx)?, self.resolve_dt(dy, sy)?);
        if !rx.heap.is_empty() || !ry.heap.is_empty() {
            return self.err("matching of queue, dynamic or associative array types is not supported");
        }
        let (px, py) = (&rx.packed, &ry.packed);
        let same_enum = match (&px.enum_names, &py.enum_names) {
            (Some(p), Some(q)) => Rc::ptr_eq(p, q),
            (p, q) => p.is_none() && q.is_none(),
        };
        Ok(rx.ty == ry.ty
            && same_enum
            && px.signed == py.signed
            && px.int_kind == py.int_kind
            && px.two_state == py.two_state
            && px.dims == py.dims
            && rx.unpacked == ry.unpacked)
    }
}

/// A range of constant bounds.
fn num_range((a, b): (i64, i64)) -> Range {
    (crate::types::num(a), crate::types::num(b))
}
