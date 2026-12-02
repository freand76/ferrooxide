//! Classes: properties, methods, `this` and `super`.
//!
//! Names of the class's members in its methods stay as written: the compiler reaches them
//! through `this` (`ferrooxide-compile/src/this.rs`). A static property is a variable of the
//! class's scope (`ClassDecl::static_props`); `C::p` names it as `C.p`.

use super::{Lower, SvType};
use crate::ast::*;
use crate::syntax::kw::Kw;
use crate::syntax::tree as t;
use crate::Result;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The names of a class (with those of its base classes) the lowering needs: `C::x` of a
/// static property or method, types and constants.
#[derive(Debug, Default, Clone)]
pub(crate) struct ClassNames {
    /// the methods (`C::f(..)`)
    pub methods: HashSet<String>,
    /// static properties (variables of the class's scope: `C::x`, one per specialization
    /// of a parameterized class)
    pub statics: HashSet<String>,
    /// typedefs declared in the class (`C::T`)
    pub types: HashMap<String, Rc<SvType>>,
    /// parameters and enum constants declared in the class (`C::P`, `obj.P`)
    pub consts: HashSet<String>,
    /// type parameters of the class and its base classes (types in a derived class too)
    pub type_params: HashMap<String, Rc<SvType>>,
    /// a class declared later (`typedef class C;`) or a specialization of one: its names
    /// are not known yet
    pub later: bool,
    /// a parameterized class (not a specialization of one): outside the class, `C::x`
    /// needs parameter values (`C #(..)::x`)
    pub parameterized: bool,
    /// an interface class
    pub interface: bool,
    /// the pure constraints (IEEE 1800-2017 18.5.2) of the class and its base classes that
    /// no class overrides yet
    pub pure_constraints: HashSet<String>,
    /// the types, parameters and constants of the class (also inherited ones) -> the class
    /// declaring them (name conflicts of interface classes, IEEE 1800-2017 8.26.6)
    pub origins: HashMap<String, String>,
}

impl Lower {
    /// A name class `class` declares: an error when it declares it already.
    fn own_name(&self, own: &mut HashSet<String>, n: &str, line: Loc, class: &str) -> Result<()> {
        if !own.insert(n.to_string()) {
            return self.err(line, format!("'{n}' is already declared in class '{class}'"));
        }
        Ok(())
    }

    /// The constants of enum type `e` declared in class `class`: names of its own.
    fn own_enum(&self, own: &mut HashSet<String>, e: &EnumType, names: &mut ClassNames, class: &str) -> Result<()> {
        for it in &e.items {
            self.own_name(own, &it.name, it.line, class)?;
            names.origins.insert(it.name.clone(), class.to_string());
        }
        Ok(())
    }

    /// `class name [#(params)] [extends base]; items endclass`
    /// `rest`: the items after it in its scope, which hold the bodies of its extern methods.
    pub(crate) fn class_decl(&mut self, c: &t::ClassDecl, rest: &[&t::Item]) -> Result<ClassDecl> {
        let saved_specs = std::mem::take(&mut self.specs);
        let mut bodies = HashMap::new();
        let mut cbodies = HashMap::new();
        for it in rest {
            if let t::Item::Subroutine(s) = it {
                if let [sc] = s.name.scopes.as_slice() {
                    if sc.name == c.name && sc.params.is_none() {
                        bodies.entry(s.name.name.clone()).or_insert_with(|| (**s).clone());
                    }
                }
            }
            // the bodies of constraint prototypes (IEEE 1800-2017 18.5.1)
            if let t::Item::Constraint(k) = it {
                if let [sc] = k.name.scopes.as_slice() {
                    if sc.name == c.name && sc.params.is_none() {
                        cbodies.entry(k.name.name.clone()).or_insert_with(|| (**k).clone());
                    }
                }
            }
        }
        let saved_cbodies = std::mem::replace(&mut self.extern_cbodies, cbodies);
        // (the bodies are lowered here: classes declared before the last of them are known)
        let is_body = |it: &&t::Item| matches!(it, t::Item::Subroutine(s) if matches!(s.name.scopes.as_slice(), [sc] if sc.name == c.name && sc.params.is_none()));
        // (and the typedefs before it, when a body names them)
        let mut later = HashMap::new();
        if let Some(last) = rest.iter().rposition(is_body) {
            for it in &rest[..last] {
                if let t::Item::Class(x) = it {
                    if !self.types.contains_key(&x.name) {
                        self.types.insert(x.name.clone(), Self::class_type(&x.name));
                    }
                }
                if let t::Item::Typedef(td @ t::Typedef::Type { name, .. }) = it {
                    if !self.types.contains_key(name) {
                        later.entry(name.clone()).or_insert_with(|| td.clone());
                    }
                }
            }
        }
        let saved_later = std::mem::replace(&mut self.later_typedefs, later);
        let saved_bodies = std::mem::replace(&mut self.extern_bodies, bodies);
        let r = self.class_decl_inner(c);
        self.extern_bodies = saved_bodies;
        self.later_typedefs = saved_later;
        self.extern_cbodies = saved_cbodies;
        let specs = std::mem::replace(&mut self.specs, saved_specs);
        r.map(|mut d| {
            d.spec_uses = specs;
            d
        })
    }

    /// `n` with the parameter values of a parameterized class (`C #(..)`, `C #(..)::T`,
    /// `P::C #(..)`) replaced by the lowering's name for the class's specializations (`C#()`,
    /// for its own tables: it never reaches the compiler, which makes the specializations
    /// from the names as written); `n` itself where it has none.
    pub(crate) fn despec(&mut self, n: &t::Name, loc: t::Loc) -> Result<t::Name> {
        if n.params.is_some() {
            if n.scopes.iter().any(|s| s.params.is_some()) || n.scopes.len() > 1 {
                return self.unsupported(loc, "this parameterized class name");
            }
            let (cref, names) = self.spec_class(n.scopes.first().map(|s| s.name.as_str()), &n.name, n.params.as_deref().unwrap_or(&[]), loc)?;
            let spec = self.spec_marker(&cref.name, names);
            return Ok(t::Name { scopes: vec![], name: spec, params: None, loc: n.loc });
        }
        if let Some((cref, names, more)) = self.spec_scope(n, loc)? {
            let spec = self.spec_marker(&cref.name, names);
            let mut scopes = vec![t::NamePart { name: spec, params: None }];
            scopes.extend(more.iter().cloned());
            return Ok(t::Name { scopes, name: n.name.clone(), params: None, loc: n.loc });
        }
        Ok(n.clone())
    }

    /// The specialization `n`'s scopes start with (`C #(..)::x`, `P::C #(..)::x`,
    /// `C #(..)::T::x`): the class as written, its names and the scopes after it.
    pub(crate) fn spec_scope<'n>(&mut self, n: &'n t::Name, loc: t::Loc) -> Result<Option<(ClassRef, Rc<ClassNames>, &'n [t::NamePart])>> {
        let (pkg, s, more) = match n.scopes.as_slice() {
            [p, s, more @ ..] if p.params.is_none() && s.params.is_some() && self.packages.contains_key(&p.name) => (Some(p.name.as_str()), s, more),
            [s, more @ ..] if s.params.is_some() => (None, s, more),
            _ => {
                if n.scopes.iter().any(|s| s.params.is_some()) || n.params.is_some() {
                    return self.unsupported(loc, "this parameterized class name");
                }
                return Ok(None);
            }
        };
        if n.params.is_some() || more.iter().any(|m| m.params.is_some()) {
            return self.unsupported(loc, "this parameterized class name");
        }
        let (cref, names) = self.spec_class(pkg, &s.name, s.params.as_deref().unwrap_or(&[]), loc)?;
        Ok(Some((cref, names, more)))
    }

    /// `pkg::name #(args)`: the class as written for the compiler, and its names.
    pub(crate) fn spec_class(&mut self, pkg: Option<&str>, name: &str, args: &[t::ParamArg], loc: t::Loc) -> Result<(ClassRef, Rc<ClassNames>)> {
        let (full, names) = match pkg {
            None => match self.classes.get(name) {
                Some(c) => (name.to_string(), c.clone()),
                // a class declared later (`typedef class C;`): its names come with it
                None if self.types.get(name).is_some_and(|t| t.class.is_some()) => (name.to_string(), Rc::new(ClassNames { later: true, ..Default::default() })),
                None => return self.err(loc, format!("'{name}' is not a class")),
            },
            Some(p) => match self.packages.get(p).and_then(|k| k.classes.get(name)).cloned() {
                Some(c) => {
                    self.use_package(p);
                    (format!("{p}::{name}"), c)
                }
                None => return self.err(loc, format!("'{p}::{name}' is not a class")),
            },
        };
        let mut conns = Vec::new();
        for p in args {
            conns.push(self.spec_conn(p)?);
        }
        let cref = ClassRef { name: full, args: Some(Rc::new(conns)), path: vec![] };
        self.specs.push(SpecUse { class: cref.clone(), typedefs: self.local_typedefs.clone() });
        Ok((cref, names))
    }

    /// The lowering's name for the specializations of class `full` (`C#()`), known as a
    /// class with `names` (its own tables only).
    fn spec_marker(&mut self, full: &str, names: Rc<ClassNames>) -> String {
        let spec = format!("{full}#()");
        // (the tables are restored after a module, package or class)
        if !self.classes.contains_key(&spec) {
            let mut names = (*names).clone();
            names.parameterized = false;
            self.classes.insert(spec.clone(), Rc::new(names));
        }
        if !self.spec_of.iter().any(|(s, _)| *s == spec) {
            self.spec_of.push((spec.clone(), full.to_string()));
        }
        if !self.types.contains_key(&spec) {
            self.types.insert(spec.clone(), Self::class_type(&spec));
        }
        spec
    }

    /// `n` with leading scopes `C::T` (T a typedef in class C that names a class D) replaced
    /// by D, as often as they occur.
    pub(crate) fn class_typedef_scopes(&self, n: &t::Name) -> t::Name {
        let mut n = n.clone();
        while n.scopes.len() > 1 && n.scopes[..2].iter().all(|s| s.params.is_none()) {
            let Some(d) = self.classes.get(&n.scopes[0].name).and_then(|c| c.types.get(&n.scopes[1].name)).and_then(|t| t.class.clone()) else { break };
            n.scopes.splice(0..2, [t::NamePart { name: d, params: None }]);
        }
        n
    }

    /// Parameter value `e` of a specialization, as written (a type is resolved where it is
    /// used).
    fn spec_arg(&mut self, e: &t::Expr) -> Result<Expr> {
        match &e.kind {
            t::ExprKind::Type(dt) => {
                let t = self.written(dt)?;
                Ok(ExprKind::Type(t).into())
            }
            _ => self.expr(e),
        }
    }

    /// Parameter value `p` of a specialization, as written.
    pub(crate) fn spec_conn(&mut self, p: &t::ParamArg) -> Result<Conn> {
        Ok(match p {
            t::ParamArg::Positional(e) => Conn::Positional(Some(self.spec_arg(e)?)),
            t::ParamArg::Empty => Conn::Positional(None),
            t::ParamArg::Named(n, e) => Conn::Named(
                n.clone(),
                match e {
                    Some(e) => Some(self.spec_arg(e)?),
                    None => None,
                },
            ),
        })
    }

    fn class_decl_inner(&mut self, c: &t::ClassDecl) -> Result<ClassDecl> {
        let saved = self.in_class.replace(c.name.clone());
        let r = self.class_decl_body(c);
        self.in_class = saved;
        r
    }

    /// `C::x` of a parameterized class C needs parameter values outside C (IEEE 1800-2017
    /// 8.25.1).
    pub(crate) fn check_unspecialized(&self, class: &str, loc: t::Loc) -> Result<()> {
        if self.classes.get(class).is_some_and(|c| c.parameterized) && self.in_class.as_deref() != Some(class) {
            return self.err(loc, format!("'{class}' is a parameterized class: '{class}::' needs parameter values here ('{class} #(...)::')"));
        }
        Ok(())
    }

    fn class_decl_body(&mut self, c: &t::ClassDecl) -> Result<ClassDecl> {
        let line = c.loc;
        let name = self.name(&c.name, c.loc);
        let mut names = ClassNames { interface: c.interface, ..Default::default() };
        // the class is a type from here on (also inside itself)
        self.types.insert(name.clone(), Self::class_type(&name));
        // (the class's parameters and typedefs, and those of its base class, stay inside)
        let saved_types = self.types.clone();
        // the parameter ports: constants of the class (`C::P`), type parameters
        let mut params = Vec::new();
        let mut own: HashSet<String> = HashSet::new();
        names.parameterized = c.params.is_some();
        if let Some(ps) = &c.params {
            self.param_ports(ps, &mut params)?;
            for p in &params {
                // (the constants of an enum type written in a parameter's type)
                for (n, l) in p.enum_names() {
                    self.own_name(&mut own, &n, l, &name)?;
                    names.consts.insert(n.clone());
                    names.origins.insert(n, name.clone());
                }
                match p {
                    Item::Param(p) => {
                        self.own_name(&mut own, &p.name, p.line, &name)?;
                        names.consts.insert(p.name.clone());
                    }
                    Item::TypeParam { name: n, line, .. } => {
                        self.own_name(&mut own, n, *line, &name)?;
                        if let Some(t) = self.types.get(n) {
                            names.type_params.insert(n.clone(), t.clone());
                        }
                    }
                    _ => {}
                }
                if let Item::Param(ParamDecl { name: n, .. }) | Item::TypeParam { name: n, .. } = p {
                    names.origins.insert(n.clone(), name.clone());
                }
            }
        }
        // the interface classes it implements; those an interface class extends
        // (IEEE 1800-2017 8.26)
        let mut iface_refs: Vec<&t::Name> = Vec::new();
        if c.interface {
            iface_refs.extend(c.extends.iter().map(|e| &e.0));
            if c.extends.as_ref().is_some_and(|e| e.1.is_some()) {
                return self.err(c.loc, "an interface class takes no constructor arguments");
            }
        }
        iface_refs.extend(c.implements.iter());
        let mut interfaces = Vec::new();
        // (a type, parameter or constant name -> the class declaring it, from one interface)
        let mut inherited: HashMap<String, (String, String)> = HashMap::new();
        let mut conflicts: Vec<(String, String, String)> = Vec::new();
        for n in iface_refs {
            let (b, mut bname) = self.class_ref(n, c.loc, "interface class")?;
            let mut params = None;
            if let (Some(ps), [] | [t::NamePart { params: None, .. }]) = (&n.params, n.scopes.as_slice()) {
                let mut v = Vec::new();
                for p in ps {
                    v.push(self.spec_conn(p)?);
                }
                params = Some(Rc::new(v));
                bname = n.scopes.iter().map(|s| s.name.as_str()).chain([n.name.as_str()]).collect::<Vec<_>>().join("::");
            }
            if !b.interface {
                let what = if c.interface { "extends" } else { "implements" };
                return self.err(c.loc, format!("class '{name}' {what} '{}', which is not an interface class", n.name));
            }
            if c.interface {
                names.methods.extend(b.methods.iter().cloned());
                for (k, o) in &b.origins {
                    match inherited.get(k) {
                        Some((o2, from)) if o2 != o => conflicts.push((k.clone(), from.clone(), bname.clone())),
                        _ => {
                            inherited.insert(k.clone(), (o.clone(), bname.clone()));
                        }
                    }
                }
                names.types.extend(b.types.iter().map(|(k, v)| (k.clone(), v.clone())));
                names.consts.extend(b.consts.iter().cloned());
            } else {
                // (an abstract class may leave methods to a derived class)
                names.methods.extend(b.methods.iter().cloned());
            }
            interfaces.push((bname, params));
        }
        for (k, (o, _)) in inherited {
            names.origins.entry(k).or_insert(o);
        }
        // (after the parameter ports: `extends B #(T)` may use them)
        let mut base_params = None;
        let (base, base_args) = match c.extends.as_ref().filter(|_| !c.interface) {
            None => (None, None),
            Some((n, args)) => {
                let (b, mut bname) = self.class_ref(n, c.loc, "base class")?;
                // `B #(..)`: B and its parameter values as written
                if let (Some(ps), [] | [t::NamePart { params: None, .. }]) = (&n.params, n.scopes.as_slice()) {
                    let mut v = Vec::new();
                    for p in ps {
                        v.push(self.spec_conn(p)?);
                    }
                    base_params = Some(Rc::new(v));
                    bname = n.scopes.iter().map(|s| s.name.as_str()).chain([n.name.as_str()]).collect::<Vec<_>>().join("::");
                }
                if b.interface {
                    return self.err(c.loc, format!("class '{name}' extends interface class '{}' (a class implements it)", n.name));
                }
                names.origins.extend(b.origins.iter().map(|(k, v)| (k.clone(), v.clone())));
                names.pure_constraints.extend(b.pure_constraints.iter().cloned());
                names.methods.extend(b.methods.iter().cloned());
                names.statics.extend(b.statics.iter().cloned());
                names.types.extend(b.types.iter().map(|(k, v)| (k.clone(), v.clone())));
                names.consts.extend(b.consts.iter().cloned());
                // (the base's type parameters, unless the class has its own of that name)
                for (k, v) in &b.type_params {
                    if !names.type_params.contains_key(k) {
                        names.type_params.insert(k.clone(), v.clone());
                        self.types.entry(k.clone()).or_insert_with(|| v.clone());
                    }
                }
                let args = match args {
                    Some(a) => Some(self.call_args(a)?),
                    None => None,
                };
                (Some(bname), args)
            }
        };
        for (k, v) in &names.types {
            self.types.insert(k.clone(), v.clone());
        }
        // properties are names in the methods (their types for member chains)
        let saved_vars = self.vars.clone();
        let mut props = Vec::new();
        let mut consts = Vec::new();
        let mut typedefs = Vec::new();
        let mut rands: Vec<(String, bool)> = Vec::new();
        let mut static_props = Vec::new();
        let mut hidden: Vec<(String, bool)> = Vec::new();
        // (the names the class itself declares, one item each, IEEE 1800-2017 8.3: `own`)
        let vis = |quals: &[Kw]| {
            if quals.contains(&Kw::Local) {
                Some(true)
            } else if quals.contains(&Kw::Protected) {
                Some(false)
            } else {
                None
            }
        };
        let items: Vec<&t::Item> = c.items.iter().filter_map(|i| if let t::ClassItem::Item(x) = i { Some(x) } else { None }).collect();
        let mut nested = Vec::new();
        for it in &c.items {
            // the classes declared in the class (IEEE 1800-2017 8.23): types in it, and `C::D`
            if let t::ClassItem::Item(t::Item::Class(k)) = it {
                let d = self.class_decl(k, &[])?;
                self.own_name(&mut own, &d.name, k.loc, &name)?;
                let ty = Self::class_type(&d.name);
                self.types.insert(d.name.clone(), ty.clone());
                names.types.insert(d.name.clone(), ty);
                nested.push(Item::Class(Rc::new(d)));
                continue;
            }
            // parameters and typedefs (enum constants are parameters) in source order with
            // the properties that may use them
            if let t::ClassItem::Item(i @ (t::Item::Param(_) | t::Item::Typedef(_))) = it {
                let before = self.types.clone();
                let ntd = typedefs.len();
                let mut v = Vec::new();
                // constants in the class's types refer to the class's parameters (`C::W`)
                let known: HashMap<String, String> = consts.iter().flat_map(LocalConst::names).chain(names.consts.iter().cloned()).map(|n| (n, name.clone())).collect();
                let saved_scope = self.type_scope.replace(known);
                let r = match i {
                    // a type parameter of the class body: nothing overrides it (a class is
                    // specialized through its parameter port list), so it names its type as
                    // a typedef does (IEEE 1800-2017 8.25)
                    t::Item::Param(t::ParamDecl { kind: t::ParamKind::Type { assigns }, .. }) => (|| {
                        for (n, d, loc) in assigns {
                            let Some(d) = d else { return self.err(*loc, format!("type parameter '{n}' of a class body needs a type")) };
                            let td = t::Typedef::Type { ty: d.clone(), name: n.clone(), dims: vec![], loc: *loc };
                            self.typedef(&td, &items)?;
                            typedefs.append(&mut self.new_typedefs);
                        }
                        Ok(())
                    })(),
                    _ => self.module_item(i, &items, &mut v),
                };
                self.type_scope = saved_scope;
                r?;
                // (a type parameter's default: its enum's constants are the class's)
                let mut enums: Vec<Rc<EnumType>> = typedefs[ntd..].iter().flat_map(|td| td.ty.enums_vec()).collect();
                for x in v {
                    let es: Vec<Rc<EnumType>> = x.enums().into_iter().cloned().collect();
                    enums.extend(es);
                    match x {
                        Item::Typedef(td) => typedefs.push(td),
                        Item::Param(p) => {
                            for e in enums.drain(..) {
                                self.own_enum(&mut own, &e, &mut names, &name)?;
                                consts.push(LocalConst::Enum(e));
                            }
                            self.own_name(&mut own, &p.name, p.line, &name)?;
                            names.origins.insert(p.name.clone(), name.clone());
                            consts.push(LocalConst::Param(p))
                        }
                        _ => return self.unsupported(super::item_loc(i), &format!("{} in a class", super::item_what(i))),
                    }
                }
                for e in enums {
                    self.own_enum(&mut own, &e, &mut names, &name)?;
                    consts.push(LocalConst::Enum(e));
                }
                if let t::Item::Typedef(t::Typedef::Type { name: n, loc, .. }) = i {
                    self.own_name(&mut own, n, *loc, &name)?;
                    names.origins.insert(n.clone(), name.clone());
                }
                if let t::Item::Param(t::ParamDecl { kind: t::ParamKind::Type { assigns }, .. }) = i {
                    for (n, _, loc) in assigns {
                        self.own_name(&mut own, n, *loc, &name)?;
                        names.origins.insert(n.clone(), name.clone());
                    }
                }
                for (k, t) in &self.types {
                    if before.get(k).is_none_or(|o| !Rc::ptr_eq(o, t)) {
                        names.types.insert(k.clone(), t.clone());
                    }
                }
                continue;
            }
            let t::ClassItem::Property { quals, decl } = it else { continue };
            if c.interface {
                return self.err(super::item_loc(decl), format!("interface class '{name}' cannot have properties"));
            }
            let is_static = quals.contains(&Kw::Static);
            let rand = quals.iter().find(|q| matches!(q, Kw::Rand | Kw::Randc)).map(|q| *q == Kw::Randc);
            let t::Item::Var(v) = decl else {
                return self.unsupported(super::item_loc(decl), &format!("{} in a class", super::item_what(decl)));
            };
            if v.lifetime.is_some() {
                return self.unsupported(v.loc, "a class property lifetime");
            }
            let mut d = self.decl_head(None, None, v.var, &v.ty, None, None, v.loc)?;
            // an enum type declared here: its constants belong to the class
            for e in d.ty.enums_vec() {
                self.own_enum(&mut own, &e, &mut names, &name)?;
                consts.push(LocalConst::Enum(e));
            }
            d.names = self.declarators(&v.decls)?;
            for n in &d.names {
                self.own_name(&mut own, &n.name, n.line, &name)?;
            }
            if let Some(cyclic) = rand {
                if is_static && c.params.is_some() {
                    return self.unsupported(v.loc, "a static rand property of a parameterized class");
                }
                rands.extend(d.names.iter().map(|n| (n.name.clone(), cyclic)));
            }
            if is_static {
                names.statics.extend(d.names.iter().map(|n| n.name.clone()));
                static_props.push(Item::Decl(d));
                continue;
            }
            for n in &d.names {
                if let Some(l) = vis(quals) {
                    hidden.push((n.name.clone(), l));
                }
            }
            props.push(d);
        }
        // a name two interfaces give differently needs a declaration of the class's own
        if let Some((k, a, b)) = conflicts.iter().find(|x| !own.contains(&x.0)) {
            return self.err(c.loc, format!("'{k}' of interface classes '{a}' and '{b}' conflict; interface class '{name}' must declare its own '{k}'"));
        }
        let mut virtuals = Vec::new();
        let mut static_methods = Vec::new();
        let mut pures = Vec::new();
        for it in &c.items {
            if let t::ClassItem::Method(m) = it {
                let n = &m.name.name;
                if c.interface && !(m.quals.contains(&Kw::Pure) && m.quals.contains(&Kw::Virtual)) {
                    return self.err(m.loc, format!("method '{n}' of interface class '{name}' must be pure virtual"));
                }
                if m.quals.contains(&Kw::Pure) {
                    pures.push(n.clone());
                }
                self.own_name(&mut own, n, m.loc, &name)?;
                names.methods.insert(n.clone());
                if let Some(l) = vis(&m.quals) {
                    hidden.push((n.clone(), l));
                }
                if m.quals.contains(&Kw::Virtual) {
                    virtuals.push(n.clone());
                }
                if m.quals.contains(&Kw::Static) {
                    if m.quals.contains(&Kw::Virtual) || n == "new" {
                        return self.err(m.loc, format!("method '{n}' cannot be static"));
                    }
                    static_methods.push(n.clone());
                }
            }
        }
        names.consts.extend(consts.iter().flat_map(LocalConst::names));
        // pure constraints: declared in a virtual class, overridden by a constraint of that
        // name in a derived class; a class that is not virtual has none left
        for it in &c.items {
            if let t::ClassItem::Constraint(k) = it {
                if k.quals.contains(&Kw::Pure) {
                    if !c.virtual_ {
                        return self.err(k.loc, format!("pure constraint '{}' must be in a virtual class", k.name.name));
                    }
                    names.pure_constraints.insert(k.name.name.clone());
                } else {
                    names.pure_constraints.remove(&k.name.name);
                }
            }
        }
        if !c.virtual_ {
            let mut left: Vec<&String> = names.pure_constraints.iter().collect();
            left.sort();
            if let Some(k) = left.first() {
                return self.err(c.loc, format!("class '{name}' does not override pure constraint '{k}'"));
            }
        }
        // (the class's names are known before its methods, which may call each other)
        let names = Rc::new(names);
        self.classes.insert(name.clone(), names.clone());
        // specializations made before (of a forward declaration) know its names now
        let mut sn = (*names).clone();
        sn.parameterized = false;
        let sn = Rc::new(sn);
        for (s, _) in self.spec_of.iter().filter(|(_, g)| *g == name) {
            self.classes.insert(s.clone(), sn.clone());
        }
        let mut methods = Vec::new();
        let mut constraints = Vec::new();
        // (constraint names are the class's names too)
        let mut own_c = own.clone();
        for it in &c.items {
            match it {
                t::ClassItem::Property { .. } => {}
                t::ClassItem::Method(m) => {
                    let merged;
                    let m = if m.quals.contains(&Kw::Extern) {
                        merged = self.extern_method(m, &name)?;
                        &merged
                    } else if m.quals.contains(&Kw::Pure) {
                        // a pure virtual method: never called (the class is abstract, a
                        // derived class overrides it); an empty body
                        if !m.quals.contains(&Kw::Virtual) || !(c.virtual_ || c.interface) {
                            return self.err(m.loc, format!("pure method '{}' must be virtual, in a virtual class", m.name.name));
                        }
                        let mut s = (**m).clone();
                        s.quals.retain(|q| *q != Kw::Pure);
                        s.body = Some((vec![], vec![]));
                        merged = Box::new(s);
                        &merged
                    } else {
                        m
                    };
                    if let Some(q) = m.quals.iter().find(|q| !matches!(q, Kw::Virtual | Kw::Local | Kw::Protected | Kw::Static)) {
                        return self.unsupported(m.loc, &format!("a {} method", q.as_str()));
                    }
                    // (IEEE 1800-2017 8.6: methods have automatic lifetime)
                    if m.lifetime == Some(t::Lifetime::Static) {
                        return self.err(m.loc, format!("method '{}' cannot have a static lifetime", m.name.name));
                    }
                    // (IEEE 1800-2017 18.6.1, 18.8, 18.9: built in, not to be overridden)
                    if matches!(m.name.name.as_str(), "randomize" | "rand_mode" | "constraint_mode") {
                        return self.err(m.loc, format!("'{}' is a built-in method: a class cannot declare it", m.name.name));
                    }
                    // (IEEE 1800-2017 8.15: `super.new` is the first statement of a constructor)
                    if m.name.name == "new" {
                        let is_super_new = |st: &t::Stmt| matches!(&st.kind, t::StmtKind::Expr(t::Expr { kind: t::ExprKind::Call { func, .. }, .. }) if matches!(&func.kind, t::ExprKind::Member(b, n) if n == "new" && matches!(b.kind, t::ExprKind::Super)));
                        if let Some(st) = m.body.as_ref().and_then(|b| b.1.iter().skip(1).find(|st| is_super_new(st))) {
                            return self.err(st.loc, "super.new must be the first statement of the constructor");
                        }
                    }
                    let mut f = self.subroutine_in(m, true)?;
                    f.automatic = true;
                    methods.push(f);
                }
                t::ClassItem::Constraint(k) if c.interface => {
                    return self.err(k.loc, format!("interface class '{name}' cannot have constraints"));
                }
                t::ClassItem::Constraint(k) if k.quals.contains(&Kw::Pure) => {
                    if k.items.is_some() {
                        return self.err(k.loc, format!("pure constraint '{}' has no body", k.name.name));
                    }
                    self.own_name(&mut own_c, &k.name.name, k.loc, &name)?;
                }
                t::ClassItem::Constraint(k) => {
                    let ext = k.quals.contains(&Kw::Extern);
                    if ext && k.items.is_some() {
                        return self.err(k.loc, format!("extern constraint '{}' has its body outside the class", k.name.name));
                    }
                    // a prototype: the body declared after the class (IEEE 1800-2017 18.5.1);
                    // without one, an `extern` prototype is an error, an implicit one empty
                    let merged;
                    let k = if k.items.is_none() {
                        let n = &k.name.name;
                        let items = match self.extern_cbodies.get(n).cloned() {
                            Some(b) => {
                                if b.static_ != k.static_ {
                                    return self.err(b.loc, format!("'{name}::{n}' and its prototype differ in `static`"));
                                }
                                self.extern_done.insert((format!("{name}::{n}"), b.loc));
                                b.items.unwrap_or_default()
                            }
                            None if ext => return self.err(k.loc, format!("extern constraint '{n}' of class '{name}' has no body ('{name}::{n}')")),
                            None => vec![],
                        };
                        merged = t::ConstraintDecl { quals: vec![], items: Some(items), ..(**k).clone() };
                        &merged
                    } else {
                        &**k
                    };
                    let k = self.constraint_decl(k)?;
                    self.own_name(&mut own_c, &k.name, k.line, &name)?;
                    constraints.push(k);
                }
                t::ClassItem::Item(t::Item::Empty(_) | t::Item::Param(_) | t::Item::Typedef(_) | t::Item::Class(_)) => {}
                t::ClassItem::Item(i) => return self.unsupported(super::item_loc(i), &format!("{} in a class", super::item_what(i))),
            }
        }
        self.vars = saved_vars;
        self.types = saved_types;
        Ok(ClassDecl {
            name,
            params,
            spec_uses: vec![],
            base,
            base_params,
            base_args,
            interface: c.interface,
            interfaces,
            props,
            static_props,
            classes: nested,
            typedefs,
            consts,
            methods,
            virtuals,
            pures,
            statics: static_methods,
            abstract_: c.virtual_ || c.interface,
            hidden,
            rand: rands,
            constraints,
            line,
        })
    }

    /// The class `n` names (`B`, `B #(..)`, `P::B`) as a base or interface class: its names
    /// and its name for the compiler.
    fn class_ref(&mut self, n: &t::Name, loc: t::Loc, what: &str) -> Result<(Rc<ClassNames>, String)> {
        // `B #(..)`: a specialization (in the class's scope)
        let n = &self.despec(n, loc)?;
        if n.scopes.len() > 1 {
            return self.unsupported(loc, &format!("this {what}"));
        }
        // `P::B`: a class of package P (named `P::B` for the compiler)
        match n.scopes.first() {
            Some(s) => {
                let Some(b) = self.packages.get(&s.name).and_then(|p| p.classes.get(&n.name)).cloned() else {
                    return self.err(loc, format!("unknown {what} '{}::{}'", s.name, n.name));
                };
                self.use_package(&s.name);
                Ok((b, format!("{}::{}", s.name, n.name)))
            }
            None => {
                let Some(b) = self.classes.get(&n.name).cloned().filter(|b| !(b.later && what == "interface class")) else {
                    // `extends T`, T a type parameter (IEEE 1800-2017 8.25): the class it
                    // names is known per specialization (in the compiler); names of its
                    // members need `this.` or `super.` here
                    if what == "base class" && n.params.is_none() && self.types.get(&n.name).is_some_and(|t| t.param.is_some()) {
                        return Ok((Rc::new(ClassNames { later: true, ..Default::default() }), n.name.clone()));
                    }
                    if self.types.get(&n.name).is_some_and(|t| t.class.is_some()) {
                        if what == "interface class" {
                            return self.err(loc, format!("interface class '{}' is used before its declaration", n.name));
                        }
                        return self.unsupported(loc, "a base class declared after the class");
                    }
                    return self.err(loc, format!("unknown {what} '{}'", n.name));
                };
                Ok((b, n.name.clone()))
            }
        }
    }

    /// An extern method (IEEE 1800-2017 8.24): the prototype `m` with its body from the
    /// `C::f` declaration after the class. Default argument values may be in either.
    fn extern_method(&mut self, m: &t::Subroutine, class: &str) -> Result<Box<t::Subroutine>> {
        let n = &m.name.name;
        let Some(b) = self.extern_bodies.get(n).cloned() else {
            return self.err(m.loc, format!("extern method '{n}' of class '{class}' has no body ('{class}::{n}')"));
        };
        if b.is_task != m.is_task {
            return self.err(b.loc, format!("'{class}::{n}' is declared as a {} in the class", if m.is_task { "task" } else { "function" }));
        }
        let pn = m.ports.as_ref().map_or(0, |p| p.len());
        let bn = b.ports.as_ref().map_or(0, |p| p.len());
        if pn != bn {
            return self.err(b.loc, format!("'{class}::{n}' has {bn} arguments, its prototype {pn}"));
        }
        self.extern_done.insert((format!("{class}::{n}"), b.loc));
        let mut s = b;
        s.quals = m.quals.iter().copied().filter(|q| *q != Kw::Extern).collect();
        s.name = m.name.clone();
        if let (Some(ps), Some(bs)) = (&m.ports, &mut s.ports) {
            for (p, q) in ps.iter().zip(bs.iter_mut()) {
                if q.default.is_none() {
                    q.default = p.default.clone();
                }
            }
        }
        Ok(Box::new(s))
    }

    /// `constraint C::c { ... }` after class C: merged into it, the body of a prototype.
    pub(crate) fn constraint_body_done(&self, k: &t::ConstraintDecl) -> Result<()> {
        let (c, n) = (&k.name.scopes[0].name, &k.name.name);
        if !self.extern_done.contains(&(format!("{c}::{n}"), k.loc)) {
            return self.err(k.loc, format!("constraint '{c}::{n}' has no prototype in class '{c}'"));
        }
        Ok(())
    }

    /// The type of handles of class `name`.
    pub(crate) fn class_type(name: &str) -> Rc<SvType> {
        let mut ct = SvType::vector(NetKind::Class, false, vec![(super::types::num(63), super::types::num(0))]);
        ct.int_kind = true;
        ct.class = Some(name.to_string());
        Rc::new(ct)
    }

    /// The type of a variable named `n` is a class.
    pub(crate) fn is_class_var(&self, n: &str) -> bool {
        n == "this" || n == "super" || self.vars.get(n).is_some_and(|v| v.0.class.is_some())
    }
}
