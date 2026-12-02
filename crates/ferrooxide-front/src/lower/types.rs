//! Data types as written for the compiler (`ast::DataType`, resolved by it), typedefs,
//! declaration heads and parameter types. Of a type name the lowering keeps only what its
//! own tables need (`TypeName`: classes, type parameters, the kind of type a forward
//! typedef names).

use super::Lower;
use crate::ast::*;
use crate::syntax::tree as t;
use crate::Result;
use std::rc::Rc;

/// What the lowering keeps of a type name (`Lower::types`): the kind of type, for forward
/// typedefs and the names of classes and type parameters (the compiler resolves the type).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TypeName {
    pub shape: Shape,
    /// a class: its name
    pub class: Option<String>,
    /// a type parameter (or `type(e)`)
    pub param: bool,
    /// a packed range is written in the type (`Decl::range_written` of an enum of it)
    pub ranged: bool,
}

impl TypeName {
    /// Class `name`.
    pub fn class(name: &str) -> TypeName {
        TypeName { class: Some(name.to_string()), ..Default::default() }
    }
}

/// The kind of a named type the forward typedefs check (IEEE 1800-2017 6.18).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Shape {
    Enum,
    Struct,
    Union,
    #[default]
    Other,
}

/// A package: its items (with those of the packages it imports) and its typedefs.
#[derive(Debug, Default)]
pub struct Package {
    /// its variables (in the package's own module) and their types
    pub vars: std::collections::HashSet<String>,
    /// its functions and tasks (in the package's own module)
    pub funcs: std::collections::HashSet<String>,
    pub types: std::collections::HashMap<String, Rc<TypeName>>,
    /// the names it declares (parameters, enum constants, variables, subroutines, types)
    pub names: std::collections::HashSet<String>,
    /// `export`ed names: name -> the package that declares it
    pub exports: std::collections::HashMap<String, String>,
    /// the classes it declares (for `extends P::C`)
    pub(crate) classes: std::collections::HashMap<String, Rc<super::class::ClassNames>>,
}

/// The width of the tag of a tagged union with `n` members: the fewest bits that hold
/// 0..n-1.
pub fn tag_bits(n: usize) -> u32 {
    usize::BITS - n.saturating_sub(1).leading_zeros()
}

/// The value of a plain literal (no x/z), possibly negated.
pub(crate) fn lit(e: &Expr) -> Option<i64> {
    match &e.kind {
        ExprKind::Num(n) if !n.fill && !n.digits.contains(['x', 'z', 'X', 'Z', '?']) => {
            i64::from_str_radix(&n.digits.replace('_', ""), n.base).ok()
        }
        ExprKind::Unary(UnOp::Neg, a) => lit(a).map(|v| -v),
        _ => None,
    }
}

pub(crate) fn num(v: i64) -> Expr {
    if v < 0 {
        ExprKind::Unary(UnOp::Neg, Box::new(ExprKind::Num(dec(-v as u64)).into())).into()
    } else {
        ExprKind::Num(dec(v as u64)).into()
    }
}

fn bin(op: BinOp, a: Expr, b: Expr) -> Expr {
    if let (Some(x), Some(y)) = (lit(&a), lit(&b)) {
        match op {
            BinOp::Add => return num(x + y),
            BinOp::Sub => return num(x - y),
            BinOp::Mul => return num(x * y),
            _ => {}
        }
    }
    match (op, lit(&a), lit(&b)) {
        (BinOp::Add, Some(0), _) => return b,
        (BinOp::Add | BinOp::Sub, _, Some(0)) => return a,
        (BinOp::Mul, Some(1), _) => return b,
        (BinOp::Mul, _, Some(1)) => return a,
        _ => {}
    }
    ExprKind::Binary(op, Box::new(a), Box::new(b)).into()
}

pub(crate) fn sub(a: Expr, b: Expr) -> Expr {
    bin(BinOp::Sub, a, b)
}

/// A declarator's unpacked dimensions, its queue, dynamic or associative dimension and
/// those of its elements (`Declarator::dims`, `heap`, `inner`).
pub(crate) type DeclDims = (Vec<Range>, Option<HeapKind>, Vec<HeapKind>);

/// `w - 1`, folded for literals.
pub fn minus_one(w: Expr) -> Expr {
    sub(w, num(1))
}

/// `$__cast(width, sign, e)`: sign 0 unsigned, 1 signed, 2 the expression's.
pub fn cast(width: Expr, e: Expr, sign: u64) -> Expr {
    ExprKind::SysCall("$__cast".into(), vec![width, ExprKind::Num(dec(sign)).into(), e]).into()
}

/// The type of a value parameter.
#[derive(Clone)]
pub(crate) struct PType {
    pub signed: bool,
    /// the declared type (None: the value's)
    pub ty: Option<DataType>,
    /// the lowering keeps the name as a variable's (`declare_var`)
    pub sv: bool,
}

/// One step after a name: `.m`, `[i]`, `[a:b]`, `(args)`.
#[derive(Clone)]
pub(crate) enum Op<'a> {
    Member(&'a str, t::Loc),
    Index(&'a t::Expr),
    Range(t::RangeKind, &'a t::Expr, &'a t::Expr),
    Call(&'a [t::Arg], t::Loc),
}

pub(crate) fn int_name(k: t::IntKw) -> &'static str {
    match k {
        t::IntKw::Bit => "bit",
        t::IntKw::Logic => "logic",
        t::IntKw::Reg => "reg",
        t::IntKw::Byte => "byte",
        t::IntKw::Shortint => "shortint",
        t::IntKw::Int => "int",
        t::IntKw::Longint => "longint",
        t::IntKw::Integer => "integer",
        t::IntKw::Time => "time",
    }
}

impl Lower {
    /// A dimension as a range (`[n]` is `[0:n-1]`).
    pub(crate) fn dim(&mut self, d: &t::Dim, loc: t::Loc) -> Result<Range> {
        match d {
            t::Dim::Range(a, b) => Ok((self.expr(a)?, self.expr(b)?)),
            t::Dim::Size(n) => {
                let n = self.expr(n)?;
                Ok((ExprKind::Num(dec(0)).into(), ExprKind::Binary(BinOp::Sub, Box::new(n), Box::new(ExprKind::Num(dec(1)).into())).into()))
            }
            t::Dim::Unsized => self.unsupported(loc, "a dynamic array"),
            t::Dim::Queue(_) => self.unsupported(loc, "a queue"),
            t::Dim::Assoc(_) => self.unsupported(loc, "an associative array"),
        }
    }

    /// The unpacked dimensions of a declarator: ranges, or the one dimension of a queue or
    /// dynamic array.
    pub(crate) fn unpacked_dims(&mut self, v: &[t::Dim], loc: t::Loc) -> Result<(Vec<Range>, Option<HeapKind>)> {
        let (dims, mut heaps) = self.unpacked_dims_all(v, loc)?;
        if heaps.len() > 1 {
            return self.unsupported(loc, "an array of queues or dynamic arrays here");
        }
        Ok((dims, heaps.pop()))
    }

    /// The unpacked dimensions of a declarator: ranges, or its queue, dynamic and associative
    /// dimensions (outermost first).
    pub(crate) fn unpacked_dims_all(&mut self, v: &[t::Dim], loc: t::Loc) -> Result<(Vec<Range>, Vec<HeapKind>)> {
        let heap = |d: &t::Dim| matches!(d, t::Dim::Unsized | t::Dim::Queue(_) | t::Dim::Assoc(_));
        if v.len() > 1 && v.iter().all(heap) {
            let mut out = Vec::new();
            for d in v {
                out.extend(self.unpacked_dims_all(std::slice::from_ref(d), loc)?.1);
            }
            return Ok((vec![], out));
        }
        let (dims, heap) = self.unpacked_dims_one(v, loc)?;
        Ok((dims, heap.into_iter().collect()))
    }

    fn unpacked_dims_one(&mut self, v: &[t::Dim], loc: t::Loc) -> Result<(Vec<Range>, Option<HeapKind>)> {
        let heap = |d: &t::Dim| matches!(d, t::Dim::Unsized | t::Dim::Queue(_) | t::Dim::Assoc(_));
        match v {
            [t::Dim::Unsized] => Ok((vec![], Some(HeapKind::Dynamic))),
            [t::Dim::Queue(max)] => {
                let max = match max {
                    Some(e) => Some(self.expr(e)?),
                    None => None,
                };
                Ok((vec![], Some(HeapKind::Queue(max))))
            }
            [t::Dim::Assoc(None)] => Ok((vec![], Some(HeapKind::Assoc(None)))),
            [t::Dim::Assoc(Some(k))] => {
                let dt = match matches!(k.kind, t::TypeKind::String) && k.packed.is_empty() {
                    true => DataType::of(TypeKind::String, k.loc),
                    false => self.data_type_req(k)?,
                };
                Ok((vec![], Some(HeapKind::Assoc(Some(Rc::new(dt))))))
            }
            v if v.iter().any(heap) => self.unsupported(loc, "an array of queues or dynamic arrays"),
            v => Ok((self.dims(v, loc)?, None)),
        }
    }

    pub(crate) fn dims(&mut self, v: &[t::Dim], loc: t::Loc) -> Result<Vec<Range>> {
        let mut out = Vec::new();
        for d in v {
            out.push(self.dim(d, loc)?);
        }
        Ok(out)
    }

    /// Packed dimensions: ranges only, `[n]` is an unpacked dimension (IEEE 1800-2017 7.4.1).
    pub(crate) fn packed_dims(&mut self, v: &[t::Dim], loc: t::Loc) -> Result<Vec<Range>> {
        if v.iter().any(|d| matches!(d, t::Dim::Size(_))) {
            return self.err(loc, "a packed dimension needs a range `[msb:lsb]` (`[n]` is an unpacked dimension)");
        }
        self.dims(v, loc)
    }

    /// The type is resolved through the type tables (struct, enum, a type name).
    fn is_sv_type(&self, ty: &t::DataType) -> bool {
        match &ty.kind {
            t::TypeKind::Struct(_) | t::TypeKind::Enum(_) | t::TypeKind::TypeOf(_) | t::TypeKind::VirtualInterface { .. } => true,
            t::TypeKind::Named(n) => n.scopes.is_empty() || n.scopes.len() == 1,
            _ => false,
        }
    }

    /// A data type as written for the compiler, or None if it is none this handles
    /// (implicit, string, ...).
    pub(crate) fn data_type(&mut self, ty: &t::DataType) -> Result<Option<DataType>> {
        Ok(self.data_type_name(ty)?.map(|x| x.0))
    }

    /// `data_type`, and what the lowering keeps of the type for a typedef of it.
    pub(crate) fn data_type_name(&mut self, ty: &t::DataType) -> Result<Option<(DataType, TypeName)>> {
        match &ty.kind {
            t::TypeKind::Struct(st) => {
                let mut members = Vec::new();
                for m in &st.members {
                    if m.rand.is_some() {
                        return self.unsupported(m.loc, "a rand struct member");
                    }
                    let mdt = match self.data_type(&m.ty)? {
                        Some(d) => d,
                        // a void member of a tagged union: no value (0 bits)
                        None if st.tagged && matches!(m.ty.kind, t::TypeKind::Void) && m.ty.packed.is_empty() => DataType::of(TypeKind::Void, m.ty.loc),
                        // a string member: a 64-bit handle
                        None if matches!(m.ty.kind, t::TypeKind::String) && m.ty.packed.is_empty() => DataType::of(TypeKind::String, m.ty.loc),
                        None => return self.err(m.loc, "expected a member type"),
                    };
                    for d in &m.decls {
                        // (IEEE 1800-2017 7.2.2: members of an unpacked struct only)
                        let default = match &d.init {
                            None => None,
                            Some(_) if st.packed || st.union => return self.err(d.loc, "a member of a packed struct or of a union cannot have a default value"),
                            Some(e) => Some(self.expr(e)?),
                        };
                        let name = self.name(&d.name, d.loc);
                        let mut member = StructMember { name, ty: mdt.clone(), dims: vec![], default, line: d.loc };
                        if !d.dims.is_empty() {
                            // an array member of an unpacked struct
                            if st.packed {
                                return self.err(d.loc, "a member of a packed struct or union cannot be an unpacked array");
                            }
                            let (dims, heap) = self.unpacked_dims(&d.dims, d.loc)?;
                            if heap.is_some() {
                                return self.unsupported(d.loc, "a queue or dynamic array as a struct member");
                            }
                            member.dims = dims;
                        }
                        members.push(member);
                    }
                }
                let dims = self.packed_dims(&ty.packed, ty.loc)?;
                let dt = DataType { kind: TypeKind::Struct(Rc::new(StructType { union: st.union, tagged: st.tagged, packed: st.packed, members })), signed: ty.signed, packed: dims, line: ty.loc };
                let shape = if st.union { Shape::Union } else { Shape::Struct };
                Ok(Some((dt, TypeName { shape, ranged: true, ..Default::default() })))
            }
            t::TypeKind::Enum(et) => {
                let (base, base_ranged) = match &et.base {
                    None => (None, false),
                    Some(b) => match self.data_type_name(b)? {
                        Some((d, n)) => (Some(d), n.ranged),
                        None if matches!(b.kind, t::TypeKind::Implicit) && b.packed.is_empty() => (Some(DataType { kind: TypeKind::Implicit, signed: b.signed, packed: vec![], line: b.loc }), false),
                        None => return self.unsupported(b.loc, "this enum base type"),
                    },
                };
                let mut names = Vec::new();
                let mut items = Vec::new();
                for it in &et.items {
                    // `name[N]`: name0 .. name(N-1); `name[N:M]`: nameN .. nameM (6.19)
                    let base_name = self.name(&it.name, it.loc);
                    let item_names: Vec<String> = match &it.range {
                        None => vec![base_name],
                        Some((a, b)) => {
                            let lit = |l: &mut Self, e: &t::Expr| -> Result<i64> {
                                let x = l.expr(e)?;
                                match super::expr::lit_index(&x) {
                                    Some(v) if v >= 0 => Ok(v),
                                    _ => l.err(e.loc, "an enum name range needs a non-negative integer literal"),
                                }
                            };
                            let (lo, hi) = match b {
                                None => {
                                    let n = lit(self, a)?;
                                    if n == 0 {
                                        return self.err(it.loc, "an enum name range of size 0");
                                    }
                                    (0, n - 1)
                                }
                                Some(b) => (lit(self, a)?, lit(self, b)?),
                            };
                            let ks: Vec<i64> = if lo <= hi { (lo..=hi).collect() } else { (hi..=lo).rev().collect() };
                            ks.iter().map(|k| format!("{base_name}{k}")).collect()
                        }
                    };
                    for (k, name) in item_names.into_iter().enumerate() {
                        let value = match (&it.value, k) {
                            (Some(e), 0) => Some(self.expr(e)?),
                            _ => None,
                        };
                        items.push(EnumItem { name: name.clone(), value, line: it.loc });
                        names.push(name);
                    }
                }
                // dimensions after the enum are outer to its base type's
                let outer = self.packed_dims(&ty.packed, ty.loc)?;
                let ranged = base_ranged || !outer.is_empty();
                let dt = DataType { kind: TypeKind::Enum(Rc::new(EnumType { base, names: Rc::new(names), items })), signed: ty.signed, packed: outer, line: ty.loc };
                Ok(Some((dt, TypeName { shape: Shape::Enum, ranged, ..Default::default() })))
            }
            t::TypeKind::Int(k) => {
                let packed = self.packed_dims(&ty.packed, ty.loc)?;
                // (an integer atom type has a range of its own, not written)
                let ranged = !packed.is_empty() && matches!(k, t::IntKw::Logic | t::IntKw::Reg | t::IntKw::Bit);
                let dt = DataType { kind: TypeKind::Int(*k), signed: ty.signed, packed, line: ty.loc };
                Ok(Some((dt, TypeName { ranged, ..Default::default() })))
            }
            t::TypeKind::Real(k) => {
                if !ty.packed.is_empty() {
                    return self.err(ty.loc, "a real type cannot have packed dimensions");
                }
                Ok(Some((DataType::of(TypeKind::Real(*k), ty.loc), TypeName::default())))
            }
            // a handle of an interface instance (IEEE 1800-2017 25.9), typed like a class
            // handle of the pseudo class `virtual X` (the compiler's `Compiler::vif_class`);
            // a modport only restricts access, parameters must match the instances'
            t::TypeKind::VirtualInterface { name, params, .. } => {
                if params.is_some() {
                    return self.unsupported(ty.loc, "a virtual interface with parameter values");
                }
                let dt = DataType::of(TypeKind::VirtualInterface(name.clone()), ty.loc);
                Ok(Some((dt, TypeName::class(&format!("virtual {name}")))))
            }
            t::TypeKind::Named(n) => {
                // `C #(..)`: a specialization of a parameterized class
                // (`C #(args)`, `C #(args)::T` as written: the compiler makes the
                // specialization)
                let spec = match (&n.params, n.scopes.as_slice()) {
                    (Some(args), [] | [t::NamePart { params: None, .. }]) => {
                        let mut v = Vec::new();
                        for a in args {
                            v.push(self.spec_conn(a)?);
                        }
                        Some(TypeKind::Spec { scope: n.scopes.first().map(|s| s.name.clone()), name: n.name.clone(), args: Rc::new(v) })
                    }
                    (None, _) => match self.spec_scope(n, ty.loc)? {
                        Some((class, _, [])) => Some(TypeKind::SpecMember { class, name: n.name.clone() }),
                        Some(_) => return self.unsupported(ty.loc, "a type name with more than one scope"),
                        None => None,
                    },
                    _ => None,
                };
                let n = &self.despec(n, ty.loc)?;
                if n.scopes.len() > 1 {
                    return self.unsupported(ty.loc, "a type name with more than one scope");
                }
                let named = |packed: Vec<Range>| {
                    let kind = spec.clone().unwrap_or_else(|| TypeKind::Named { scope: n.scopes.first().map(|s| s.name.clone()), name: n.name.clone() });
                    DataType { kind, signed: ty.signed, packed, line: ty.loc }
                };
                if let Some(s) = n.scopes.first() {
                    // `C::T`: a typedef of class C
                    if let Some(t) = self.classes.get(&s.name).and_then(|c| c.types.get(&n.name)).cloned() {
                        if !ty.packed.is_empty() {
                            return self.unsupported(ty.loc, "packed dimensions after a class type");
                        }
                        return Ok(Some((named(vec![]), (*t).clone())));
                    }
                    // `C::T` in class C (an out-of-body method): a type parameter of C
                    if self.in_class.as_deref() == Some(s.name.as_str()) {
                        if let Some(t) = self.classes.get(&s.name).and_then(|c| c.type_params.get(&n.name)).cloned() {
                            if !ty.packed.is_empty() {
                                return self.unsupported(ty.loc, "packed dimensions after a type parameter of a class");
                            }
                            return Ok(Some((named(vec![]), (*t).clone())));
                        }
                    }
                    // `pkg::T`: the package's type becomes visible here (inside `pkg` itself, its
                    // own type, found below)
                    if !self.pkg_ctx.as_ref().is_some_and(|c| c.name == s.name) {
                        let Some(p) = self.packages.get(&s.name).cloned() else { return Ok(None) };
                        let Some(t) = p.types.get(&n.name) else { return Ok(None) };
                        self.use_package(&s.name);
                        // a class of the package: named `P::C` for the compiler (visible
                        // where `P` is, e.g. as a type parameter's value in another package)
                        if let Some(c) = t.class.as_deref().filter(|c| !c.contains("::")) {
                            return Ok(Some((named(vec![]), TypeName::class(&format!("{}::{c}", s.name)))));
                        }
                        self.types.insert(n.name.clone(), t.clone());
                    }
                }
                self.note_ref(&n.name);
                if n.scopes.is_empty() {
                    self.wild_ref(&n.name, ty.loc)?;
                }
                // a typedef after the class whose method body this is: lowered here too
                // (again at its place)
                if n.scopes.is_empty() && !self.types.contains_key(&n.name) {
                    if let Some(td) = self.later_typedefs.get(&n.name).cloned() {
                        let k = self.new_typedefs.len();
                        self.typedef(&td, &[])?;
                        // (its item comes at its place)
                        self.new_typedefs.truncate(k);
                    }
                }
                let Some(mut t) = self.types.get(&n.name).map(|t| (**t).clone()) else { return Ok(None) };
                // dimensions after a type name are outer to the type's own
                let outer = self.packed_dims(&ty.packed, ty.loc)?;
                t.ranged |= !outer.is_empty();
                Ok(Some((named(outer), t)))
            }
            t::TypeKind::TypeOf(e) => {
                if !ty.packed.is_empty() || ty.signed.is_some() {
                    return self.unsupported(ty.loc, "packed dimensions or a signing after type()");
                }
                match &e.kind {
                    t::ExprKind::Type(dt) => self.data_type_name(dt),
                    // (the type of an expression: the compiler's)
                    _ => {
                        let x = self.expr(e)?;
                        Ok(Some((DataType::of(TypeKind::TypeOf(Box::new(x)), ty.loc), TypeName { param: true, ..Default::default() })))
                    }
                }
            }
            _ => Ok(None),
        }
    }

    /// A data type that must be one `data_type` handles (or a string or chandle).
    pub(crate) fn data_type_req(&mut self, ty: &t::DataType) -> Result<DataType> {
        match self.data_type(ty)? {
            Some(t) => Ok(t),
            None => match &ty.kind {
                t::TypeKind::Named(n) => self.err(ty.loc, format!("unknown type '{}'", n.name)),
                t::TypeKind::String if ty.packed.is_empty() => Ok(DataType::of(TypeKind::String, ty.loc)),
                // (a 64-bit 2-state value)
                t::TypeKind::Chandle if ty.packed.is_empty() => Ok(DataType::int(IntKw::Longint, Some(false), vec![], ty.loc)),
                _ => self.unsupported(ty.loc, "this data type"),
            },
        }
    }

    /// `typedef ...;`; `rest`: the items after it in the scope (for forward declarations).
    pub(crate) fn typedef(&mut self, td: &t::Typedef, rest: &[&t::Item]) -> Result<()> {
        match td {
            t::Typedef::Forward { kind, name, loc, .. } => {
                use crate::syntax::kw::Kw;
                if !self.types.contains_key(name) {
                    // the definition comes later in this scope: lower it now, so that uses
                    // before it know the type
                    if let Some(def) = find_typedef(rest, name) {
                        self.typedef(def, &[])?;
                        self.early.insert(def as *const t::Typedef as usize);
                    } else if find_class(rest, name) {
                        // a class declared later: its name is a class type from here on
                        self.types.insert(name.clone(), Self::class_type(name));
                    } else {
                        // (IEEE 1800-2017 6.18: defined in the same scope)
                        return self.err(*loc, format!("'{name}' is declared by a forward typedef but not defined in its scope"));
                    }
                }
                if let Some(t) = self.types.get(name) {
                    let (ok, what) = match kind {
                        Some(Kw::Enum) => (t.shape == Shape::Enum, "enum"),
                        Some(Kw::Struct) => (t.shape == Shape::Struct, "struct"),
                        Some(Kw::Union) => (t.shape == Shape::Union, "union"),
                        Some(Kw::Class) => (t.class.is_some(), "class"),
                        Some(_) => (false, "class"),
                        None => (true, ""),
                    };
                    if !ok {
                        return self.err(*loc, format!("'{name}' is declared as {what} (line {}) but defined differently", loc.line));
                    }
                }
                Ok(())
            }
            t::Typedef::IfaceType { loc, .. } => self.unsupported(*loc, "a typedef of an interface port's type"),
            t::Typedef::Type { ty, name, dims, loc } => {
                if self.early.contains(&(td as *const t::Typedef as usize)) {
                    return Ok(());
                }
                let (dt, t) = if matches!(ty.kind, t::TypeKind::String) && ty.packed.is_empty() {
                    (DataType::of(TypeKind::String, ty.loc), TypeName::default())
                } else {
                    match self.data_type_name(ty)? {
                        Some(t) => t,
                        None => return self.err(*loc, "expected a type after typedef"),
                    }
                };
                if let TypeKind::Enum(e) = &dt.kind {
                    super::set_enum_type_name(&e.names, name);
                }
                let name = self.name(name, *loc);
                let mut item = Typedef { name: name.clone(), ty: dt, dims: vec![], heap: vec![], line: *loc };
                let (_, heaps) = self.unpacked_dims_all(dims, *loc)?;
                if !heaps.is_empty() {
                    item.heap = heaps;
                } else {
                    // (an array of elements of the named type: its own dimensions are outer
                    // to those of the type, IEEE 1800-2017 7.4.5)
                    for d in dims {
                        item.dims.push(self.dim(d, *loc)?);
                    }
                }
                self.new_typedefs.push(Rc::new(item));
                self.types.insert(name, Rc::new(t));
                Ok(())
            }
        }
    }

    /// `name [= data_type]` of a type parameter; the name is a type from here on.
    pub(crate) fn type_param(&mut self, local: bool, name: &str, default: Option<&t::DataType>, loc: t::Loc) -> Result<Item> {
        let name = self.name(name, loc);
        let default = match default {
            Some(d) => Some(self.written(d)?),
            None => None,
        };
        self.types.insert(name.clone(), Rc::new(TypeName { param: true, ..Default::default() }));
        Ok(Item::TypeParam { local, name, default, line: loc })
    }

    /// The type of a value parameter.
    pub(crate) fn param_type(&mut self, ty: &t::DataType) -> Result<PType> {
        let svlike = self.is_sv_type(ty) || matches!(ty.kind, t::TypeKind::Int(t::IntKw::Byte | t::IntKw::Shortint | t::IntKw::Longint | t::IntKw::Time));
        if svlike {
            let t = self.data_type_req(ty)?;
            return Ok(PType { signed: false, ty: Some(t), sv: true });
        }
        let t = match &ty.kind {
            t::TypeKind::Implicit | t::TypeKind::Int(t::IntKw::Logic | t::IntKw::Bit | t::IntKw::Reg) => {
                let k = if matches!(ty.kind, t::TypeKind::Int(t::IntKw::Bit)) { IntKw::Bit } else { IntKw::Logic };
                let dims = self.packed_dims(&ty.packed, ty.loc)?;
                let signed = ty.signed == Some(true);
                // `parameter P` / `parameter signed P`: the value's type
                if dims.is_empty() && matches!(ty.kind, t::TypeKind::Implicit) {
                    return Ok(PType { signed, ty: None, sv: false });
                }
                // (several packed dimensions: the lowering keeps the name)
                let sv = dims.len() > 1;
                return Ok(PType { signed, ty: Some(DataType::int(k, signed.then_some(true), dims, ty.loc)), sv });
            }
            t::TypeKind::Int(k @ (t::IntKw::Integer | t::IntKw::Int)) => DataType::int(*k, ty.signed.filter(|s| !s), vec![], ty.loc),
            t::TypeKind::Real(k) => DataType::of(TypeKind::Real(*k), ty.loc),
            // a string parameter (its value is the text, as a vector; typed `string`)
            t::TypeKind::String if ty.packed.is_empty() => return Ok(PType { signed: false, ty: Some(DataType::of(TypeKind::String, ty.loc)), sv: true }),
            _ => return self.unsupported(ty.loc, "a parameter of this type"),
        };
        if !ty.packed.is_empty() {
            return self.err(ty.loc, "packed dimensions after a type that has a width");
        }
        let signed = matches!(t.kind, TypeKind::Int(_)) && ty.signed != Some(false);
        Ok(PType { signed, ty: Some(t), sv: false })
    }

    /// One `name = value` of a value parameter; `port`: in a parameter port list.
    pub(crate) fn param_assign(&mut self, local: bool, port: bool, pt: &PType, d: &t::Declarator) -> Result<ParamDecl> {
        let name = self.name(&d.name, d.loc);
        let dt = pt.ty.clone();
        let unpacked = if d.dims.is_empty() {
            Vec::new()
        } else {
            if pt.ty.is_none() {
                return self.unsupported(d.loc, "an unpacked array parameter without an integral data type");
            }
            match self.unpacked_dims(&d.dims, d.loc)? {
                (u, None) => u,
                (_, Some(_)) => return self.unsupported(d.loc, "a queue or dynamic array parameter"),
            }
        };
        // a parameter port may leave out its default (IEEE 1800 6.20.1); its instances must
        // override it
        let value = match &d.init {
            Some(v) => Some(self.expr(v)?),
            None if port && !local => None,
            None => return self.err(d.loc, format!("parameter '{name}' needs a value (only a parameter port may leave it out)")),
        };
        // (an array parameter is known with its element type, as an array variable)
        self.decl_var = if unpacked.is_empty() { pt.sv } else { pt.ty.is_some() };
        self.declare_var(&name);
        Ok(ParamDecl { local, spec: false, signed: pt.signed, ty: dt, unpacked, name, value, line: d.loc })
    }

    /// A module port declaration `dir [net] [var] ty`: an inout port is a net (IEEE 1800-2017
    /// 23.2.2.3), not `var` or `reg`.
    pub(crate) fn module_port_head(&mut self, dir: Option<Dir>, net: Option<t::NetTypeKw>, var: bool, ty: &t::DataType, loc: t::Loc) -> Result<Decl> {
        if dir == Some(Dir::Inout) && net.is_none() && (var || matches!(ty.kind, t::TypeKind::Int(t::IntKw::Reg))) {
            return self.err(loc, "an inout port cannot be a variable");
        }
        self.decl_head(dir, net, var, ty, None, None, loc)
    }

    /// A declaration head: direction, net type, `var`, data type, strength and delay.
    /// Records the type for the declarators that follow (`decl_type`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn decl_head(
        &mut self,
        dir: Option<Dir>,
        net: Option<t::NetTypeKw>,
        var: bool,
        ty: &t::DataType,
        strength: Option<&t::Strength>,
        delay: Option<&t::Delay>,
        loc: t::Loc,
    ) -> Result<Decl> {
        let line = loc;
        self.decl_var = false;
        let strength = strength.and_then(drive_strength);
        let delay = match delay {
            Some(d) => Some(self.delay(d)?),
            None => None,
        };
        if self.is_sv_type(ty) {
            let named = matches!(ty.kind, t::TypeKind::Named(_));
            let (dt, t) = match self.data_type_name(ty)? {
                Some(x) => x,
                None => (self.data_type_req(ty)?, TypeName::default()),
            };
            let range_written = t.ranged && !named;
            // (`wire T w`: a net of the type)
            let is_net = net.is_some_and(|n| n != t::NetTypeKw::Interconnect);
            let dt = Rc::new(dt);
            self.decl_var = true;
            let netk = net.map(net_type).unwrap_or_default();
            return Ok(Decl { dir, is_net, net: netk, explicit_kind: true, real_net: false, strength, delay, range_written, ty: dt, genvar: false, names: vec![], automatic: false, static_: false, konst: false, single: false, interconnect: false, line });
        }
        let mut kind = NetKind::Wire;
        let mut explicit_kind = false;
        let mut real_net = false;
        let netk = match net {
            Some(t::NetTypeKw::Interconnect) => {
                // (IEEE 1800-2017 6.6.8: a typeless net, only signing and packed dimensions)
                if !matches!(ty.kind, t::TypeKind::Implicit) {
                    return self.err(ty.loc, "an interconnect net takes no data type");
                }
                if strength.is_some() || delay.is_some() {
                    return self.err(loc, "an interconnect net takes no strength or delay");
                }
                let mut d = self.decl_head(dir, Some(t::NetTypeKw::Wire), var, ty, None, None, loc)?;
                d.interconnect = true;
                return Ok(d);
            }
            Some(n) => {
                explicit_kind = true;
                match &ty.kind {
                    t::TypeKind::Implicit | t::TypeKind::Int(t::IntKw::Logic | t::IntKw::Reg) => {}
                    t::TypeKind::Real(_) => {
                        kind = NetKind::Real;
                        real_net = true;
                    }
                    // 4-state integer types (6.7.1): a vector net of their width
                    t::TypeKind::Int(k @ (t::IntKw::Integer | t::IntKw::Time)) if ty.packed.is_empty() => {
                        let integer = *k == t::IntKw::Integer;
                        let signed = ty.signed.unwrap_or(integer);
                        let mut d = self.decl_head(dir, net, var, &t::DataType { kind: t::TypeKind::Implicit, signed: Some(signed), packed: vec![], loc: ty.loc }, None, None, loc)?;
                        d.strength = strength;
                        d.delay = delay;
                        self.decl_var = true;
                        d.ty = Rc::new(DataType { kind: TypeKind::Int(*k), signed: ty.signed, packed: vec![], line: ty.loc });
                        return Ok(d);
                    }
                    // (IEEE 1800-2017 6.7.1: a net's data type is 4-state)
                    t::TypeKind::Int(t::IntKw::Bit | t::IntKw::Byte | t::IntKw::Shortint | t::IntKw::Int | t::IntKw::Longint) => {
                        return self.err(ty.loc, "a net cannot have a 2-state data type (bit, byte, shortint, int, longint)");
                    }
                    _ => return self.unsupported(ty.loc, "a net of this data type (only 4-state types)"),
                }
                net_type(n)
            }
            None => {
                let k = match &ty.kind {
                    t::TypeKind::Implicit => None,
                    t::TypeKind::Int(t::IntKw::Logic) if !var && matches!(dir, Some(Dir::Input | Dir::Inout)) => Some(NetKind::Wire),
                    t::TypeKind::Int(t::IntKw::Logic | t::IntKw::Reg) => Some(NetKind::Reg),
                    t::TypeKind::Int(t::IntKw::Bit) => Some(NetKind::Bit),
                    t::TypeKind::Int(t::IntKw::Integer) => Some(NetKind::Integer),
                    t::TypeKind::Int(t::IntKw::Time) => Some(NetKind::Time),
                    t::TypeKind::Int(t::IntKw::Int) => Some(NetKind::Int(32)),
                    t::TypeKind::Int(t::IntKw::Byte) => Some(NetKind::Int(8)),
                    t::TypeKind::Int(t::IntKw::Shortint) => Some(NetKind::Int(16)),
                    t::TypeKind::Int(t::IntKw::Longint) => Some(NetKind::Int(64)),
                    t::TypeKind::Real(_) => Some(NetKind::Real),
                    t::TypeKind::Event => Some(NetKind::Event),
                    t::TypeKind::String => Some(NetKind::String),
                    // (IEEE 1800-2017 6.14: an opaque pointer, here a 64-bit 2-state value,
                    // `null` 0)
                    t::TypeKind::Chandle => Some(NetKind::Int(64)),
                    _ => return self.unsupported(ty.loc, "this data type"),
                };
                if let Some(k) = k {
                    kind = k;
                    explicit_kind = true;
                }
                NetType::Wire
            }
        };
        if kind == NetKind::Real && !ty.packed.is_empty() {
            return self.err(ty.loc, "a real type cannot have packed dimensions");
        }
        let dims = self.packed_dims(&ty.packed, ty.loc)?;
        let range_written = !dims.is_empty();
        let dt_kind = match &ty.kind {
            t::TypeKind::Int(k) => TypeKind::Int(*k),
            t::TypeKind::Real(k) => TypeKind::Real(*k),
            t::TypeKind::String => TypeKind::String,
            t::TypeKind::Chandle => TypeKind::Chandle,
            t::TypeKind::Event => TypeKind::Event,
            _ => TypeKind::Implicit,
        };
        let dt = Rc::new(DataType { kind: dt_kind, signed: ty.signed, packed: dims, line: ty.loc });
        // (an event is no variable of the lowering's tables)
        self.decl_var = kind != NetKind::Event;
        // `var` without a type: a logic variable (not a net, also as a port)
        if var && kind == NetKind::Wire {
            kind = NetKind::Reg;
            explicit_kind = true;
        }
        let is_net = kind == NetKind::Wire;
        Ok(Decl { dir, is_net, net: netk, explicit_kind, real_net, strength, delay, range_written, ty: dt, genvar: false, names: Vec::new(), automatic: false, static_: false, konst: false, single: false, interconnect: false, line })
    }

    /// The declarators of a declaration (after `decl_head`).
    pub(crate) fn declarators(&mut self, v: &[t::Declarator]) -> Result<Vec<Declarator>> {
        let mut out = Vec::new();
        for d in v {
            let name = self.name(&d.name, d.loc);
            let (dims, heap, inner) = self.declarator_dims_inner(&d.dims, d.loc)?;
            // (the variable is declared in its own initializer: `T e = e.first();`)
            self.declare_var(&name);
            let init = match &d.init {
                Some(e) => Some(self.expr(e)?),
                None => None,
            };
            out.push(Declarator { name, dims, heap, inner, init, line: d.loc });
        }
        Ok(out)
    }

    /// The unpacked dimensions of a declarator, or its queue or dynamic dimension (the
    /// compiler adds those of the type).
    pub(crate) fn declarator_dims(&mut self, v: &[t::Dim], loc: t::Loc) -> Result<(Vec<Range>, Option<HeapKind>)> {
        let (dims, heap, inner) = self.declarator_dims_inner(v, loc)?;
        if !inner.is_empty() {
            return self.unsupported(loc, "an array of queues or dynamic arrays here");
        }
        Ok((dims, heap))
    }

    /// `declarator_dims`, also of a queue, dynamic or associative array of queues, dynamic
    /// or associative arrays (`a[string][$]`): their kinds (the third).
    pub(crate) fn declarator_dims_inner(&mut self, v: &[t::Dim], loc: t::Loc) -> Result<DeclDims> {
        let (dims, mut inner) = self.unpacked_dims_all(v, loc)?;
        let heap = (!inner.is_empty()).then(|| inner.remove(0));
        if heap.is_some() && !dims.is_empty() {
            return self.unsupported(loc, "a queue or dynamic array of unpacked arrays");
        }
        Ok((dims, heap, inner))
    }

    /// Note a declared name: a variable (`decl_var`, the names of package variables), or
    /// none that hides one.
    pub(crate) fn declare_var(&mut self, name: &str) {
        if self.decl_var {
            self.vars.insert(name.to_string());
        } else {
            self.vars.remove(name);
        }
    }

}

/// The definition of a forward-declared type later in the scope.
/// A class named `name` is declared in `rest` (or in a generate block there).
fn find_class(rest: &[&t::Item], name: &str) -> bool {
    rest.iter().any(|it| match it {
        t::Item::Class(c) => c.name == name,
        t::Item::Generate(v, _) => find_class(&v.iter().collect::<Vec<_>>(), name),
        _ => false,
    })
}

fn find_typedef<'a>(rest: &[&'a t::Item], name: &str) -> Option<&'a t::Typedef> {
    for it in rest {
        match it {
            t::Item::Typedef(td @ t::Typedef::Type { name: n, .. }) if n == name => return Some(td),
            t::Item::Generate(v, _) => {
                let r: Vec<&t::Item> = v.iter().collect();
                if let Some(td) = find_typedef(&r, name) {
                    return Some(td);
                }
            }
            _ => {}
        }
    }
    None
}

pub(crate) fn net_type(n: t::NetTypeKw) -> NetType {
    use t::NetTypeKw as N;
    match n {
        N::Tri0 => NetType::Tri0,
        N::Tri1 => NetType::Tri1,
        N::Supply0 => NetType::Supply0,
        N::Supply1 => NetType::Supply1,
        N::Wand | N::Triand => NetType::Wand,
        N::Wor | N::Trior => NetType::Wor,
        N::Trireg => NetType::Trireg,
        _ => NetType::Wire,
    }
}

/// `(strength0, strength1)`: levels 0 = highz .. 7 = supply, a missing one strong; charge
/// strengths give None.
pub(crate) fn drive_strength(s: &t::Strength) -> Option<(u8, u8)> {
    let t::Strength::Drive(a, b) = s else { return None };
    let (mut s0, mut s1) = (6u8, 6u8);
    for k in std::iter::once(*a).chain(*b) {
        let s = k.as_str();
        let lvl = match &s[..s.len() - 1] {
            "supply" => 7,
            "strong" => 6,
            "pull" => 5,
            "weak" => 3,
            "highz" => 0,
            _ => continue,
        };
        if s.ends_with('0') {
            s0 = lvl;
        } else {
            s1 = lvl;
        }
    }
    Some((s0, s1))
}
