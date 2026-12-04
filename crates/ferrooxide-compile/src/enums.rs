//! Enum types in the compiler: which signals, struct members, class properties and function
//! results hold an enum, the enum type of an expression, and the assignment rule (IEEE
//! 1800-2017 6.19.3): a variable of an enum type takes only a value of that type, else an
//! explicit cast.
//!
//! The compiler declares an enum's constants in the scope that declares its type
//! (`declare_enum`). An enum type is its list of constant names (`EnumType::names`, one
//! shared list per declared enum) together with that scope, so an enum declared in a module
//! is a different type in each instance. Every explicit cast (`T'(x)`, `N'(x)`) is
//! taken as one to the target's enum, whatever its type (this lets `E2'(x)` into a variable
//! of type E1 pass, never rejects valid code).

use crate::*;
use std::collections::HashMap;

/// The enum types seen so far.
#[derive(Default)]
pub(crate) struct Enums {
    /// (constant list, declaring scope) -> id
    ids: HashMap<(usize, usize), u32>,
    /// constant list -> the scopes that declare its constants (one per module instance)
    owners: HashMap<usize, Vec<usize>>,
    /// (declaring scope, constant) -> the id of its enum
    pub(crate) consts: HashMap<(usize, String), u32>,
    /// signals (of arrays: their elements) of an enum type -> id
    pub(crate) sigs: HashMap<u32, u32>,
    /// queues and dynamic arrays of an enum type -> the id of their elements' enum
    pub(crate) dyn_sigs: HashMap<u32, u32>,
    /// the values of each enum's constants so far, with their names
    values: HashMap<u32, Vec<(Const, String)>>,
}

/// The enum type of an expression.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum EnumOf {
    /// not an enum
    No,
    /// the enum with this id
    Id(u32),
    /// an explicit cast (target type not known here)
    Cast,
}

impl<'a> Compiler<'a> {
    /// The constants of enum type `e` (declared in scope `sid`), in order, as local
    /// parameters of the base type: each the value written, else the previous one plus 1
    /// (the first 0). Once per scope.
    pub(crate) fn declare_enum(&mut self, e: &Rc<EnumType>, sid: usize) -> R<()> {
        if self.enums.ids.contains_key(&(Rc::as_ptr(&e.names) as usize, sid)) {
            return Ok(());
        }
        let line = self.line;
        // the base type: its range and signing (none: `int`)
        let int: DataType = DataType::int(ferrooxide_front::ast::IntKw::Int, None, vec![], e.items.first().map_or(line, |i| i.line));
        let base = e.base.as_ref().unwrap_or(&int);
        if base.line != Loc::NONE {
            self.line = base.line;
        }
        let r = self.resolve_dt(base, sid)?;
        self.line = line;
        let p = &r.packed;
        let signed = p.signed;
        let range = p.dims.first().copied().filter(|_| p.dims.len() == 1);
        let width = p.width() as u32;
        // the type of the constants: a vector of the base type's range (a 1-bit base: the
        // value's type)
        let ty = range.map(|(a, b)| {
            let n = |v: i64| -> Expr { if v < 0 { ExprKind::Unary(UnOp::Neg, Box::new(ExprKind::Num(dec(v.unsigned_abs())).into())).into() } else { ExprKind::Num(dec(v as u64)).into() } };
            let k = if p.two_state { ferrooxide_front::ast::IntKw::Bit } else { ferrooxide_front::ast::IntKw::Logic };
            DataType::int(k, Some(signed), vec![(n(a), n(b))], base.line)
        });
        let mut prev: Option<&str> = None;
        for it in &e.items {
            self.line = it.line;
            let value = match &it.value {
                Some(v) => {
                    // (IEEE 1800-2017 6.19: a 2-state enum has no x or z values; a sized
                    // value has the base type's width)
                    if let ExprKind::Num(n) = &v.kind {
                        if p.two_state && n.digits.contains(['x', 'z']) {
                            return self.err(format!("enum constant '{}': a 2-state enum cannot have an x or z value", it.name));
                        }
                        if let Some(s) = n.size.filter(|&s| s != width) {
                            return self.err(format!("enum constant '{}': a sized value of {s} bits for an enum of {width} bits", it.name));
                        }
                    }
                    v.clone()
                }
                None => match prev {
                    Some(p) => ExprKind::Binary(BinOp::Add, Box::new(ExprKind::Ident(p.to_string()).into()), Box::new(ExprKind::Num(dec(1)).into())).into(),
                    None => ExprKind::Num(dec(0)).into(),
                },
            };
            let pd = ParamDecl { local: true, spec: false, signed, ty: ty.clone(), unpacked: vec![], name: it.name.clone(), value: Some(value), line: it.line };
            self.declare_const(&pd, None, Some(&e.names), sid)?;
            prev = Some(&it.name);
        }
        self.line = line;
        Ok(())
    }

    /// The id of the enum with constants `names` declared in scope `sid` (made on first use).
    fn enum_key(&mut self, names: &Rc<Vec<String>>, sid: usize) -> u32 {
        let key = (Rc::as_ptr(names) as usize, sid);
        let next = self.enums.ids.len() as u32;
        let id = *self.enums.ids.entry(key).or_insert(next);
        let owners = self.enums.owners.entry(key.0).or_default();
        if !owners.contains(&sid) {
            owners.push(sid);
        }
        id
    }

    /// Enum constant `p` declared in scope `sid` (`en`: the names of its enum).
    pub(crate) fn enum_const(&mut self, p: &ParamDecl, pt: &crate::resolve::ParamTy, en: Option<&Rc<Vec<String>>>, sid: usize) {
        // a parameter of an enum type: a value of that enum
        if let (None, Some(r)) = (en, &pt.r) {
            let t = &r.packed;
            if let Some(names) = t.enum_names.as_ref().filter(|_| t.dims.len() == t.enum_dims && t.fields.is_none() && p.unpacked.is_empty()) {
                let id = self.enum_id(&names.clone(), sid);
                if id != NONE {
                    self.enums.consts.insert((sid, p.name.clone()), id);
                }
            }
            return;
        }
        let Some(names) = en else { return };
        let id = self.enum_key(names, sid);
        self.enums.consts.insert((sid, p.name.clone()), id);
    }

    /// Enum constant `p` (of scope `sid`) has value `v`: no other constant of its enum may
    /// have the same value (IEEE 1800-2017 6.19).
    pub(crate) fn enum_value(&mut self, p: &ParamDecl, v: &Sym, sid: usize) -> R<()> {
        let (Some(&id), Sym::Const(c)) = (self.enums.consts.get(&(sid, p.name.clone())), v) else { return Ok(()) };
        let vals = self.enums.values.entry(id).or_default();
        // (declared again: a subroutine compiled once more)
        if vals.iter().any(|(_, n)| *n == p.name) {
            return Ok(());
        }
        if let Some((_, other)) = vals.iter().find(|(x, _)| x == c) {
            let other = other.clone();
            return self.err(format!("enum constant '{}' has the same value as '{other}'", p.name));
        }
        vals.push((c.clone(), p.name.clone()));
        Ok(())
    }

    /// The scope that declares the constants of enum `id` (its constant list at `ptr`).
    pub(crate) fn enum_owner(&self, ptr: usize, id: u32) -> Option<usize> {
        self.enums.owners.get(&ptr)?.iter().copied().find(|&o| self.enums.ids.get(&(ptr, o)) == Some(&id))
    }

    /// The id of the enum with constants `names` used in scope `sid`: the one whose
    /// constants are declared in `sid` or a scope around it, else (a package's) the first
    /// (NONE: no constants of it were declared).
    pub(crate) fn enum_id(&mut self, names: &Rc<Vec<String>>, sid: usize) -> u32 {
        let ptr = Rc::as_ptr(names) as usize;
        let Some(owners) = self.enums.owners.get(&ptr) else { return NONE };
        let mut x = Some(sid);
        let mut owner = owners[0];
        while let Some(s) = x {
            if owners.contains(&s) {
                owner = s;
                break;
            }
            x = self.scopes[s].parent.or(self.scopes[s].inst_parent);
        }
        self.enums.ids[&(ptr, owner)]
    }

    /// The enum id of a value of type `p` used in scope `sid` (NONE: not an enum; a packed
    /// array of enums is none either).
    pub(crate) fn packed_enum(&mut self, p: &types::Packed, sid: usize) -> u32 {
        match &p.enum_names {
            Some(n) if p.dims.len() == p.enum_dims && p.fields.is_none() => self.enum_id(&n.clone(), sid),
            _ => NONE,
        }
    }

    /// The scope that declares constant `name` as seen from `sid`, and its name there.
    fn const_scope(&self, name: &str, mut sid: usize) -> Option<(usize, String)> {
        if let Some((p, n)) = name.split_once("::") {
            return Some((self.member_scope(self.prefix_scope(p, sid)?, n), n.to_string()));
        }
        loop {
            if self.scopes[sid].syms.contains_key(name) {
                return Some((sid, name.to_string()));
            }
            if let Some(&p) = self.scopes[sid].name_import(name) {
                if self.scopes[p].syms.contains_key(name) {
                    return Some((p, name.to_string()));
                }
            }
            for &p in &self.scopes[sid].imports {
                if self.scopes[p].syms.contains_key(name) {
                    return Some((p, name.to_string()));
                }
            }
            sid = self.scopes[sid].parent?;
        }
    }

    /// The enum type of `e`.
    pub(crate) fn enum_of(&mut self, e: &Expr, sid: usize) -> R<EnumOf> {
        // `C::x` of a class's constant or static property: as named in the class's scope
        if let ExprKind::ClassMember { .. } = &e.kind {
            if let Some((n, s)) = self.class_member(e, sid)? {
                return self.enum_of(&n, s);
            }
        }
        // (`v.next` of an enum variable the lowering did not know the type of)
        if let ExprKind::Call(name, args) = &e.kind {
            if let Some(mc) = self.enum_call(name, args, sid) {
                return self.enum_of(&mc, sid);
            }
        }
        // an enum method of a type parameter's enum variable that gives a value of it
        if let ExprKind::MethodCall(o, m, _) = &e.kind {
            if matches!(m.as_str(), "first" | "last" | "next" | "prev") {
                if let Some(id) = self.var_enum(o, sid) {
                    return Ok(EnumOf::Id(id));
                }
                // (of any enum value; not of a queue or an array, whose methods they are)
                if self.handle_class(o, sid)?.is_none() && self.dyn_arr_type(o, sid)?.is_none() && matches!(self.type_of(o, sid), Ok(crate::types::Type::Vec { .. })) {
                    if let EnumOf::Id(id) = self.enum_of(o, sid)? {
                        return Ok(EnumOf::Id(id));
                    }
                }
            }
        }
        Ok(match &e.kind {
            ExprKind::Ident(_) | ExprKind::Hier(_) | ExprKind::Index(..) => {
                // an enum constant (also through a hierarchical name: `top.A`)
                let konst = match &e.kind {
                    ExprKind::Ident(n) if matches!(self.lookup(n, sid), Some(Sym::Const(_))) => self.const_scope(n, sid),
                    ExprKind::Hier(p) if matches!(self.lookup_hier(p, sid), Some(Sym::Const(_))) => {
                        self.hier_scope(&p[..p.len() - 1], sid).map(|s| (s, p[p.len() - 1].clone()))
                    }
                    _ => None,
                };
                if let Some(k) = konst {
                    return Ok(self.enums.consts.get(&k).map_or(EnumOf::No, |&id| EnumOf::Id(id)));
                }
                // a variable, or a whole element of an array
                let mut nidx = 0;
                let mut base = e;
                while let ExprKind::Index(a, _) = &base.kind {
                    nidx += 1;
                    base = a;
                }
                let sym = match &base.kind {
                    ExprKind::Ident(n) => self.lookup(n, sid),
                    ExprKind::Hier(p) => self.lookup_hier(p, sid),
                    _ => None,
                };
                if let Some(Sym::Sig(s)) = sym {
                    // an element of a queue, dynamic or associative array of an enum
                    if nidx == 1 && matches!(self.sig_type(s), crate::types::Type::Dyn { .. }) {
                        return Ok(self.enums.dyn_sigs.get(&s).map_or(EnumOf::No, |&id| EnumOf::Id(id)));
                    }
                    let i = self.sig(s);
                    let nun = if i.depth > 0 { self.sigs.md_dims.get(&s).map_or(1, |d| d.len()) } else { 0 };
                    if nidx == nun {
                        return Ok(self.enums.sigs.get(&s).map_or(EnumOf::No, |&id| EnumOf::Id(id)));
                    }
                    // an element of a packed array of an enum (with a vector base type: its
                    // own dimension is the last)
                    if let Some(l) = self.layout(s).filter(|l| l.fields.is_none() && nidx > nun && l.dims.len() == nidx - nun + l.enum_dims) {
                        let mut el = (*l).clone();
                        el.dims.drain(..nidx - nun);
                        let id = self.packed_enum(&el, sid);
                        if id != NONE {
                            return Ok(EnumOf::Id(id));
                        }
                    }
                    return Ok(EnumOf::No);
                }
                if matches!(&e.kind, ExprKind::Index(..)) {
                    self.prop_enum(e, sid)?
                } else {
                    EnumOf::No
                }
            }
            ExprKind::Member(..) => {
                let p = self.prop_enum(e, sid)?;
                if p != EnumOf::No {
                    return Ok(p);
                }
                match self.target_layout(e, sid) {
                    Some(p) => match self.packed_enum(&p, sid) {
                        NONE => EnumOf::No,
                        id => EnumOf::Id(id),
                    },
                    None => EnumOf::No,
                }
            }
            ExprKind::Cond(_, a, b) => {
                let (x, y) = (self.enum_of(a, sid)?, self.enum_of(b, sid)?);
                match (x, y) {
                    (EnumOf::Cast, y) => y,
                    (x, EnumOf::Cast) => x,
                    (x, y) if x == y => x,
                    _ => EnumOf::No,
                }
            }
            ExprKind::SizeCast { .. } => EnumOf::Cast,
            ExprKind::Cast(..) => EnumOf::Cast,
            ExprKind::Call(n, _) => match self.lookup_func(n, sid) {
                Some((f, fs)) => self.ret_enum(f, fs),
                None => EnumOf::No,
            },
            // a method's result (IEEE 1800-2017 8.6)
            ExprKind::MethodCall(o, m, _) => match self.handle_class(o, sid).ok().flatten().and_then(|c| self.find_method(c, m)) {
                Some((f, owner)) => {
                    let fs = self.class_scope(owner);
                    self.ret_enum(f, fs)
                }
                None => EnumOf::No,
            },
            ExprKind::StaticCall(cn, m, _) => match self.class_ref_ro(cn, sid).and_then(|cn| self.find_class(&cn, sid)).and_then(|c| self.find_method(c, m)) {
                Some((f, owner)) => {
                    let fs = self.class_scope(owner);
                    self.ret_enum(f, fs)
                }
                None => EnumOf::No,
            },
            _ => EnumOf::No,
        })
    }

    /// The enum type of the result of `f` (declared in scope `fs`).
    fn ret_enum(&mut self, f: &SubroutineDecl, fs: usize) -> EnumOf {
        let line = self.line;
        let rt = self.ret_ty(f, fs);
        self.line = line;
        let Ok(Some(rt)) = rt else { return EnumOf::No };
        let t = &rt.r.packed;
        match t.enum_names.clone().filter(|_| t.dims.len() == t.enum_dims && rt.r.unpacked.is_empty()) {
            Some(names) => match self.enum_id(&names, fs) {
                NONE => EnumOf::No,
                id => EnumOf::Id(id),
            },
            None => EnumOf::No,
        }
    }

    /// The enum type of a class property (or an element of an array property) `e`.
    fn prop_enum(&mut self, e: &Expr, sid: usize) -> R<EnumOf> {
        if self.classes.list.is_empty() {
            return Ok(EnumOf::No);
        }
        let id = match &e.kind {
            ExprKind::Member(b, m) => match self.handle_class(b, sid)? {
                // (a whole array property: its elements are checked one by one)
                Some(c) if self.classes.list[c as usize].props.iter().any(|p| p.name == *m) => match self.prop(c, m)? {
                    p if p.dims.is_empty() => p.enum_id,
                    _ => NONE,
                },
                // a constant of the class (`obj.A`)
                Some(c) => {
                    let scope = self.classes.list[c as usize].scope;
                    self.enums.consts.get(&(scope, m.clone())).copied().unwrap_or(NONE)
                }
                None => NONE,
            },
            ExprKind::Index(a, _) => match self.prop_elem(e, sid)? {
                Some((_, p, _)) => p.enum_id,
                // an element of a queue, dynamic or associative array property
                None => match &a.kind {
                    ExprKind::Member(b, m) => match self.handle_class(b, sid)? {
                        Some(c) => match self.prop(c, m) {
                            Ok(p) if matches!(p.ty, crate::types::Type::Dyn { elem, .. } if elem.nested == NONE) => p.enum_id,
                            _ => NONE,
                        },
                        None => NONE,
                    },
                    _ => NONE,
                },
            },
            _ => NONE,
        };
        Ok(if id == NONE { EnumOf::No } else { EnumOf::Id(id) })
    }

    /// A value `rhs` stored into a target of enum `want` (NONE: no enum, nothing to check).
    pub(crate) fn check_enum(&mut self, want: u32, rhs: &Expr, sid: usize) -> R<()> {
        if want == NONE {
            return Ok(());
        }
        match self.enum_of(rhs, sid)? {
            EnumOf::Cast => Ok(()),
            EnumOf::Id(id) if id == want => Ok(()),
            EnumOf::Id(_) => self.err("an enum value assigned to a target of another enum type (it needs a cast)"),
            // (a name not declared: that error first)
            EnumOf::No => match &rhs.kind {
                ExprKind::Ident(n) if self.lookup(n, sid).is_none() => self.err(format!("undeclared identifier '{n}'")),
                _ => self.err("a value that is not of the target's enum type needs a cast to it"),
            },
        }
    }

    /// `lhs = rhs`: an enum target takes only a value of its type.
    pub(crate) fn check_enum_assign(&mut self, lhs: &Expr, rhs: &Expr, sid: usize) -> R<()> {
        if self.enums.ids.is_empty() {
            return Ok(());
        }
        // one queue or dynamic array assigned to another: the same element enum (or none)
        if let (Some((l, _)), Some((r, _))) = (self.dyn_var(lhs, sid), self.dyn_var(rhs, sid)) {
            let (a, b) = (self.enums.dyn_sigs.get(&l), self.enums.dyn_sigs.get(&r));
            if a != b {
                return self.err("arrays assigned to each other need equivalent element types (the enum types differ)");
            }
        }
        let want = match self.enum_of(lhs, sid)? {
            EnumOf::Id(id) => id,
            _ => return Ok(()),
        };
        self.check_enum(want, rhs, sid)
    }

    /// Queue or dynamic array `s` declared with data type `t` in scope `sid`: the enum of its
    /// elements, if any.
    pub(crate) fn dyn_enum(&mut self, s: u32, t: &crate::types::Packed, sid: usize) {
        let Some(names) = t.enum_names.clone().filter(|_| t.dims.len() == t.enum_dims) else { return };
        let id = self.enum_id(&names, sid);
        if id != NONE {
            self.enums.dyn_sigs.insert(s, id);
        }
    }

    /// Argument `a` of port `ps`: an enum input takes a value of its type (`into`); an output
    /// copied to an enum argument must be of the argument's type.
    pub(crate) fn check_enum_arg(&mut self, ps: u32, a: &Expr, sid: usize, into: bool) -> R<()> {
        if self.enums.ids.is_empty() || matches!(&a.kind, ExprKind::EmptyArg) {
            return Ok(());
        }
        let port = self.enums.sigs.get(&ps).copied().unwrap_or(NONE);
        if into {
            return self.check_enum(port, a, sid);
        }
        match self.enum_of(a, sid)? {
            EnumOf::Id(id) if id != port => self.err("an output argument of an enum type needs a port of that enum type"),
            _ => Ok(()),
        }
    }
}

/// `c` as a sized binary literal.
fn const_lit(c: &Const) -> Expr {
    let digits: String = (0..c.w)
        .rev()
        .map(|i| match c.bit(i) {
            (0, 0) => '0',
            (1, 0) => '1',
            (0, _) => 'z',
            _ => 'x',
        })
        .collect();
    ExprKind::Num(Number { size: Some(c.w), signed: c.signed, base: 2, based: true, digits, fill: false }).into()
}

impl<'a> Compiler<'a> {
    /// The values of enum `id`'s constants.
    pub(crate) fn enum_values(&self, id: u32) -> Vec<Const> {
        self.enums.values.get(&id).map(|v| v.iter().map(|x| x.0.clone()).collect()).unwrap_or_default()
    }

    /// The enum of variable `e` (none for anything else).
    pub(crate) fn var_enum(&self, e: &Expr, sid: usize) -> Option<u32> {
        let sym = match &e.kind {
            ExprKind::Ident(n) => self.lookup(n, sid)?,
            ExprKind::Hier(p) => self.lookup_hier(p, sid)?,
            _ => return None,
        };
        match sym {
            // (not an array of an enum: `num`, `first`, ... are its methods)
            Sym::Sig(s) if self.sig(s).depth == 0 && !matches!(self.sig_type(s), crate::types::Type::Dyn { .. }) => self.enums.sigs.get(&s).copied(),
            _ => None,
        }
    }

    /// `v.first()`, `.last()`, `.num()`, `.next(N)`, `.prev(N)`, `.name()` of an enum
    /// variable whose enum only elaboration knows (declared with a type parameter): the
    /// expression it stands for, as the lowering writes it for other enum variables (IEEE
    /// 1800-2017 6.19.5). None for any other expression.
    pub(crate) fn enum_method(&self, e: &Expr, sid: usize) -> R<Option<Expr>> {
        self.enum_method_of(e, None, sid)
    }

    /// `enum_method` of a value of enum `id` (None: of an enum variable).
    pub(crate) fn enum_method_of(&self, e: &Expr, id: Option<u32>, sid: usize) -> R<Option<Expr>> {
        let ExprKind::MethodCall(o, m, args) = &e.kind else { return Ok(None) };
        if !matches!(m.as_str(), "first" | "last" | "num" | "next" | "prev" | "name") {
            return Ok(None);
        }
        let Some(id) = id.or_else(|| self.var_enum(o, sid)) else { return Ok(None) };
        let vals = self.enums.values.get(&id).cloned().unwrap_or_default();
        let n = vals.len();
        if n == 0 {
            return Ok(None);
        }
        let w = vals[0].0.w;
        let bx = |e: Expr| Box::new(e);
        let chain = |val: &dyn Fn(usize) -> Expr, dflt: Expr| -> Expr {
            (0..n).rev().fold(dflt, |acc, i| {
                let c = ExprKind::Binary(BinOp::CaseEq, o.clone(), bx(const_lit(&vals[i].0)));
                ExprKind::Cond(bx(c.into()), bx(val(i)), bx(acc)).into()
            })
        };
        let x: Expr = ExprKind::Num(Number { size: Some(w), signed: false, base: 2, based: true, digits: "x".into(), fill: true }).into();
        let x: Expr = ExprKind::SizeCast { width: bx(ExprKind::Num(dec(w as u64)).into()), sign: CastSign::Operand, e: bx(x) }.into();
        Ok(Some(match m.as_str() {
            "first" => const_lit(&vals[0].0),
            "last" => const_lit(&vals[n - 1].0),
            "num" => ExprKind::Num(dec(n as u64)).into(),
            // (a string, not the vector of its characters)
            "name" => ExprKind::SysCall("$__str".into(), vec![chain(&|i| ExprKind::Str(vals[i].1.clone()).into(), ExprKind::Str(String::new()).into())]).into(),
            _ => {
                let k = match args.as_slice() {
                    [] => 1,
                    [Expr { kind: ExprKind::Num(a), .. }] => match Const::from_number(a).ok().and_then(|c| c.to_i64()) {
                        Some(k) if k >= 0 => k as usize,
                        _ => return self.err(format!(".{m}() needs a count of at least 0")),
                    },
                    [a] => {
                        // a count known only in elaboration or at run time: the constant
                        // `k` steps from each value
                        if crate::expr::has_call(a) || n > 64 {
                            return self.unsupported(&format!("this count of .{m}()"));
                        }
                        let num = |k: usize| -> Expr { ExprKind::Num(dec(k as u64)).into() };
                        let r: Expr = ExprKind::Binary(BinOp::Mod, bx(a.clone()), bx(num(n))).into();
                        let val = |i: usize| -> Expr {
                            let pos: Expr = if m == "next" {
                                ExprKind::Binary(BinOp::Add, bx(num(i)), bx(r.clone())).into()
                            } else {
                                ExprKind::Binary(BinOp::Sub, bx(num(i + n)), bx(r.clone())).into()
                            };
                            let pos: Expr = ExprKind::Binary(BinOp::Mod, bx(pos), bx(num(n))).into();
                            (0..n).rev().fold(x.clone(), |acc, j| {
                                let c = ExprKind::Binary(BinOp::Eq, bx(pos.clone()), bx(num(j)));
                                ExprKind::Cond(bx(c.into()), bx(const_lit(&vals[j].0)), bx(acc)).into()
                            })
                        };
                        return Ok(Some(chain(&val, x.clone())));
                    }
                    _ => return self.err(format!(".{m}() takes at most one argument")),
                };
                let step = if m == "next" { k % n } else { n - k % n };
                chain(&|i| const_lit(&vals[(i + step) % n].0), x)
            }
        }))
    }
}

impl<'a> Compiler<'a> {
    /// A call `v.m` (or `a.b.v.m`) of enum method `m` of an enum variable the lowering did
    /// not know the type of (a `foreach` loop variable of an enum key): the method call.
    pub(crate) fn enum_call(&self, name: &str, args: &[Expr], sid: usize) -> Option<Expr> {
        let (base, m) = name.rsplit_once('.')?;
        if !["first", "last", "num", "next", "prev", "name"].contains(&m) {
            return None;
        }
        let parts: Vec<String> = base.split('.').map(String::from).collect();
        let (sym, e) = if parts.len() == 1 {
            (self.lookup(base, sid)?, ExprKind::Ident(base.to_string()))
        } else {
            (self.lookup_hier(&parts, sid)?, ExprKind::Hier(parts))
        };
        let Sym::Sig(s) = sym else { return None };
        self.enums.sigs.contains_key(&s).then(|| ExprKind::MethodCall(Box::new(e.into()), m.to_string(), args.to_vec()).into())
    }
}
