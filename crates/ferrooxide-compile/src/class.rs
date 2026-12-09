//! Classes: objects on the simulator's heap, referred to by 64-bit handles (0: `null`).
//!
//! An object holds its properties flat (the base class's first), as an unpacked struct is
//! stored; `Instr::Obj` reads and writes a property at its offset. Methods are inlined like
//! functions, with an implicit input `this` (the handle). A constructor first runs the base
//! class's constructor (`super.new(..)` where the body starts with it), then the class's
//! property initializers, then its body. Objects are shared and never freed.

use crate::resolve::DeclTy;
use crate::types::{DynKind, Type};
use crate::*;
use crate::random::{CONSTRAINT_MODE, RAND_MODE};
use rt::ObjOp;

/// A class of the design (`Program::classes` has the same index).
pub(crate) struct ClassInfo<'a> {
    /// its name (a specialization's has its parameter values)
    pub name: String,
    /// its declaration
    pub decl: &'a ClassDecl,
    /// its base class
    pub base: Option<u32>,
    /// the interface classes it implements (of an interface class: extends)
    pub ifaces: Vec<u32>,
    /// the scope methods are compiled in (its parent is the scope declaring the class)
    pub scope: usize,
    /// properties with those of the base classes first
    pub props: Vec<Prop>,
    /// property initializers run in this scope, `this` being `init_this`
    pub init_scope: usize,
    /// (see `init_scope`)
    pub init_this: u32,
}

/// A property of a class.
#[derive(Clone)]
pub(crate) struct Prop {
    /// its name
    pub name: String,
    /// its bit offset in the object
    pub off: u32,
    /// the type (of an element, for an array)
    pub ty: Type,
    /// a fixed-size array: (lowest index, number of elements) per dimension, stored flat
    /// (row-major)
    pub dims: Vec<(i64, u32)>,
    /// per dimension: declared with a descending range (`[4:2]`)
    pub desc: Vec<bool>,
    /// the enum of the property (of an element; NONE: not an enum)
    pub enum_id: u32,
    /// the layout of a struct property (member chains: `Compiler::struct_walk`)
    pub layout: Option<Rc<crate::types::Packed>>,
}

impl Prop {
    /// The number of elements (1 for a scalar).
    fn count(&self) -> u32 {
        self.dims.iter().map(|d| d.1).product()
    }

    /// Its width in the object.
    fn size(&self) -> u32 {
        self.ty.width() * self.count()
    }
}

/// The classes of the design.
#[derive(Default)]
pub(crate) struct Classes<'a> {
    /// all classes (index: class id)
    pub list: Vec<ClassInfo<'a>>,
    /// (declaring scope, name) -> class
    pub by_name: HashMap<(usize, String), u32>,
    /// a class's method scope -> the class
    pub of_scope: HashMap<usize, u32>,
    /// specializations of parameterized classes: (class, parameter values) -> class, by
    /// the values as written and as evaluated in the class
    pub specs: HashMap<String, u32>,
    /// a counter for the names of specializations
    pub spec_count: u32,
    /// the scope declaring each class
    pub decl_scope: HashMap<u32, usize>,
    /// names of specializations of classes still being declared (`C #(T)` inside C): their
    /// scopes (`Hier::pkg_scopes`) once the classes are declared
    pub pending_names: Vec<(String, u32)>,
    /// the specializations names make (`ClassRef::args`): (its arguments' address, the
    /// scope using it) -> class
    pub spec_uses: HashMap<(usize, usize), u32>,
    /// the classes being declared (`declare_class` of a base class on demand)
    pub declaring: Vec<u32>,
    /// specializations whose declaration waits until no class is being declared: (class,
    /// declaration, declaring scope, name, scope with the parameters)
    pub pending_bodies: Vec<(u32, &'a ClassDecl, usize, String, usize)>,
    /// parameterized classes as declared that are named outside themselves, or whose
    /// parameter values a specialization gives: the default specializations in use
    pub used: std::cell::RefCell<HashSet<u32>>,
    /// `find_class` does not count as a use (the class of a specialization being made)
    pub quiet: std::cell::Cell<bool>,
    /// `find_class` looks for a typedef naming a class
    pub typedef_lookup: std::cell::Cell<bool>,
    /// specializations named in the bodies of parameterized classes: those classes
    pub owners: std::cell::RefCell<HashMap<u32, Vec<u32>>>,
    /// unused parameterized classes left out of virtual calls
    pub skipped: std::cell::RefCell<HashSet<u32>>,
    /// parameterized classes (as declared) known to be used from the start: found used
    /// after a virtual call left them out, in an earlier attempt (`late_used_classes`)
    pub pre_used: HashSet<String>,
    /// typedefs of specializations (`typedef C #(..) T;`): (scope, name) -> the class
    pub typedef_specs: HashMap<(usize, String), u32>,
    /// the names of each class's members (`this.rs`)
    pub names: HashMap<u32, Rc<crate::this::ClassNames>>,
    /// a class declaration (by address) -> its forms with members made explicit, by the
    /// names of the members
    pub explicit: HashMap<usize, Vec<(Rc<crate::this::ClassNames>, &'a ClassDecl)>>,
    /// the pseudo classes whose handles are virtual interfaces (`virtual X`, `vif.rs`):
    /// interface name -> class
    pub vifs: HashMap<String, u32>,
}

/// The scope of a class that is reserved but not yet declared (`ClassInfo::scope`).
pub(crate) const UNDECLARED: usize = usize::MAX;

impl<'a> Compiler<'a> {
    /// The signal that object property writes touch (`Program::obj_sig`), made on first use.
    pub(crate) fn obj_sig(&mut self) -> u32 {
        if let Some(s) = self.prog.obj_sig {
            return s;
        }
        let s = self.new_var("$objects".into(), 1, false);
        self.prog.names.pop();
        self.prog.obj_sig = Some(s);
        s
    }

    /// The id of a class to be declared (`declare_class`): a placeholder until then.
    pub(crate) fn reserve_class(&mut self, c: &'a ClassDecl, name: &str, sid: usize) -> u32 {
        let id = self.classes.list.len() as u32;
        self.classes.decl_scope.insert(id, sid);
        self.classes.list.push(ClassInfo { name: name.to_string(), decl: c, base: None, ifaces: vec![], scope: UNDECLARED, props: vec![], init_scope: 0, init_this: 0 });
        self.prog.classes.push(rt::ClassDef { name: name.to_string(), width: 0, init: vec![], events: vec![] });
        id
    }

    /// Declare class `c` as `name` in scope `sid` into the reserved class `id`: its
    /// parameters (with `overrides` for a specialization), its properties' layout and start
    /// values.
    pub(crate) fn declare_class(&mut self, c: &'a ClassDecl, sid: usize, name: &str, overrides: &[(Option<String>, PVal)], id: u32) -> R<()> {
        let scope = self.class_params(c, sid, name, overrides, id)?;
        self.declare_class_body(c, sid, name, id, scope)
    }

    /// The scope of class `c` (declared as `name` in scope `sid` into class `id`) with its
    /// parameter ports.
    fn class_params(&mut self, c: &'a ClassDecl, sid: usize, name: &str, overrides: &[(Option<String>, PVal)], id: u32) -> R<usize> {
        self.line = c.line;
        let path = format!("{}.{name}", self.scopes[sid].name);
        let file = self.file.clone();
        let scope = self.new_scope(path, Some(sid), file);
        // (names of the class in its declarations are this class: `class_of_scope`)
        self.classes.of_scope.insert(scope, id);
        // (resolved where they are used, also before the class's body is declared)
        self.declare_typedefs(&c.typedefs, scope);
        self.eval_param_items(&c.params, overrides, scope)?;
        Ok(scope)
    }

    /// The rest of `declare_class`, its parameters being in `scope`. The specializations
    /// made meanwhile are declared once the outermost class is (unless one is needed as a
    /// base class before): a class may use a specialization of a class derived from it.
    fn declare_class_body(&mut self, c: &'a ClassDecl, sid: usize, name: &str, id: u32, scope: usize) -> R<()> {
        self.classes.declaring.push(id);
        let r = self.declare_class_here(c, sid, name, id, scope);
        self.classes.declaring.pop();
        r?;
        if self.classes.declaring.is_empty() {
            self.declare_pending()?;
        }
        Ok(())
    }

    /// Declare the specializations whose declaration waits (`declare_class_body`).
    pub(crate) fn declare_pending(&mut self) -> R<()> {
        while !self.classes.pending_bodies.is_empty() {
            let (x, xd, xs, xn, xscope) = self.classes.pending_bodies.remove(0);
            self.at(Loc::NONE, |me| me.declare_class_body(xd, xs, &xn, x, xscope))?;
        }
        Ok(())
    }

    /// `class_scope` of class `c`, declaring it first if its declaration waits (code that
    /// uses it is compiled while classes are declared: a static property's initializer).
    pub(crate) fn declared_scope(&mut self, c: u32) -> R<usize> {
        if self.class_scope(c) == UNDECLARED {
            self.ensure_declared(c)?;
        }
        match self.class_scope(c) {
            UNDECLARED => self.err(format!("class '{}' is used before its declaration", self.classes.list[c as usize].name)),
            s => Ok(s),
        }
    }

    /// The scope class `c`'s methods are compiled in, also while it is being declared.
    pub(crate) fn class_scope(&self, c: u32) -> usize {
        match self.classes.list[c as usize].scope {
            UNDECLARED => self.classes.of_scope.iter().filter(|(_, &x)| x == c).map(|(&s, _)| s).max().unwrap_or(UNDECLARED),
            s => s,
        }
    }

    /// The parameter values of `C #(args)` (class `g`) in scope `sid`, and the key of the
    /// specialization by them as written.
    fn spec_written(&mut self, g: u32, args: &[Conn], sid: usize) -> R<(ParamValues, String)> {
        let mut ovs = Vec::new();
        for a in args {
            ovs.push(match a {
                Conn::Positional(Some(e)) => (None, self.pval(e, sid)?),
                Conn::Positional(None) => (None, PVal::Default),
                Conn::Named(n, Some(e)) => (Some(n.clone()), self.pval(e, sid)?),
                Conn::Named(_, None) => continue,
                Conn::Wildcard => return self.err("`.*` in class parameters"),
            });
        }
        let written = format!("{g}#{:?}", ovs.iter().map(|(n, v)| (n.clone(), Self::pval_key(v))).collect::<Vec<_>>());
        Ok((ovs, written))
    }

    /// A base class of class `decl` (with its parameters in `scope`), or one of its base
    /// classes, is being declared: `decl` must wait for it.
    fn base_in_progress(&mut self, decl: &ClassDecl, scope: usize) -> bool {
        // (a specialization the class itself makes, `extends B #(T)`: the one with these
        // values, if it exists)
        let mut cur = match (decl.base.as_deref(), &decl.base_params) {
            (Some(b), Some(args)) => {
                let g = self.find_class(b, scope);
                g.and_then(|g| self.spec_written(g, args, scope).ok()).and_then(|(_, w)| self.classes.specs.get(&w).copied())
            }
            (b, _) => b.and_then(|b| self.find_class(b, scope)),
        };
        for _ in 0..64 {
            let Some(x) = cur else { return false };
            if self.classes.declaring.contains(&x) {
                return true;
            }
            let xi = &self.classes.list[x as usize];
            cur = match xi.base {
                Some(b) => Some(b),
                // (not declared yet: its base as written)
                None if xi.scope == UNDECLARED && xi.decl.base_params.is_none() => xi.decl.base.as_deref().and_then(|b| self.find_class(b, self.classes.decl_scope[&x])),
                None => None,
            };
        }
        false
    }

    /// Code that uses class `c` (a call, `new`) is compiled while classes are declared (a
    /// static property's initializer): `c` is declared first if its declaration waits.
    pub(crate) fn ensure_declared(&mut self, c: u32) -> R<()> {
        let mut x = Some(c);
        while let Some(k) = x {
            if self.classes.list[k as usize].scope == UNDECLARED && self.class_scope(k) == UNDECLARED {
                self.declare_now(k)?;
            }
            x = self.classes.list[k as usize].base;
        }
        Ok(())
    }

    /// Declare class `x` now (a base class): a class reserved in a scope whose classes are
    /// being declared, or a specialization whose declaration waits. False if it cannot be.
    pub(crate) fn declare_now(&mut self, x: u32) -> R<bool> {
        if self.classes.declaring.contains(&x) {
            return Ok(false);
        }
        if let Some(k) = self.classes.pending_bodies.iter().position(|p| p.0 == x) {
            let (x, xd, xs, xn, xscope) = self.classes.pending_bodies.remove(k);
            self.at(Loc::NONE, |me| me.declare_class_body(xd, xs, &xn, x, xscope))?;
            return Ok(true);
        }
        let (xd, xs, xn) = (self.classes.list[x as usize].decl, self.classes.decl_scope[&x], self.classes.list[x as usize].name.clone());
        if xn != xd.name || Self::needs_params(xd) {
            return Ok(false);
        }
        self.at(Loc::NONE, |me| me.declare_class(xd, xs, &xn, &[], x))?;
        Ok(true)
    }

    /// Declare class `c` with id `id` in scope `sid` (its method scope `scope`).
    fn declare_class_here(&mut self, c: &'a ClassDecl, sid: usize, name: &str, id: u32, scope: usize) -> R<()> {
        self.line = c.line;
        let path = format!("{}.{name}", self.scopes[sid].name);
        let file = self.file.clone();
        self.spec_uses(c.spec_uses.iter(), scope);
        self.spec_typedefs(c.typedefs.iter().map(|t| &**t), scope)?;
        self.line = c.line;
        let base = match &c.base {
            Some(b) => match match &c.base_params {
                Some(ps) => Some(self.specialize(b, ps, scope)?),
                None => self.find_class(b, scope),
            } {
                None => return self.err(format!("unknown base class '{b}'")),
                Some(x) if self.classes.list[x as usize].scope == UNDECLARED => {
                    // a class of a scope whose classes are being declared (a specialization
                    // made in an earlier one extends it), a specialization: declared now
                    if !self.declare_now(x)? {
                        return self.err(format!("base class '{b}' declared after class '{}' is not supported", c.name));
                    }
                    self.line = c.line;
                    Some(x)
                }
                x => x,
            },
            None => None,
        };
        if let (Some(x), Some(b)) = (base, &c.base) {
            if self.classes.list[x as usize].decl.interface {
                return self.err(format!("class '{}' extends interface class '{b}' (a class implements it)", c.name));
            }
        }
        // (known while the class is declared: `type_name_in`)
        self.classes.list[id as usize].base = base;
        let mut ifaces = Vec::new();
        for (i, ps) in &c.interfaces {
            let found = match ps {
                Some(ps) => Some(self.specialize(i, ps, scope)?),
                None => self.find_class(i, scope),
            };
            match found {
                None => return self.err(format!("unknown interface class '{i}'")),
                // (a specialization whose declaration waits: declared now)
                Some(x) if self.classes.list[x as usize].scope == UNDECLARED && self.classes.pending_bodies.iter().any(|p| p.0 == x) => {
                    self.declare_now(x)?;
                    self.line = c.line;
                    ifaces.push(x)
                }
                Some(x) if self.classes.list[x as usize].scope == UNDECLARED => {
                    return self.err(format!("interface class '{i}' is used before its declaration"))
                }
                Some(x) => ifaces.push(x),
            }
            let x = *ifaces.last().unwrap();
            if !self.classes.list[x as usize].decl.interface {
                let what = if c.interface { "extends" } else { "implements" };
                return self.err(format!("class '{}' {what} '{i}', which is not an interface class", c.name));
            }
        }
        // the names of the properties and methods: in its methods, through `this`
        let mut names = crate::this::ClassNames { name: c.name.clone(), ..Default::default() };
        for &x in base.iter().chain(ifaces.iter()) {
            if let Some(b) = self.classes.names.get(&x) {
                names.props.extend(b.props.iter().cloned());
                names.methods.extend(b.methods.iter().cloned());
                if Some(x) == base {
                    names.static_methods.extend(b.static_methods.iter().cloned());
                }
            }
        }
        for d in &c.props {
            names.props.extend(d.names.iter().map(|n| n.name.clone()));
        }
        for f in &c.methods {
            names.methods.insert(f.name.clone());
            names.static_methods.remove(&f.name);
        }
        names.static_methods.extend(c.statics.iter().cloned());
        self.scopes[scope].members = Some(Rc::new(names.props.union(&names.methods).cloned().collect()));
        // (and its methods, constraints and initializers with them made explicit; once for
        // the specializations whose members have the same names)
        let names = Rc::new(names);
        let key = c as *const ClassDecl as usize;
        let done = self.classes.explicit.get(&key).and_then(|v| v.iter().find(|(n, _)| **n == *names)).map(|x| x.1);
        let c: &'a ClassDecl = match done {
            Some(d) => d,
            None => {
                let d: &'a ClassDecl = Box::leak(Box::new(crate::this::class_decl(c, &names)));
                self.classes.explicit.entry(key).or_default().push((names.clone(), d));
                d
            }
        };
        self.classes.list[id as usize].decl = c;
        self.classes.names.insert(id, names);
        // parameters (also type parameters) and enum constants: the base class's (unless
        // the class has its own of that name), then its own (in its scope, where the methods find them first); `C::P`
        // reaches them like a package's
        if let Some(b) = base {
            let bs = self.classes.list[b as usize].scope;
            // (and the static properties of a parameterized base, declared in its scope)
            let statics: HashSet<&str> = self.base_static_props(b);
            let inherited: Vec<(String, Sym)> = self.scopes[bs]
                .syms
                .iter()
                .filter(|(k, s)| matches!(s, Sym::Const(_) | Sym::Real(_) | Sym::Type(_)) || statics.contains(k.as_str()))
                .map(|(k, s)| (k.clone(), s.clone()))
                .collect();
            for (k, s) in inherited {
                // (an inherited enum constant keeps its enum)
                if !self.scopes[scope].syms.contains_key(&k) {
                    if let Some(&id) = self.enums.consts.get(&(bs, k.clone())) {
                        self.enums.consts.insert((scope, k.clone()), id);
                    }
                }
                self.scopes[scope].syms.entry(k).or_insert(s);
            }
        }
        self.local_params(&c.consts, scope)?;
        // the classes declared in the class (IEEE 1800-2017 8.23)
        if !c.classes.is_empty() {
            self.declare_classes(&c.classes, scope)?;
            self.line = c.line;
        }
        self.hier.pkg_scopes.entry(name.to_string()).or_insert(scope);
        self.declarations(&c.static_props, scope, false, &HashMap::new(), None)?;
        let mut props = base.map(|b| self.classes.list[b as usize].props.clone()).unwrap_or_default();
        let mut width = props.last().map(|p| p.off + p.size()).unwrap_or(0);
        // (4-state properties start as x)
        let mut xs: Vec<(u32, u32)> = Vec::new();
        // (64 bits at each of these offsets start as 0: real and string struct members)
        let mut zeros: Vec<u32> = Vec::new();
        let mut two_state: Vec<(u32, u32)> = Vec::new();
        // (the offsets of event properties, each a handle of an event object of its own)
        let mut events = base.map(|b| self.prog.classes[b as usize].events.clone()).unwrap_or_default();
        for d in &c.props {
            self.line = d.line;
            let t = self.decl_ty(d, scope)?;
            let (base_ty, layout) = self.prop_type(d, &t, scope)?;
            let enum_id = self.packed_enum(&t.r.packed, scope);
            let four = !matches!(t.kind, NetKind::Bit | NetKind::Int(_) | NetKind::Real | NetKind::String | NetKind::Class | NetKind::Event);
            for n in &d.names {
                let full = self.full_declarator(&t, n)?;
                let n = &*full;
                // a queue, dynamic or associative array: a handle (0: empty)
                let ty = match (&n.heap, self.dyn_prop_type_of(&t, base_ty, n, scope)?) {
                    (Some(_), Some(t)) => t,
                    _ => base_ty,
                };
                // a fixed-size array
                let mut dims = Vec::new();
                let mut desc = Vec::new();
                for (a, b) in &n.dims {
                    if n.heap.is_some() {
                        return self.err("an array of queues or dynamic arrays as a class property is not supported");
                    }
                    let (a, b) = (self.const_int(a, scope)?, self.const_int(b, scope)?);
                    dims.push((a.min(b), ((a - b).abs() + 1) as u32));
                    desc.push(a > b);
                    // (its array methods and assignments with queues take the paths of those)
                    self.sigs.has_dyn = true;
                }
                // (a queue, dynamic or associative array of structs, also of arrays of
                // them, and a fixed-size array of structs: `layout` is that of its elements)
                let p = Prop { name: n.name.clone(), off: width, ty, dims, desc, enum_id, layout: layout.clone() };
                if four && n.heap.is_none() {
                    xs.push((width, p.size()));
                }
                // (real and string members of a struct start as 0.0 and the empty string; in
                // each element of an array of them)
                if let Some(l) = layout.as_ref().filter(|_| n.heap.is_none()) {
                    let mut zero = Vec::new();
                    crate::types::value_members(l, 0, &mut zero);
                    if !zero.is_empty() {
                        self.sigs.has_struct_values = true;
                        self.intern(b"");
                    }
                    // (the 2-state members of a 4-state struct start as 0)
                    let mut two = Vec::new();
                    if !l.two_state {
                        crate::types::two_state_members(l, 0, &mut two);
                    }
                    let ew = l.width() as u32;
                    for e in 0..p.count() {
                        let at = width + e * ew;
                        zeros.extend(zero.iter().map(|&z| at + z as u32));
                        two_state.extend(two.iter().map(|&(o, w)| (at + o as u32, w as u32)));
                    }
                }
                if ty == Type::Event {
                    if n.heap.is_some() {
                        return self.err("a queue or dynamic array of events as a class property is not supported");
                    }
                    events.extend((0..p.count()).map(|k| width + 64 * k));
                }
                width += p.size();
                // a vector property with a layout (a range not `[w-1:0]`): `$flat:n` is its
                // bits as `[w-1:0]`, what its selects become (`Compiler::prop_root`)
                let flat = p.layout.as_ref().filter(|l| l.fields.is_none()).map(|_| Prop { name: format!("$flat:{}", p.name), layout: None, enum_id: NONE, ..p.clone() });
                props.push(p);
                props.extend(flat);
            }
        }
        // the modes of the rand properties and constraints (IEEE 1800-2017 18.8, 18.9):
        // a bit of the object each, starting at 1 (on); of a static one, a variable of the
        // class's scope
        let statics: HashSet<&str> = c.static_props.iter().filter_map(|it| if let Item::Decl(d) = it { Some(d) } else { None }).flat_map(|d| d.names.iter().map(|n| n.name.as_str())).collect();
        let mut modes: Vec<(String, bool)> = c.rand.iter().map(|(n, _)| (format!("{RAND_MODE}{n}"), statics.contains(n.as_str()))).collect();
        modes.extend(c.constraints.iter().map(|k| (format!("{CONSTRAINT_MODE}{}", k.name), k.static_)));
        let mut ones: Vec<u32> = Vec::new();
        for (name, is_static) in modes {
            if is_static {
                let s = self.new_var(format!("{path}.{name}"), 1, false);
                self.prog.names.pop();
                let slot = self.sig(s).slot as usize;
                self.prog.mem[slot] = 1;
                self.prog.mem[slot + 1] = 0;
                self.scopes[scope].syms.insert(name, Sym::Sig(s));
                continue;
            }
            ones.push(width);
            let ty = Type::vec(1, false);
            props.push(Prop { name, off: width, ty, dims: vec![], desc: vec![], enum_id: NONE, layout: None });
            width += 1;
        }
        let n = rt::nw(width.max(1));
        let mut init = match base {
            // the base class's start values, widened
            Some(b) => {
                let bw = self.prog.classes[b as usize].width.max(1);
                let (bn, bi) = (rt::nw(bw), &self.prog.classes[b as usize].init);
                let mut v = vec![0u64; 2 * n];
                v[..bn].copy_from_slice(&bi[..bn]);
                v[n..n + bn].copy_from_slice(&bi[bn..2 * bn]);
                v
            }
            None => vec![0u64; 2 * n],
        };
        for (off, w) in xs {
            for k in 0..w {
                let b = off + k;
                init[(b / 64) as usize] |= 1 << (b % 64);
                init[n + (b / 64) as usize] |= 1 << (b % 64);
            }
        }
        for b in zeros.into_iter().flat_map(|z| z..z + 64).chain(two_state.into_iter().flat_map(|(o, w)| o..o + w)) {
            init[(b / 64) as usize] &= !(1 << (b % 64));
            init[n + (b / 64) as usize] &= !(1 << (b % 64));
        }
        for b in ones {
            init[(b / 64) as usize] |= 1 << (b % 64);
        }
        self.prog.classes[id as usize] =rt::ClassDef { name: name.to_string(), width, init, events };
        let init_scope = self.new_scope(format!("{path}.$init"), Some(scope), file);
        let init_this = self.new_var(format!("{path}.$init.this"), 64, false);
        self.prog.names.pop();
        self.sigs.types[init_this as usize] = Type::Class(id);
        self.scopes[init_scope].syms.insert("this".into(), Sym::Sig(init_this));
        self.classes.list[id as usize] = ClassInfo { name: name.to_string(), decl: c, base, ifaces: ifaces.clone(), scope, props, init_scope, init_this };
        self.line = c.line;
        self.check_interfaces(id)?;
        self.check_pure_constraints(id)?;
        self.classes.by_name.insert((sid, name.to_string()), id);
        self.classes.of_scope.insert(scope, id);
        for (n, _) in self.classes.pending_names.iter().filter(|(_, c)| *c == id) {
            self.hier.pkg_scopes.insert(n.clone(), scope);
        }
        self.classes.pending_names.retain(|(_, c)| *c != id);
        Ok(())
    }

    /// The specializations typedefs `tds` of scope `sid` name (`typedef C #(..) T;`): made
    /// now, for `T::f()` and `D::T::x` (`named_type_class`).
    pub(crate) fn spec_typedefs<'t>(&mut self, tds: impl Iterator<Item = &'t Typedef>, sid: usize) -> R<()> {
        for td in tds {
            if let TypeKind::Spec { scope, name, args } = &td.ty.kind {
                if td.ty.packed.is_empty() && td.dims.is_empty() && td.heap.is_empty() {
                    let full = match scope {
                        Some(p) => format!("{p}::{name}"),
                        None => name.clone(),
                    };
                    let c = self.specialize(&full, args, sid)?;
                    self.classes.typedef_specs.insert((sid, td.name.clone()), c);
                }
            }
        }
        Ok(())
    }

    /// The names of the static properties that class `c` (and its base classes) declare in
    /// their scopes.
    pub(crate) fn base_static_props(&self, mut c: u32) -> HashSet<&'a str> {
        let mut out = HashSet::new();
        loop {
            let ci = &self.classes.list[c as usize];
            for it in &ci.decl.static_props {
                if let Item::Decl(d) = it {
                    out.extend(d.names.iter().map(|n| n.name.as_str()));
                }
            }
            match ci.base {
                Some(b) => c = b,
                None => return out,
            }
        }
    }

    /// The name `find_class` finds class `r` by from scope `sid`: as written, or `$class#N`
    /// of the specialization its parameter values make there (made now, once per name and
    /// scope).
    pub(crate) fn class_ref(&mut self, r: &ClassRef, sid: usize) -> R<String> {
        let Some(args) = &r.args else { return Ok(r.name.clone()) };
        let key = (Rc::as_ptr(args) as usize, sid);
        let c = match self.classes.spec_uses.get(&key) {
            Some(&c) => c,
            None => {
                let c = self.specialize(&r.name, args, sid)?;
                self.classes.spec_uses.insert(key, c);
                c
            }
        };
        // (typedefs of it: found in its scope)
        if !r.path.is_empty() {
            self.ensure_declared(c)?;
        }
        Ok(Self::spec_name(c, &r.path))
    }

    /// The specializations `uses` named in scope `sid` (`Item::SpecUse`), made before code
    /// is compiled where their arguments can be evaluated in `sid` (others, naming a
    /// block's or subroutine's names, are made where they are used).
    pub(crate) fn spec_uses<'u>(&mut self, uses: impl Iterator<Item = &'u SpecUse>, sid: usize) {
        let line = self.line;
        for u in uses {
            let Some(args) = &u.class.args else { continue };
            // (the typedefs around it: in a scope of their own)
            let s = match u.typedefs.is_empty() {
                true => sid,
                false => {
                    let file = self.file.clone();
                    let s = self.new_scope(format!("{}.$spec", self.scopes[sid].name), Some(sid), file);
                    self.declare_typedefs(&u.typedefs, s);
                    s
                }
            };
            let _ = self.specialize(&u.class.name, args, s);
        }
        self.line = line;
    }

    /// The name of class `c`, then of the classes typedefs `path` in it name.
    fn spec_name(c: u32, path: &[String]) -> String {
        let mut s = format!("$class#{c}");
        path.iter().for_each(|p| s += &format!("::{p}"));
        s
    }

    /// `class_ref` of a specialization made before (from scope `sid` or one enclosing it).
    pub(crate) fn class_ref_ro(&self, r: &ClassRef, sid: usize) -> Option<String> {
        let Some(args) = &r.args else { return Some(r.name.clone()) };
        let p = Rc::as_ptr(args) as usize;
        let mut s = Some(sid);
        while let Some(k) = s {
            if let Some(&c) = self.classes.spec_uses.get(&(p, k)) {
                return Some(Self::spec_name(c, &r.path));
            }
            s = self.scopes[k].parent;
        }
        None
    }

    /// `C #(args)` used in scope `sid`: the class with these parameter values, declared
    /// where C is (once for equal values).
    pub(crate) fn specialize(&mut self, class: &str, args: &[Conn], sid: usize) -> R<u32> {
        self.classes.quiet.set(true);
        let g = self.find_class(class, sid);
        self.classes.quiet.set(false);
        let Some(g) = g else { return self.err(format!("unknown class '{class}'")) };
        let (decl, dscope) = (self.classes.list[g as usize].decl, self.classes.decl_scope[&g]);
        if decl.params.is_empty() {
            return self.err(format!("class '{class}' has no parameters"));
        }
        // (the class itself first, when no class is being declared: a specialization with
        // its parameters' default values is the class)
        let free = !self.classes.declaring.contains(&g);
        if free && self.classes.list[g as usize].scope == UNDECLARED && !Self::needs_params(decl) && self.classes.list[g as usize].name == decl.name {
            self.declare_now(g)?;
        }
        let (ovs, written) = self.spec_written(g, args, sid)?;
        let id = match self.classes.specs.get(&written) {
            Some(&id) => id,
            None => {
                self.classes.spec_count += 1;
                // (`C#sN`: a name no class has)
                let own = format!("{}#s{}", decl.name, self.classes.spec_count);
                let id = self.reserve_class(decl, &own, dscope);
                // (the class may use this specialization itself: `typedef C #(T) this_type;`)
                self.classes.specs.insert(written.clone(), id);
                let scope = match self.at(Loc::NONE, |c| c.class_params(decl, dscope, &own, &ovs, id)) {
                    Ok(s) => s,
                    Err(e) => {
                        // (no class for these values: a use made up front may fail, `spec_uses`)
                        self.classes.specs.remove(&written);
                        return Err(e);
                    }
                };
                // the same parameter values as the class itself or another specialization:
                // that class (the new one goes unused)
                let key = self.spec_key(g, scope);
                // (the class itself also while it is being declared: `typedef C #(T)
                // this_type;` in its body)
                let gscope = self.class_scope(g);
                let generic = gscope != UNDECLARED && self.classes.list[g as usize].name == decl.name;
                let id = match self.classes.specs.get(&key) {
                    Some(&other) => other,
                    None if generic && key == self.spec_key(g, gscope) => g,
                    None => {
                        // (before the body: the body may name the class with its values
                        // written otherwise, `typedef C #(T, Tname) this_type;` in `C #(T)`)
                        self.classes.specs.insert(key.clone(), id);
                        if self.base_in_progress(decl, scope) {
                            self.classes.pending_bodies.push((id, decl, dscope, own, scope));
                        } else if let Err(e) = self.at(Loc::NONE, |c| c.declare_class_body(decl, dscope, &own, id, scope)) {
                            // (no class for these values yet: a use made up front, `spec_uses`,
                            // may come before a type the body needs; a later use makes it again)
                            self.classes.specs.remove(&key);
                            self.classes.specs.remove(&written);
                            return Err(e);
                        }
                        id
                    }
                };
                self.classes.specs.insert(key, id);
                self.classes.specs.insert(written, id);
                id
            }
        };
        // a use of the specialization, unless it is named in the body of a parameterized
        // class: then it is used if that class is
        match self.class_of_scope(sid) {
            Some(x) if x == id => {}
            Some(x) if !self.classes.list[x as usize].decl.params.is_empty() => self.classes.owners.borrow_mut().entry(id).or_default().push(x),
            _ => {
                self.classes.used.borrow_mut().insert(id);
            }
        }
        Ok(id)
    }

    /// A parameter value as text, for the key of a specialization.
    fn pval_key(v: &PVal) -> String {
        match v {
            PVal::Int(c) | PVal::Str(c) => format!("{c:?}"),
            PVal::Default => "default".into(),
            PVal::Real(r) => format!("{}", r.to_bits()),
            PVal::Type(t) => format!("{t:?}"),
            PVal::Array(w) => format!("{w:?}"),
        }
    }

    /// The key of a specialization of class `g` (or `g` itself) by the values its parameter
    /// ports have in `scope`.
    fn spec_key(&self, g: u32, scope: usize) -> String {
        let decl = self.classes.list[g as usize].decl;
        let mut k = format!("{g}=");
        for p in &decl.params {
            let n = match p {
                Item::Param(p) => &p.name,
                Item::TypeParam { name, .. } => name,
                _ => continue,
            };
            let v = match self.scopes[scope].syms.get(n) {
                Some(Sym::Const(c)) => format!("{c:?}"),
                Some(Sym::Real(r)) => format!("{}", r.to_bits()),
                Some(Sym::Type(t)) => format!("{t:?}"),
                _ => "?".into(),
            };
            k.push_str(&format!("{n}={v};"));
        }
        k
    }

    /// The type of a class property (of type `t`), and its layout for a struct.
    fn prop_type(&mut self, d: &Decl, t: &DeclTy, sid: usize) -> R<(Type, Option<Rc<crate::types::Packed>>)> {
        let r = &t.r;
        // a struct type (also given by a type parameter): stored flat
        let structs = r.packed.fields.is_some();
        // a queue, dynamic or associative array type given by a type parameter
        if let (true, Some(h), true, true) = (r.param, r.heap.first(), r.unpacked.is_empty(), d.names.iter().all(|n| n.heap.is_none())) {
            let (base, layout) = if structs {
                self.sigs.has_structs = true;
                (Type::vec(r.packed.width() as u32, r.packed.signed), Some(Rc::new(r.packed.clone())))
            } else {
                (r.ty, None)
            };
            return Ok((self.dyn_prop_type(t, base, h, sid)?, layout));
        }
        if r.param && (!r.unpacked.is_empty() || !r.heap.is_empty()) {
            return self.err("an array or queue type given by a type parameter is not supported here");
        }
        if structs {
            if !r.heap.is_empty() || !r.unpacked.is_empty() {
                return self.err("an array of structs as a class property is not supported");
            }
            self.sigs.has_structs = true;
            return Ok((Type::vec(r.packed.width() as u32, r.packed.signed), Some(Rc::new(r.packed.clone()))));
        }
        // a vector whose range is not `[w-1:0]`, or of several packed dimensions: its selects
        // go through its layout, as a struct member's do
        let p = &r.packed;
        let scalar = d.names.iter().all(|n| n.dims.is_empty() && n.heap.is_none());
        if scalar && matches!(r.ty, Type::Vec { .. }) && r.unpacked.is_empty() && r.heap.is_empty() && p.enum_names.is_none() && (p.dims.len() > 1 || p.dims.first().is_some_and(|&(m, l)| l != 0 || m < l)) {
            self.sigs.has_structs = true;
            return Ok((Type::vec(p.width() as u32, p.signed), Some(Rc::new(p.clone()))));
        }
        Ok((self.prop_type_plain(t, sid)?, None))
    }

    /// The declared range of vector property `m` of class `c` (or of a base class), if it
    /// has one written.
    pub(crate) fn prop_range(&mut self, c: u32, m: &str) -> R<Option<(i64, i64)>> {
        let mut x = Some(c);
        while let Some(k) = x {
            let ci = &self.classes.list[k as usize];
            let scope = self.class_scope(k);
            let found = ci.decl.props.iter().find(|d| d.names.iter().any(|n| n.name == m));
            if let Some(d) = found {
                let t = self.decl_ty(d, scope)?;
                if t.r.packed.fields.is_some() || !t.packed.is_empty() {
                    return Ok(None);
                }
                return Ok(t.range);
            }
            x = ci.base;
        }
        Ok(None)
    }

    /// The type of a class property of no struct type.
    fn prop_type_plain(&mut self, t: &DeclTy, sid: usize) -> R<Type> {
        Ok(match t.r.ty {
            Type::Class(_) => Type::Class(self.class_named(t.class_name().unwrap_or_default(), sid)?),
            Type::Vec { .. } => {
                let (m, l, signed, _) = t.var_vector();
                Type::vec(((m - l).abs() + 1) as u32, signed)
            }
            other => other,
        })
    }

    /// The type of property `n` of declaration `d` (of type `elem`) when it is a queue,
    /// dynamic or associative array (also of such arrays: `int m[string][$]`).
    fn dyn_prop_type_of(&mut self, d: &DeclTy, elem: Type, n: &Declarator, sid: usize) -> R<Option<Type>> {
        let Some(h) = &n.heap else { return Ok(None) };
        let t = self.dyn_prop_type(d, elem, h, sid)?;
        if n.inner.is_empty() {
            return Ok(Some(t));
        }
        let Type::Dyn { kind, elem } = t else { unreachable!() };
        let elem = self.nest_elem(elem, &n.inner, sid)?;
        Ok(Some(Type::Dyn { kind, elem }))
    }

    /// The type of a property that is a queue, dynamic or associative array of `elem`.
    fn dyn_prop_type(&mut self, d: &DeclTy, elem: Type, h: &HeapKind, sid: usize) -> R<Type> {
        let (w, signed) = match elem {
            Type::Vec { w, signed } => (w, signed),
            _ => (64, false),
        };
        let kind = self.dyn_kind(h, sid)?;
        let elem = self.elem_for(d.kind, w, signed, d.class_name(), sid)?;
        if elem.leaf == crate::types::Leaf::Str || matches!(kind, DynKind::Assoc(rt::KeyKind::Str)) {
            self.intern(b"");
        }
        self.sigs.has_dyn = true;
        Ok(Type::Dyn { kind, elem })
    }

    /// The class `name` names in scope `sid` as the type of a handle: an error for none, and
    /// for a parameterized class with a parameter without a default (only its
    /// specializations exist).
    pub(crate) fn class_named(&self, name: &str, sid: usize) -> R<u32> {
        let c = self.find_class(name, sid).ok_or_else(|| self.mkerr(format!("unknown class '{name}'")))?;
        let ci = &self.classes.list[c as usize];
        if Self::needs_params(ci.decl) && ci.name == ci.decl.name {
            return self.err(format!("class '{name}' has parameters without a default: it needs parameter values ('{name} #(...)')"));
        }
        Ok(c)
    }

    /// Class `c` has a parameter without a default value: only its specializations exist.
    pub(crate) fn needs_params(c: &ClassDecl) -> bool {
        c.params.iter().any(|p| match p { Item::Param(d) => d.value.is_none(), Item::TypeParam { default, .. } => default.is_none(), _ => false })
    }

    /// The class named `name` visible from scope `sid`.
    /// The parameterized classes as declared (their names) that were left out of a virtual
    /// call and turned out to be used later: compiled again, knowing them used from the
    /// start (`Classes::pre_used`), the calls include them.
    pub(crate) fn late_used_classes(&self) -> Vec<String> {
        let skipped: Vec<u32> = self.classes.skipped.borrow().iter().copied().collect();
        let mut v: Vec<String> = skipped
            .into_iter()
            .filter(|&c| self.class_used(c))
            .map(|c| &self.classes.list[c as usize])
            .filter(|ci| ci.name == ci.decl.name && !self.classes.pre_used.contains(&ci.name))
            .map(|ci| ci.name.clone())
            .collect();
        v.sort();
        v
    }

    /// A parameterized class left out of a virtual call that turned out to be used later:
    /// that call would miss its methods.
    pub(crate) fn check_skipped_classes(&self) -> R<()> {
        let skipped: Vec<u32> = self.classes.skipped.borrow().iter().copied().collect();
        match skipped.into_iter().find(|&c| self.class_used(c)) {
            Some(c) => self.err(format!(
                "class '{}' is used after a virtual call that could reach it was compiled: not supported",
                self.classes.list[c as usize].name
            )),
            None => Ok(()),
        }
    }

    /// Parameterized class `c` (as declared or a specialization) is used (`Classes::used`).
    pub(crate) fn class_used(&self, c: u32) -> bool {
        let mut seen = vec![c];
        let mut todo = vec![c];
        while let Some(x) = todo.pop() {
            let ci = &self.classes.list[x as usize];
            if self.classes.used.borrow().contains(&x) || (ci.name == ci.decl.name && self.classes.pre_used.contains(&ci.name)) {
                return true;
            }
            let owners = self.classes.owners.borrow().get(&x).cloned().unwrap_or_default();
            for o in owners {
                // (a class that is not parameterized is used)
                if self.classes.list[o as usize].decl.params.is_empty() {
                    return true;
                }
                if !seen.contains(&o) {
                    seen.push(o);
                    todo.push(o);
                }
            }
        }
        false
    }

    /// The class that typedef or type parameter `named` names, if it names one (through
    /// further typedefs: `depth` of them so far).
    fn named_type_class(&self, named: crate::resolve::Named, depth: u32) -> Option<u32> {
        match named {
            crate::resolve::Named::Param(t) => match t.ty {
                Type::Class(c) => Some(c),
                _ => None,
            },
            crate::resolve::Named::Typedef(td, ts) => {
                // (`typedef C #(..) T;`: the specialization made with the scope's, `spec_typedefs`)
                if let TypeKind::Spec { .. } = &td.ty.kind {
                    return self.classes.typedef_specs.get(&(ts, td.name.clone())).copied();
                }
                let TypeKind::Named { scope, name } = &td.ty.kind else { return None };
                if !td.ty.packed.is_empty() || !td.dims.is_empty() || !td.heap.is_empty() || depth > 32 {
                    return None;
                }
                let full = match scope {
                    Some(p) => format!("{p}::{name}"),
                    None => name.clone(),
                };
                let quiet = self.classes.quiet.replace(true);
                let c = self.find_class(&full, ts);
                self.classes.quiet.set(quiet);
                if c.is_some() || scope.is_some() {
                    return c;
                }
                let next = self.type_name_in(name, ts)?;
                self.named_type_class(next, depth + 1)
            }
        }
    }

    /// The class `name` visible from scope `sid` (also through imports and `P::C`).
    pub(crate) fn find_class(&self, name: &str, sid: usize) -> Option<u32> {
        let c = self.find_class_here(name, sid)?;
        // (a use of a parameterized class as declared: outside its own body)
        if !self.classes.quiet.get() {
            let ci = &self.classes.list[c as usize];
            if !ci.decl.params.is_empty() && ci.name == ci.decl.name {
                match self.class_of_scope(sid) {
                    Some(x) if x == c => {}
                    // (in the body of a parameterized class: used if that class is)
                    Some(x) if !self.classes.list[x as usize].decl.params.is_empty() => {
                        let mut o = self.classes.owners.borrow_mut();
                        let v = o.entry(c).or_default();
                        if !v.contains(&x) {
                            v.push(x);
                        }
                    }
                    _ => {
                        self.classes.used.borrow_mut().insert(c);
                    }
                }
            }
        }
        Some(c)
    }

    /// The scope of the class `name` names from scope `sid` (declared there or in an
    /// enclosing scope), once the class is declared.
    pub(crate) fn visible_class_scope(&self, name: &str, sid: usize) -> Option<usize> {
        if self.classes.list.is_empty() {
            return None;
        }
        let c = self.find_class_here(name, sid)?;
        Some(self.class_scope(c)).filter(|&s| s != UNDECLARED)
    }

    /// The class `name` declared in scope `sid` or the scopes around it.
    fn find_class_here(&self, name: &str, sid: usize) -> Option<u32> {
        let c = self.find_class_named(name, sid);
        // a typedef naming a class (`typedef C #(..) T;`; not again while looking for one:
        // the lookup asks for base classes)
        if c.is_none() && !name.contains("::") && !self.classes.typedef_lookup.replace(true) {
            let c = self.find_type_name(None, name, sid).and_then(|n| self.named_type_class(n, 0));
            self.classes.typedef_lookup.set(false);
            return c;
        }
        c
    }

    /// The class declared as `name` in scope `sid` or the scopes around it (no imports).
    fn find_class_named(&self, name: &str, mut sid: usize) -> Option<u32> {
        if let Some(i) = name.strip_prefix("virtual ") {
            return self.classes.vifs.get(i).copied();
        }
        // (a class itself, `pval`)
        if let Some(Ok(id)) = name.strip_prefix("$class#").map(str::parse) {
            return Some(id);
        }
        // a type parameter (or typedef) naming a class
        if let Some(Sym::Type(t)) = self.lookup(name, sid) {
            if let Type::Class(c) = t.ty {
                return Some(c);
            }
        }
        if let Some((a, n)) = name.rsplit_once("::") {
            // `P::C`: class C of package P
            if let Some(c) = self.hier.pkg_scopes.get(a).and_then(|&ps| self.classes.by_name.get(&(self.member_scope(ps, n), n.to_string()))) {
                return Some(*c);
            }
            // `C::T`: the class typedef T of class C names (in C's scope)
            let cs = self.classes.list[self.find_class(a, sid)? as usize].scope;
            // (a class being declared has no scope yet)
            if cs == usize::MAX {
                return None;
            }
            let named = self.type_name_in(n, cs)?;
            return self.named_type_class(named, 0);
        }
        loop {
            if let Some(&c) = self.classes.by_name.get(&(sid, name.to_string())) {
                return Some(c);
            }
            if let Some(&c) = self.scopes[sid].name_import(name).and_then(|&p| self.classes.by_name.get(&(p, name.to_string()))) {
                return Some(c);
            }
            for &p in &self.scopes[sid].imports {
                if let Some(&c) = self.classes.by_name.get(&(p, name.to_string())) {
                    return Some(c);
                }
            }
            // a class's scope: also the names of its base classes (a specialization named
            // through an inherited typedef is the base class's, of its parameter values)
            if let Some(&k) = self.classes.of_scope.get(&sid) {
                let mut b = self.classes.list[k as usize].base;
                while let Some(x) = b {
                    if let Some(&c) = self.classes.by_name.get(&(self.classes.list[x as usize].scope, name.to_string())) {
                        return Some(c);
                    }
                    b = self.classes.list[x as usize].base;
                }
            }
            match self.scopes[sid].parent {
                Some(p) => sid = p,
                // a class of the built-in package `std`, imported into every scope (IEEE
                // 1800-2017 26.7)
                None => return self.hier.pkg_scopes.get("std").and_then(|ps| self.classes.by_name.get(&(*ps, name.to_string()))).copied(),
            }
        }
    }

    /// The class scope `sid` is in (its own scope, a method's or a property initializer's)
    /// and the class's name as declared (also for a specialization being declared).
    pub(crate) fn enclosing_class_scope(&self, mut sid: usize) -> Option<(usize, &str)> {
        loop {
            if let Some(&c) = self.classes.of_scope.get(&sid) {
                return Some((sid, &self.classes.list[c as usize].decl.name));
            }
            sid = self.scopes[sid].parent?;
        }
    }

    /// The class whose method (or property initializer) scope `sid` is in.
    pub(crate) fn class_of_scope(&self, mut sid: usize) -> Option<u32> {
        loop {
            if let Some(&c) = self.classes.of_scope.get(&sid) {
                return Some(c);
            }
            sid = self.scopes[sid].parent?;
        }
    }

    /// Member `m` of class `c` used in scope `sid`: a `local` one only inside the class
    /// declaring it, a `protected` one only there and in classes derived from it (IEEE
    /// 1800-2017 8.18).
    pub(crate) fn check_access(&self, c: u32, m: &str, sid: usize) -> R<()> {
        if self.subr.any_access {
            return Ok(());
        }
        let m = m.strip_prefix("$flat:").unwrap_or(m);
        let mut x = Some(c);
        while let Some(k) = x {
            let ci = &self.classes.list[k as usize];
            if let Some(&(_, local)) = ci.decl.hidden.iter().find(|h| h.0 == m) {
                let from = self.class_of_scope(sid);
                let ok = match from {
                    Some(a) if local => a == k,
                    Some(mut a) => loop {
                        if a == k {
                            break true;
                        }
                        match self.classes.list[a as usize].base {
                            Some(b) => a = b,
                            None => break false,
                        }
                    },
                    None => false,
                };
                if !ok {
                    let what = if local { "local" } else { "protected" };
                    return self.err(format!("'{m}' is a {what} member of class '{}' and not visible here", ci.name));
                }
                return Ok(());
            }
            // declared here without a qualifier: public
            if ci.decl.props.iter().any(|d| d.names.iter().any(|n| n.name == m)) || ci.decl.methods.iter().any(|f| f.name == m) {
                return Ok(());
            }
            x = ci.base;
        }
        Ok(())
    }

    /// A method of class `c` or of a base class: (method, the class declaring it).
    pub(crate) fn find_method(&self, c: u32, name: &str) -> Option<(&'a SubroutineDecl, u32)> {
        let mut x = Some(c);
        while let Some(k) = x {
            let ci = &self.classes.list[k as usize];
            if let Some(f) = ci.decl.methods.iter().find(|f| f.name == name) {
                return Some((f, k));
            }
            x = ci.base;
        }
        // (a method an abstract class leaves to a derived class: its interface's prototype)
        let mut x = Some(c);
        while let Some(k) = x {
            let ci = &self.classes.list[k as usize];
            for &i in &ci.ifaces {
                let mut v = Vec::new();
                self.iface_methods(i, &mut v);
                if let Some(&m) = v.iter().find(|(f, _)| f.name == name) {
                    return Some(m);
                }
            }
            x = ci.base;
        }
        None
    }

    /// A parameter or enum constant `name` of class `c` (or of a base class).
    pub(crate) fn class_const(&self, c: u32, name: &str) -> Option<Sym> {
        let s = self.class_scope(c);
        match self.scopes.get(s)?.syms.get(name) {
            Some(x @ (Sym::Const(_) | Sym::Real(_))) => Some(x.clone()),
            _ => None,
        }
    }

    /// `T::x` through type parameter `T` (`ExprKind::ClassMember`): the name to evaluate
    /// instead and the scope to evaluate it in, a constant of the class (in the class's
    /// scope) or a static property (a variable of the class's scope); also of a base
    /// class. None for any other expression.
    /// Also an enum method of a variable of a type parameter's enum (`enum_method`).
    /// Also a static property through any handle expression, and selects of one
    /// (`static_root`).
    pub(crate) fn class_member(&mut self, e: &Expr, sid: usize) -> R<Option<(Expr, usize)>> {
        if let ExprKind::ClassMember { class, .. } = &e.kind {
            self.class_ref(class, sid)?;
            // (a class of a scope whose parameters or typedefs are elaborated before its
            // classes are declared, `C::x` used there: declared now)
            if class.args.is_none() && class.path.is_empty() {
                if let Some(c) = self.find_class_named(&class.name, sid) {
                    if self.class_scope(c) == UNDECLARED {
                        self.declare_now(c)?;
                    }
                }
            }
        }
        if let Some(x) = self.class_member_ro(e, sid)? {
            return Ok(Some(x));
        }
        if let Some(x) = self.static_via_handle(e, sid, false) {
            return Ok(Some(x));
        }
        Ok(self.static_root(e, sid).map(|x| (x, sid)))
    }

    /// `class_member` where only a handle that is a variable is known.
    pub(crate) fn class_member_ro(&self, e: &Expr, sid: usize) -> R<Option<(Expr, usize)>> {
        if let Some(x) = self.enum_method(e, sid)? {
            return Ok(Some((x, sid)));
        }
        if let Some(x) = self.static_via_name(e, sid, false) {
            return Ok(Some(x));
        }
        let ExprKind::ClassMember { class: cref, name } = &e.kind else { return Ok(None) };
        let Some(class) = self.class_ref_ro(cref, sid) else {
            return self.err(format!("'{cref}::{name}': the specialization is not made yet"));
        };
        let class = &class;
        let cn = match self.lookup(class, sid) {
            Some(Sym::Type(t)) => match t.ty {
                Type::Class(c) => Some(format!("$class#{c}")),
                _ => None,
            },
            // (a specialization `C#k`)
            _ => Some(class.clone()),
        };
        let Some(mut c) = self.own_class(cref, sid).or_else(|| cn.and_then(|n| self.find_class(&n, sid))) else {
            return self.err(format!("'{class}::{name}': '{class}' is not a class here"));
        };
        // outside a parameterized class, `C::x` needs parameter values (IEEE 1800-2017 8.25.1)
        let ci = &self.classes.list[c as usize];
        if !ci.decl.params.is_empty() && ci.name == ci.decl.name && *class == ci.name && self.class_of_scope(sid) != Some(c) {
            return self.err(format!("'{class}' is a parameterized class: '{class}::' needs parameter values here ('{class} #(...)::')"));
        }
        // `C::f` of a static function without arguments: a call (IEEE 1800-2017 13.4.5)
        if self.class_const(c, name).is_none() && !self.classes.list[c as usize].props.iter().any(|p| p.name == *name) {
            if let Some((_, owner)) = self.find_method(c, name) {
                if self.classes.list[owner as usize].decl.statics.iter().any(|s| s == name) {
                    return Ok(Some((ExprKind::StaticCall(cref.clone(), name.clone(), vec![]).into(), sid)));
                }
            }
        }
        loop {
            let ci = &self.classes.list[c as usize];
            // (a static property: in the class's scope)
            if self.class_const(c, name).is_some() || ci.decl.static_props.iter().any(|d| matches!(d, Item::Decl(d) if d.names.iter().any(|x| x.name == *name))) {
                return Ok(Some((ExprKind::Ident(name.clone()).into(), ci.scope)));
            }
            match ci.base {
                Some(b) => c = b,
                None => return self.err(format!("class '{}' has no static property or constant '{name}'", self.classes.list[c as usize].name)),
            }
        }
    }

    /// `h.x`, x a static property of the class of handle h (IEEE 1800-2017 8.9; the
    /// lowering maps it where it knows the class): its variable and the scope naming it, or
    /// (`anywhere`) a name of it that any scope resolves.
    pub(crate) fn static_via_handle(&mut self, e: &Expr, sid: usize, anywhere: bool) -> Option<(Expr, usize)> {
        if let Some(x) = self.static_via_name(e, sid, anywhere) {
            return Some(x);
        }
        let ExprKind::Member(b, m) = &e.kind else { return None };
        if self.classes.list.is_empty() || matches!(&b.kind, ExprKind::Ident(_) | ExprKind::Hier(_)) {
            return None;
        }
        // (a handle given by an expression: `this.h.x`, `f().x`)
        let c = self.handle_class(b, sid).ok()??;
        self.static_of_class(c, m, sid, anywhere)
    }

    /// `static_via_handle` of a handle that is a variable (`h.x`, `inst.h.x`).
    pub(crate) fn static_via_name(&self, e: &Expr, sid: usize, anywhere: bool) -> Option<(Expr, usize)> {
        if self.classes.list.is_empty() {
            return None;
        }
        let ExprKind::Member(b, m) = &e.kind else { return None };
        let c = match &b.kind {
            ExprKind::Ident(n) if n != "super" => match self.lookup(n, sid)? {
                Sym::Sig(s) => match self.sig_type(s) {
                    Type::Class(c) => c,
                    _ => return None,
                },
                _ => return None,
            },
            ExprKind::Hier(p) => match self.lookup_hier(p, sid)? {
                Sym::Sig(s) => match self.sig_type(s) {
                    Type::Class(c) => c,
                    _ => return None,
                },
                _ => return None,
            },
            _ => return None,
        };
        self.static_of_class(c, m, sid, anywhere)
    }

    /// `C::x` / `C #(..)::x` (`ExprKind::ClassMember`) of a static property: a name of the
    /// property that any scope resolves.
    pub(crate) fn static_lhs(&mut self, e: &Expr, sid: usize) -> R<Option<Expr>> {
        let ExprKind::ClassMember { class, name } = &e.kind else { return Ok(None) };
        let cn = self.class_ref(class, sid)?;
        let c = match self.own_class(class, sid) {
            Some(c) => c,
            None => self.named_class(&cn, sid)?,
        };
        self.ensure_declared(c)?;
        Ok(self.static_of_class(c, name, sid, true).map(|x| x.0))
    }

    /// The class `class` names in scope `sid` when it is the name of the class `sid` is in:
    /// inside a class, its own name without parameter values is the specialization the
    /// code belongs to (IEEE 1800-2017 8.25.1).
    fn own_class(&self, class: &ClassRef, sid: usize) -> Option<u32> {
        if class.args.is_some() || !class.path.is_empty() {
            return None;
        }
        let (cs, n) = self.enclosing_class_scope(sid)?;
        if n != class.name {
            return None;
        }
        self.classes.of_scope.get(&cs).copied()
    }

    /// A static property `e` through a handle or a class name (`static_via_handle`,
    /// `static_lhs`), with a name that any scope resolves.
    fn static_anywhere(&mut self, e: &Expr, sid: usize) -> Option<Expr> {
        if let ExprKind::ClassMember { .. } = &e.kind {
            return self.static_lhs(e, sid).ok().flatten();
        }
        self.static_via_handle(e, sid, true).map(|x| x.0)
    }

    /// Static property `m` of class `c` (or of a base class): `static_via_handle`.
    pub(crate) fn static_of_class(&self, mut c: u32, m: &str, sid: usize, anywhere: bool) -> Option<(Expr, usize)> {
        if c == NONE {
            return None;
        }
        loop {
            let ci = &self.classes.list[c as usize];
            if ci.decl.static_props.iter().any(|d| matches!(d, Item::Decl(d) if d.names.iter().any(|x| x.name == *m))) {
                let scope = self.class_scope(c);
                // (in the class's scope)
                if matches!(self.scopes.get(scope).and_then(|sc| sc.syms.get(m)), Some(Sym::Sig(_))) {
                    let n = if anywhere { format!("{}::{m}", ci.name) } else { m.to_string() };
                    return Some((ExprKind::Ident(n).into(), if anywhere { sid } else { scope }));
                }
                return None;
            }
            c = ci.base?;
        }
    }

    /// A select (`h.x[i]`, `h.x.m`) or method call (`h.x.size()`) of a static property
    /// through a handle: the same of the property's variable, by a name any scope resolves.
    /// None for any other expression.
    pub(crate) fn static_root(&mut self, e: &Expr, sid: usize) -> Option<Expr> {
        let b = |x: Expr| Box::new(x);
        Some(match &e.kind {
            ExprKind::Index(a, i) => ExprKind::Index(b(self.static_root(a, sid).or_else(|| self.static_anywhere(a, sid))?), i.clone()),
            ExprKind::Range(a, l, r) => ExprKind::Range(b(self.static_root(a, sid).or_else(|| self.static_anywhere(a, sid))?), l.clone(), r.clone()),
            ExprKind::IndexedRange(a, l, r, up) => {
                ExprKind::IndexedRange(b(self.static_root(a, sid).or_else(|| self.static_anywhere(a, sid))?), l.clone(), r.clone(), *up)
            }
            ExprKind::Member(a, m) if self.static_via_handle(e, sid, true).is_none() => {
                ExprKind::Member(b(self.static_root(a, sid).or_else(|| self.static_anywhere(a, sid))?), m.clone())
            }
            // (a method of one: `h.sp.size()`, its arguments where the call is; not the
            // random mode of the property itself, `h.sp.rand_mode()`)
            ExprKind::MethodCall(a, m, args) if m != "rand_mode" && m != "constraint_mode" => ExprKind::MethodCall(b(self.static_root(a, sid).or_else(|| self.static_anywhere(a, sid))?), m.clone(), args.clone()),
            _ => return None,
        }
        .into())
    }

    /// `obj.f` naming a method of the object's class that is no property: a call without
    /// arguments (IEEE 1800-2017 13.5.5, `obj.f()`).
    fn paren_free_call(&mut self, e: &Expr, sid: usize) -> R<Option<Expr>> {
        let ExprKind::Member(b, m) = &e.kind else { return Ok(None) };
        let Some(c) = self.handle_class(b, sid)? else { return Ok(None) };
        let ci = &self.classes.list[c as usize];
        if ci.props.iter().any(|p| p.name == *m) || self.class_const(c, m).is_some() || self.find_method(c, m).is_none() {
            return Ok(None);
        }
        Ok(Some(Expr::new(ExprKind::MethodCall(b.clone(), m.clone(), vec![]), e.line)))
    }

    /// The property `name` of class `c`.
    pub(crate) fn prop(&self, c: u32, name: &str) -> R<Prop> {
        let ci = &self.classes.list[c as usize];
        match ci.props.iter().rev().find(|p| p.name == name) {
            Some(p) => Ok(p.clone()),
            None => self.err(format!("class '{}' has no property '{name}'", ci.name)),
        }
    }

    /// Property `name` of class `c`, which is not an array.
    pub(crate) fn scalar_prop(&self, c: u32, name: &str) -> R<Prop> {
        let p = self.prop(c, name)?;
        if !p.dims.is_empty() {
            return self.err(format!("the whole array property '{name}' is not supported here (only its elements)"));
        }
        Ok(p)
    }

    /// An element of a fixed-size array property (`obj.a[i][j]`): (the handle expression,
    /// the property, an index per dimension); None if `e` is no such element.
    pub(crate) fn prop_elem<'e>(&mut self, e: &'e Expr, sid: usize) -> R<Option<(&'e Expr, Prop, Vec<&'e Expr>)>> {
        let mut idx = Vec::new();
        let mut cur = e;
        while let ExprKind::Index(a, i) = &cur.kind {
            idx.push(&**i);
            cur = a;
        }
        let ExprKind::Member(b, m) = &cur.kind else { return Ok(None) };
        if idx.is_empty() {
            return Ok(None);
        }
        let Some(c) = self.handle_class(b, sid)? else { return Ok(None) };
        // (a constant; a static property, a variable: `static_root`)
        let is_prop = self.classes.list[c as usize].props.iter().any(|p| p.name == *m);
        if self.class_const(c, m).is_some() || (!is_prop && self.static_of_class(c, m, sid, false).is_some()) {
            return Ok(None);
        }
        self.check_access(c, m, sid)?;
        let p = self.prop(c, m)?;
        if p.dims.is_empty() {
            return Ok(None);
        }
        // (`obj.a[i][b]`: a select of the element `obj.a[i]`)
        if idx.len() > p.dims.len() {
            return Ok(None);
        }
        if idx.len() != p.dims.len() {
            return self.err(format!("'{m}' has {} dimensions: a select of an element or a part of the array is not supported", p.dims.len()));
        }
        idx.reverse();
        Ok(Some((&**b, p, idx)))
    }

    /// A whole fixed-size array property (`obj.a`): its element width and dimensions, each
    /// (lowest index, size, descending); None for any other expression.
    pub(crate) fn prop_array_dims(&mut self, e: &Expr, sid: usize) -> R<Option<(u32, Vec<UnpackedDim>)>> {
        let ExprKind::Member(b, m) = &e.kind else { return Ok(None) };
        if self.classes.list.is_empty() {
            return Ok(None);
        }
        let Some(c) = self.handle_class(b, sid)? else { return Ok(None) };
        let Some(p) = self.classes.list[c as usize].props.iter().rev().find(|p| p.name == *m).cloned() else { return Ok(None) };
        if p.dims.is_empty() || self.class_const(c, m).is_some() {
            return Ok(None);
        }
        self.check_access(c, m, sid)?;
        Ok(Some((p.ty.width(), p.dims.iter().zip(&p.desc).map(|(&(lo, n), &d)| (lo, n, d)).collect())))
    }

    /// The flat element index (32-bit signed) of indices `idx` of array property `p`.
    fn prop_index(&mut self, p: &Prop, idx: &[&Expr], sid: usize) -> R<u32> {
        let b = |x: Expr| Box::new(x);
        let num = |v: i64| -> Expr {
            let n = ExprKind::Num(ferrooxide_front::ast::dec(v.unsigned_abs()));
            if v < 0 {
                ExprKind::Unary(UnOp::Neg, b(n.into())).into()
            } else {
                n.into()
            }
        };
        let mut lin: Option<Expr> = None;
        for (k, &(lo, n)) in p.dims.iter().enumerate() {
            let term = ExprKind::Binary(BinOp::Sub, b(idx[k].clone()), b(num(lo)));
            lin = Some(match lin {
                None => term.into(),
                Some(l) => ExprKind::Binary(BinOp::Add, b(ExprKind::Binary(BinOp::Mul, b(l), b(num(n as i64))).into()), b(term.into())).into(),
            });
        }
        self.expr(&lin.unwrap(), sid, 32, true)
    }

    /// The class of a handle expression (`super`: the base class of the method's class).
    pub(crate) fn handle_class(&mut self, e: &Expr, sid: usize) -> R<Option<u32>> {
        // (`C::h`, `C #(..)::h`: a static property)
        if let ExprKind::ClassMember { .. } = &e.kind {
            if let Some((n, s)) = self.class_member(e, sid)? {
                return self.handle_class(&n, s);
            }
        }
        if let ExprKind::Ident(n) = &e.kind {
            if n == "super" {
                let Some(c) = self.class_of_scope(sid) else { return self.err("`super` outside a class") };
                return match self.classes.list[c as usize].base {
                    Some(b) => Ok(Some(b)),
                    None => self.err(format!("class '{}' has no base class", self.classes.list[c as usize].name)),
                };
            }
        }
        if !matches!(&e.kind, ExprKind::Ident(_) | ExprKind::Hier(_) | ExprKind::Member(..) | ExprKind::MethodCall(..) | ExprKind::Index(..) | ExprKind::Call(..) | ExprKind::StaticCall(..) | ExprKind::Cond(..)) {
            return Ok(None);
        }
        // (a whole array property is no handle)
        if let ExprKind::Member(b, m) = &e.kind {
            if let Ok(Some(c)) = self.handle_class(b, sid) {
                if self.classes.list[c as usize].props.iter().rev().find(|p| p.name == *m).is_some_and(|p| !p.dims.is_empty()) {
                    return Ok(None);
                }
            }
        }
        Ok(match self.type_of(e, sid)? {
            Type::Class(c) => Some(c),
            _ => None,
        })
    }

    /// The slot of a handle's value (`super`: `this`).
    pub(crate) fn handle_value(&mut self, e: &Expr, sid: usize) -> R<u32> {
        let e = match &e.kind {
            ExprKind::Ident(n) if n == "super" => &Expr::new(ExprKind::Ident("this".into()), e.line),
            _ => e,
        };
        self.expr(e, sid, 64, false)
    }

    /// The type of a property access or a method call, None for other expressions.
    pub(crate) fn obj_type_of(&mut self, e: &Expr, sid: usize) -> R<Option<Type>> {
        if let Some(call) = self.paren_free_call(e, sid)? {
            return self.obj_type_of(&call, sid);
        }
        if let Some((c, _)) = self.iface_instance(e, sid) {
            return Ok(Some(Type::Class(c)));
        }
        match &e.kind {
            ExprKind::Null | ExprKind::New(_) => Ok(Some(Type::Class(NONE))),
            ExprKind::NewCopy(x) => self.type_of(x, sid).map(Some),
            ExprKind::NewTyped(c, _) => {
                let c = self.class_ref(c, sid)?;
                Ok(Some(Type::Class(self.named_class(&c, sid)?)))
            }
            ExprKind::StaticCall(cn, m, _) => {
                let cn = &self.class_ref(cn, sid)?;
                let c = self.named_class(cn, sid)?;
                self.ensure_declared(c)?;
                let (f, owner) = self.static_method(cn, m, sid)?;
                if f.ret.is_none() {
                    return self.err(format!("'{m}' gives no value"));
                }
                let scope = self.declared_scope(owner)?;
                self.func_ret_type(f, scope).map(Some)
            }
            ExprKind::Member(b, m) => match self.handle_class(b, sid)? {
                Some(c) => Ok(Some(match self.class_const(c, m) {
                    Some(Sym::Const(k)) => Type::vec(k.w, k.signed),
                    Some(Sym::Real(_)) => Type::Real,
                    _ => self.scalar_prop(c, m)?.ty,
                })),
                // `obj.e.triggered` (IEEE 1800-2017 15.5.3)
                None if m == "triggered" && matches!(self.type_of(b, sid), Ok(Type::Event)) => Ok(Some(Type::vec(1, false))),
                None => Ok(None),
            },
            // (a character of a string property: a byte)
            ExprKind::Index(a, _) if matches!(a.kind, ExprKind::Member(..)) && matches!(self.type_of(a, sid), Ok(Type::Str)) => Ok(Some(Type::vec(8, false))),
            ExprKind::Index(..) => Ok(self.prop_elem(e, sid)?.map(|(_, p, _)| p.ty)),
            // (`x.rand_mode()`, `c.constraint_mode()`: int)
            ExprKind::MethodCall(_, m, _) if m == "rand_mode" || m == "constraint_mode" => Ok(Some(Type::vec(32, true))),
            ExprKind::MethodCall(o, m, _) => {
                let Some(c) = self.handle_class(o, sid)? else {
                    // (a method of an array property: `heap.rs`, `arrmeth.rs`)
                    if matches!(o.kind, ExprKind::Member(..)) && self.fixed_arr(o, sid)?.is_some() {
                        return Ok(None);
                    }
                    if let Some(x) = self.enum_value_method(o, m, &[], sid)? {
                        return if m == "name" { Ok(Some(Type::Str)) } else { self.type_of(&x, sid).map(Some) };
                    }
                    match self.type_of(o, sid)? {
                        Type::Dyn { .. } => return Ok(None),
                        // a string method with an integral result (`c.name.len()`)
                        Type::Str => {
                            if let Some((w, s)) = Self::str_method_width(m) {
                                return Ok(Some(Type::vec(w, s)));
                            }
                            if crate::types::STR_METHODS.contains(&m.as_str()) {
                                return Ok(Some(Type::Str));
                            }
                        }
                        _ => {}
                    }
                    return self.err(format!("'.{m}()' of a value that is not an object"));
                };
                let Some((f, owner)) = self.find_method(c, m) else {
                    match m.as_str() {
                        "get_randstate" => return Ok(Some(Type::Str)),
                        "srandom" | "set_randstate" => return self.err(format!("'{m}' gives no value")),
                        _ => {}
                    }
                    return self.err(format!("class '{}' has no method '{m}'", self.classes.list[c as usize].name));
                };
                if f.ret.is_none() {
                    return self.err(format!("'{m}' gives no value"));
                }
                let scope = self.declared_scope(owner)?;
                self.func_ret_type(f, scope).map(Some)
            }
            _ => Ok(None),
        }
    }

    /// A property read or a method call: (slot, type); None for other expressions.
    pub(crate) fn obj_value(&mut self, e: &Expr, sid: usize) -> R<Option<(u32, Type)>> {
        if let Some(call) = self.paren_free_call(e, sid)? {
            return self.obj_value(&call, sid);
        }
        if let Some((c, s)) = self.iface_instance(e, sid) {
            return Ok(Some((self.iface_handle(s), Type::Class(c))));
        }
        match &e.kind {
            ExprKind::Null => Ok(Some((self.const_slot(&Const::zero(64)), Type::Class(NONE)))),
            ExprKind::New(_) => self.err("`new` needs a class handle to assign to"),
            ExprKind::NewTyped(c, args) => {
                let c = self.class_ref(c, sid)?;
                let c = self.named_class(&c, sid)?;
                Ok(Some((self.construct(c, args, sid)?, Type::Class(c))))
            }
            ExprKind::StaticCall(cn, m, args) => {
                let t = self.obj_type_of(e, sid)?.unwrap();
                let (r, _, _) = self.static_call(cn, m, args, sid)?;
                Ok(Some((r.unwrap(), t)))
            }
            ExprKind::NewCopy(x) => {
                let Some(c) = self.handle_class(x, sid)? else { return self.err("`new` copies an object") };
                let h = self.handle_value(x, sid)?;
                let d = self.tmp(64);
                self.emit(Instr::Obj { op: ObjOp::Copy, d, a: h, b: NONE, off: 0, w: 0 });
                // array properties are values: the copy gets arrays of its own (8.12)
                let props = self.classes.list[c as usize].props.clone();
                for p in props {
                    if let Type::Dyn { kind, elem } = p.ty {
                        let t = self.tmp(64);
                        self.emit(Instr::Obj { op: ObjOp::Get, d: t, a: d, b: NONE, off: p.off, w: 64 });
                        let n = self.dyn_copy(t, kind, elem);
                        self.emit(Instr::Obj { op: ObjOp::Set, d: NONE, a: d, b: n, off: p.off, w: 64 });
                    }
                }
                Ok(Some((d, Type::Class(c))))
            }
            ExprKind::Member(b, m) => {
                let Some(c) = self.handle_class(b, sid)? else {
                    // `obj.e.triggered` (IEEE 1800-2017 15.5.3)
                    if m == "triggered" && matches!(self.type_of(b, sid), Ok(Type::Event)) {
                        let h = self.expr(b, sid, 64, false)?;
                        let d = self.tmp(1);
                        self.emit(Instr::Ev { op: rt::EvOp::Triggered, d, a: h });
                        return Ok(Some((d, Type::vec(1, false))));
                    }
                    return Ok(None);
                };
                // a parameter or enum constant of the class
                match self.class_const(c, m) {
                    Some(Sym::Const(k)) => return Ok(Some((self.const_slot(&k), Type::vec(k.w, k.signed)))),
                    Some(Sym::Real(r)) => return Ok(Some((self.const_slot(&Const::from_i64(r.to_bits() as i64, 64, false)), Type::Real))),
                    _ => {}
                }
                self.check_access(c, m, sid)?;
                let p = self.scalar_prop(c, m)?;
                let h = self.handle_value(b, sid)?;
                let w = p.ty.width();
                let d = self.tmp(w);
                self.emit(Instr::Obj { op: ObjOp::Get, d, a: h, b: NONE, off: p.off, w });
                Ok(Some((d, p.ty)))
            }
            ExprKind::Index(..) => {
                let Some((b, p, idx)) = self.prop_elem(e, sid)? else { return Ok(None) };
                let h = self.handle_value(b, sid)?;
                let ix = self.prop_index(&p, &idx, sid)?;
                let w = p.ty.width();
                let d = self.tmp(w);
                self.emit(Instr::Obj { op: ObjOp::GetAt(p.count()), d, a: h, b: ix, off: p.off, w });
                Ok(Some((d, p.ty)))
            }
            ExprKind::MethodCall(o, m, args) => {
                let Some(t) = self.obj_type_of(e, sid)? else { return Ok(None) };
                let (r, _, _) = self.method_call(o, m, args, sid)?;
                Ok(Some((r.unwrap(), t)))
            }
            _ => Ok(None),
        }
    }

    /// The handle of an event object for an event target (IEEE 1800-2017 15.5.5): another
    /// such event, or `null`.
    pub(crate) fn event_value(&mut self, e: &Expr, sid: usize) -> R<u32> {
        match &e.kind {
            ExprKind::Null => Ok(self.const_slot(&Const::zero(64))),
            _ => match self.type_of(e, sid)? {
                Type::Event => self.expr(e, sid, 64, false),
                _ => self.err("only an event (of a class) or null can be assigned to an event property"),
            },
        }
    }

    /// The event-object handle `e` gives (an event property), None for other expressions
    /// (a module's event).
    pub(crate) fn event_handle(&mut self, e: &Expr, sid: usize) -> R<Option<u32>> {
        if !matches!(&e.kind, ExprKind::Ident(_) | ExprKind::Hier(_) | ExprKind::Member(..) | ExprKind::Index(..)) || self.classes.list.is_empty() {
            return Ok(None);
        }
        if let ExprKind::Ident(_) | ExprKind::Hier(_) = &e.kind {
            if let Some(expr::Base::Sig(_)) = self.resolve_base(e, sid).ok().flatten() {
                return Ok(None);
            }
        }
        Ok(match self.type_of(e, sid) {
            Ok(Type::Event) => Some(self.expr(e, sid, 64, false)?),
            _ => None,
        })
    }

    /// A handle value for a target of class `c` (`new(args)` makes an object of class `c`).
    pub(crate) fn handle_for(&mut self, e: &Expr, c: u32, sid: usize) -> R<u32> {
        match &e.kind {
            ExprKind::New(args) => self.construct(c, args, sid),
            ExprKind::Null => Ok(self.const_slot(&Const::zero(64))),
            _ => match self.type_of(e, sid)? {
                Type::Class(x) if x == c || x == NONE || self.derives(x, c) => self.handle_value(e, sid),
                Type::Class(x) if self.vif_iface(x).is_some() || self.vif_iface(c).is_some() => self.err(format!(
                    "a '{}' value cannot be assigned to a '{}' handle (another interface)",
                    self.classes.list[x as usize].name, self.classes.list[c as usize].name
                )),
                Type::Class(x) => self.err(format!(
                    "an object of class '{}' cannot be assigned to a handle of class '{}'",
                    self.classes.list[x as usize].name, self.classes.list[c as usize].name
                )),
                _ => self.err(format!("a value that is not an object cannot be assigned to a handle of class '{}'", self.classes.list[c as usize].name)),
            },
        }
    }

    /// The class named `name` (of `C::new`).
    pub(crate) fn named_class(&self, name: &str, sid: usize) -> R<u32> {
        // inside a class (or a specialization of it), its own name is that class: the
        // current specialization (`C::m()` in a method of `C#(byte)`)
        if !name.contains(['#', ':']) {
            if let Some(c) = self.class_of_scope(sid).filter(|&c| self.classes.list[c as usize].decl.name == name) {
                return Ok(c);
            }
        }
        match self.find_class(name, sid) {
            Some(c) => Ok(c),
            None => self.err(format!("unknown class '{name}'")),
        }
    }

    /// Class `c` is `base` or derives from it, or implements interface class `base`.
    pub(crate) fn derives(&self, c: u32, base: u32) -> bool {
        if c == base {
            return true;
        }
        let ci = &self.classes.list[c as usize];
        ci.base.is_some_and(|b| self.derives(b, base)) || ci.ifaces.iter().any(|&i| self.derives(i, base))
    }

    /// The methods of interface class `i` and of those it extends: (method, the interface
    /// class declaring it), the first of each name.
    fn iface_methods(&self, i: u32, out: &mut Vec<(&'a SubroutineDecl, u32)>) {
        let ci = &self.classes.list[i as usize];
        for f in &ci.decl.methods {
            if !out.iter().any(|(g, _)| g.name == f.name) {
                out.push((f, i));
            }
        }
        for &j in &ci.ifaces {
            self.iface_methods(j, out);
        }
    }

    /// The names of the types, parameters and constants class declaration `d` declares.
    fn own_consts(d: &ClassDecl) -> Vec<String> {
        let mut v = Vec::new();
        for p in &d.params {
            v.extend(p.enum_names().into_iter().map(|x| x.0));
            if let Item::Param(d) = p {
                v.push(d.name.clone());
            } else if let Item::TypeParam { name, .. } = p {
                v.push(name.clone());
            }
        }
        v.extend(d.consts.iter().flat_map(LocalConst::names));
        v.extend(d.typedefs.iter().map(|t| t.name.clone()));
        v
    }

    /// The types, parameters and constants of interface class `i` and of those it extends:
    /// (name, the declaration of the interface class declaring it), the first of each name.
    fn iface_consts(&self, i: u32, out: &mut Vec<(String, String)>) {
        let ci = &self.classes.list[i as usize];
        for n in Self::own_consts(ci.decl) {
            if !out.iter().any(|(m, _)| *m == n) {
                out.push((n, ci.decl.name.clone()));
            }
        }
        for &j in &ci.ifaces {
            self.iface_consts(j, out);
        }
    }

    /// A class that is not virtual overrides the pure constraints of its base classes with
    /// constraints of their names (IEEE 1800-2017 18.5.2).
    fn check_pure_constraints(&mut self, c: u32) -> R<()> {
        let decl = self.classes.list[c as usize].decl;
        if decl.abstract_ {
            return Ok(());
        }
        let mut done: HashSet<&str> = HashSet::new();
        let mut left: Vec<&str> = Vec::new();
        let mut x = Some(c);
        while let Some(k) = x {
            let d = self.classes.list[k as usize].decl;
            left.extend(d.pure_constraints.iter().map(|p| p.as_str()).filter(|p| !done.contains(p)));
            done.extend(d.constraints.iter().map(|k| k.name.as_str()));
            x = self.classes.list[k as usize].base;
        }
        left.sort();
        match left.first() {
            Some(k) => self.err(format!("class '{}' does not override pure constraint '{k}'", decl.name)),
            None => Ok(()),
        }
    }

    /// The rules of interface classes (IEEE 1800-2017 8.26) for class `c`, just declared:
    /// an interface class inherits a method name from one interface class only, unless it
    /// declares its own; a class implements each method of its interface classes (an
    /// abstract one may leave them to a derived class), with the prototype's signature.
    fn check_interfaces(&mut self, c: u32) -> R<()> {
        let ci = &self.classes.list[c as usize];
        if ci.ifaces.is_empty() {
            return Ok(());
        }
        let (decl, ifaces, cname) = (ci.decl, ci.ifaces.clone(), ci.name.clone());
        // a type, parameter or constant name two interface classes give differently needs a
        // declaration of the class's own (IEEE 1800-2017 8.26.6)
        if decl.interface {
            let own = Self::own_consts(decl);
            let mut seen: HashMap<String, (String, &str)> = HashMap::new();
            for (&i, (iname, _)) in ifaces.iter().zip(&decl.interfaces) {
                let mut v = Vec::new();
                self.iface_consts(i, &mut v);
                for (n, o) in v {
                    match seen.get(&n) {
                        Some((o2, from)) if *o2 != o && !own.contains(&n) => {
                            return self.err(format!("'{n}' of interface classes '{from}' and '{iname}' conflict; interface class '{}' must declare its own '{n}'", decl.name));
                        }
                        Some(_) => {}
                        None => {
                            seen.insert(n, (o, iname));
                        }
                    }
                }
            }
        }
        let mut all: Vec<(&'a SubroutineDecl, u32)> = Vec::new();
        for &i in &ifaces {
            let mut v = Vec::new();
            self.iface_methods(i, &mut v);
            for (f, owner) in v {
                if decl.interface && !decl.methods.iter().any(|g| g.name == f.name) {
                    if let Some(&(_, o2)) = all.iter().find(|(g, o)| g.name == f.name && *o != owner) {
                        let (a, b) = (&self.classes.list[o2 as usize].name, &self.classes.list[owner as usize].name);
                        return self.err(format!("interface class '{cname}' inherits method '{}' from both '{a}' and '{b}'; it must declare its own", f.name));
                    }
                }
                all.push((f, owner));
            }
        }
        if decl.interface {
            return Ok(());
        }
        for (proto, owner) in all {
            let iname = self.classes.list[owner as usize].name.clone();
            // the implementation: in the class or a base class (not a pure one)
            let mut x = Some(c);
            let mut found = None;
            while let Some(k) = x {
                let ki = &self.classes.list[k as usize];
                if let Some(f) = ki.decl.methods.iter().find(|f| f.name == proto.name) {
                    found = Some((f, k, ki.decl.pures.contains(&f.name)));
                    break;
                }
                x = ki.base;
            }
            match found {
                None | Some((_, _, true)) if !decl.abstract_ => {
                    return self.err(format!("class '{cname}' does not implement method '{}' of interface class '{iname}'", proto.name));
                }
                Some((f, k, _)) => {
                    let ks = self.classes.list[k as usize].scope;
                    let os = self.class_scope(owner);
                    if !self.same_signature(f, ks, proto, os)? {
                        return self.err(format!(
                            "method '{}' of class '{cname}' does not match its prototype in interface class '{iname}'",
                            f.name
                        ));
                    }
                }
                None => {}
            }
        }
        Ok(())
    }

    /// Two methods have the same kind, return type and arguments (directions and types).
    fn same_signature(&mut self, f: &SubroutineDecl, fs: usize, g: &SubroutineDecl, gs: usize) -> R<bool> {
        if f.is_task != g.is_task {
            return Ok(false);
        }
        match (&f.ret, &g.ret) {
            (None, None) => {}
            (Some(a), Some(b)) if self.types_match(a, fs, b, gs)? => {}
            _ => return Ok(false),
        }
        fn ports(h: &SubroutineDecl) -> Vec<&Decl> {
            h.decls.iter().filter(|d| d.dir.is_some()).flat_map(|d| std::iter::repeat_n(d, d.names.len())).collect()
        }
        let (pf, pg) = (ports(f), ports(g));
        if pf.len() != pg.len() {
            return Ok(false);
        }
        for (a, b) in pf.into_iter().zip(pg) {
            if a.dir != b.dir || !self.decl_types_match(a, fs, b, gs)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// `new(args)` for class `c`: the slot of the new object's handle.
    fn construct(&mut self, c: u32, args: &[Expr], sid: usize) -> R<u32> {
        self.ensure_declared(c)?;
        let ci = &self.classes.list[c as usize];
        if ci.decl.abstract_ {
            let what = if ci.decl.interface { "interface" } else { "virtual" };
            return self.err(format!("cannot create an object of {what} class '{}'", ci.name));
        }
        // (an embedded covergroup's object gets the enclosing object, IEEE 1800-2017 19.4)
        let with_owner;
        let args = if ci.decl.embedded {
            with_owner = std::iter::once(Expr::from(ExprKind::Ident("this".into()))).chain(args.iter().cloned()).collect::<Vec<_>>();
            &with_owner[..]
        } else {
            args
        };
        let h = self.tmp(64);
        self.emit(Instr::Obj { op: ObjOp::New, d: h, a: NONE, b: NONE, off: 0, w: c });
        self.run_ctor(c, h, args, sid)?;
        Ok(h)
    }

    /// The constructor of class `c` on the object at slot `h`.
    fn run_ctor(&mut self, c: u32, h: u32, args: &[Expr], sid: usize) -> R<()> {
        let ci = &self.classes.list[c as usize];
        match ci.decl.methods.iter().find(|f| f.name == "new") {
            Some(f) => {
                let scope = ci.scope;
                self.call_resolved(f, scope, "new", Some(h), args, sid)?;
            }
            None => {
                if !args.is_empty() {
                    return self.err(format!("class '{}' has no constructor with arguments", ci.name));
                }
                self.ctor_prologue(c, h, None, sid)?;
            }
        }
        Ok(())
    }

    /// What a constructor of class `c` does before its body: the base class's constructor
    /// (with `args` from `super.new(args)` in scope `sid`, else those of `extends B(args)`),
    /// then the property initializers.
    pub(crate) fn ctor_prologue(&mut self, c: u32, h: u32, args: Option<&[Expr]>, sid: usize) -> R<()> {
        let ci = &self.classes.list[c as usize];
        let (base, init_scope, init_this, decl) = (ci.base, ci.init_scope, ci.init_this, ci.decl);
        if let Some(b) = base {
            match (args, &decl.base_args) {
                (Some(a), _) => self.run_ctor(b, h, a, sid)?,
                (None, Some(a)) => self.run_ctor(b, h, a, init_scope)?,
                (None, None) => self.run_ctor(b, h, &[], sid)?,
            }
        }
        // (the initializers as written, or the member defaults of a struct type)
        let cscope = self.classes.list[c as usize].scope;
        let mut inits = Vec::new();
        for d in &decl.props {
            for n in &d.names {
                inits.push(self.init_of(d, n, cscope)?);
            }
        }
        if inits.iter().any(Option::is_some) {
            self.emit(Instr::Copy { d: self.sig(init_this).slot, s: h, w: 64 });
            let mut inits = inits.into_iter();
            for d in &decl.props {
                for n in &d.names {
                    if let Some(init) = &inits.next().flatten() {
                        let lhs: Expr = ExprKind::Member(Box::new(ExprKind::Ident("this".into()).into()), n.name.clone()).into();
                        // a fixed-size array property with an assignment pattern: element by
                        // element
                        if let ExprKind::Pattern(None, items) = &init.kind {
                            let p = self.prop(c, &n.name)?;
                            if !p.dims.is_empty() {
                                let dims: Vec<UnpackedDim> = p.dims.iter().zip(&p.desc).map(|(&(lo, k), &d)| (lo, k, d)).collect();
                                let mut pairs = Vec::new();
                                self.pattern_pairs(&lhs, &dims, items, init_scope, &mut pairs)?;
                                for (l, r) in &pairs {
                                    self.prop_assign(l, r, init_scope)?;
                                }
                                continue;
                            }
                        }
                        // (and with an unpacked array concatenation)
                        if matches!(init.kind, ExprKind::Concat(_)) && !self.prop(c, &n.name)?.dims.is_empty() {
                            if let Some(pairs) = self.array_pairs(&lhs, init, init_scope)? {
                                for (l, r) in &pairs {
                                    self.prop_assign(l, r, init_scope)?;
                                }
                                continue;
                            }
                        }
                        self.prop_assign(&lhs, init, init_scope)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// The body of constructor `f` starts with `super.new(..)`.
    pub(crate) fn calls_super_new(f: &SubroutineDecl) -> bool {
        let mut s = &f.body;
        loop {
            match s {
                Stmt::Block { stmts, fork: None, .. } if !stmts.is_empty() => s = &stmts[0],
                Stmt::MethodCall { obj: Expr { kind: ExprKind::Ident(o), .. }, name, .. } => return o == "super" && name == "new",
                _ => return false,
            }
        }
    }

    /// `v.m(args)` of an enum method of the enum value `v`: the expression it is. None if
    /// `v` is no enum value or `m` no enum method.
    pub(crate) fn enum_value_method(&mut self, v: &Expr, m: &str, args: &[Expr], sid: usize) -> R<Option<Expr>> {
        if !matches!(m, "first" | "last" | "num" | "next" | "prev" | "name") {
            return Ok(None);
        }
        // (not of a queue or array of enums: `next` & co. are its methods then)
        if self.dyn_arr_type(v, sid)?.is_some() || !matches!(self.type_of(v, sid), Ok(Type::Vec { .. })) {
            return Ok(None);
        }
        let Ok(crate::enums::EnumOf::Id(id)) = self.enum_of(v, sid) else { return Ok(None) };
        let e: Expr = ExprKind::MethodCall(Box::new(v.clone()), m.to_string(), args.to_vec()).into();
        self.enum_method_of(&e, Some(id), sid)
    }

    /// The random number generator methods every class has (IEEE 1800-2017 18.13.3-5):
    /// `obj.srandom(seed)`, `obj.get_randstate()`, `obj.set_randstate(state)`. None for
    /// another method.
    fn rng_method(&mut self, obj: &Expr, m: &str, args: &[Expr], sid: usize) -> R<Option<(Option<u32>, u32, bool)>> {
        let n = match m {
            "srandom" | "set_randstate" => 1,
            "get_randstate" => 0,
            _ => return Ok(None),
        };
        let args = if let [Expr { kind: ExprKind::EmptyArg, .. }] = args { &[][..] } else { args };
        if args.len() != n {
            return self.err(format!("'{m}' takes {n} argument{}", if n == 1 { "" } else { "s" }));
        }
        let h = self.handle_value(obj, sid)?;
        Ok(Some(match m {
            "srandom" => {
                let v = self.expr(&args[0], sid, 32, true)?;
                self.emit(Instr::Obj { op: ObjOp::Srandom, d: NONE, a: h, b: v, off: 0, w: 0 });
                (None, 0, false)
            }
            "set_randstate" => {
                let v = self.str_expr(&args[0], sid)?;
                self.emit(Instr::Obj { op: ObjOp::SetRandstate, d: NONE, a: h, b: v, off: 0, w: 0 });
                (None, 0, false)
            }
            _ => {
                let d = self.tmp(64);
                self.emit(Instr::Obj { op: ObjOp::GetRandstate, d, a: h, b: NONE, off: 0, w: 0 });
                (Some(d), 64, false)
            }
        }))
    }

    /// `obj.m(args)`: (result slot, width, signed).
    pub(crate) fn method_call(&mut self, obj: &Expr, m: &str, args: &[Expr], sid: usize) -> R<(Option<u32>, u32, bool)> {
        // (an array result is wanted by this call, not by calls in the handle's expression)
        let want = std::mem::take(&mut self.subr.want_array);
        if let Some(r) = self.mode_method(obj, m, args, sid)? {
            return Ok(r);
        }
        // a static property through a handle (`h.sp.m()`)
        if let Some((n, _)) = self.static_via_handle(obj, sid, true) {
            return self.method_call(&n, m, args, sid);
        }
        let is_super = matches!(&obj.kind, ExprKind::Ident(n) if n == "super");
        if is_super && m == "new" {
            // the base part of the object being constructed, then this class's initializers
            let Some(c) = self.class_of_scope(sid) else { return self.err("`super` outside a class") };
            let h = self.handle_value(obj, sid)?;
            self.ctor_prologue(c, h, Some(args), sid)?;
            return Ok((None, 0, false));
        }
        let Some(c) = self.handle_class(obj, sid)? else {
            // an enum method of an enum value (a property, a member)
            if let Some(x) = self.enum_value_method(obj, m, args, sid)? {
                if m == "name" {
                    return Ok((Some(self.str_expr(&x, sid)?), 64, false));
                }
                return self.self_expr(&x, sid).map(|(v, w, s)| (Some(v), w, s));
            }
            let width = Self::str_method_width(m).or(crate::types::STR_METHODS.contains(&m).then_some((64, false)));
            if let Some((w, s)) = width {
                if self.type_of(obj, sid)?.is_str() {
                    let d = self.str_method_call(obj, m, args, sid)?;
                    return Ok((Some(d), w, s));
                }
            }
            return self.err(format!("'.{m}()' of a value that is not an object"));
        };
        self.ensure_declared(c)?;
        let Some((f, owner)) = self.find_method(c, m) else {
            if let Some(r) = self.rng_method(obj, m, args, sid)? {
                return Ok(r);
            }
            return self.err(format!("class '{}' has no method '{m}'", self.classes.list[c as usize].name));
        };
        self.check_access(c, m, sid)?;
        if m == "new" {
            return self.err("`new` is called only through `super.new`");
        }
        // a static method needs no object (8.10)
        if self.classes.list[owner as usize].decl.statics.iter().any(|s| s == m) {
            let scope = self.class_scope(owner);
            self.subr.want_array = want;
            return self.call_resolved(f, scope, m, None, args, sid);
        }
        let h = self.handle_value(obj, sid)?;
        // (a task may wait: the handle must survive other processes' temporaries)
        let h = if f.is_task {
            let p = self.ptmp(64);
            self.emit(Instr::Copy { d: p, s: h, w: 64 });
            p
        } else {
            h
        };
        let scope = self.class_scope(owner);
        if is_super || !self.is_virtual(owner, m) {
            self.subr.want_array = want;
            return self.call_resolved(f, scope, m, Some(h), args, sid);
        }
        self.subr.want_array = want;
        self.virtual_call(c, (f, owner), m, h, args, sid)
    }

    /// Whether method `m` called through `obj` has an unpacked array result.
    pub(crate) fn method_ret_array(&mut self, obj: &Expr, m: &str, sid: usize) -> R<bool> {
        let Some(c) = self.handle_class(obj, sid)? else { return Ok(false) };
        self.ensure_declared(c)?;
        let Some((f, owner)) = self.find_method(c, m) else { return Ok(false) };
        let scope = self.class_scope(owner);
        Ok(self.ret_array(f, scope))
    }

    /// A hidden variable of the unpacked array result type of `f` (declared in `def_scope`):
    /// where the implementations of a virtual call leave their result.
    pub(crate) fn result_array_var(&mut self, f: &'a SubroutineDecl, def_scope: usize) -> R<u32> {
        self.subr.auto_count += 1;
        let path = format!("{}.{}$res{}", self.scopes[def_scope].name, f.name, self.subr.auto_count);
        let file = self.file.clone();
        let fs = self.new_scope(path, Some(def_scope), file);
        let names = vec![Declarator { name: "r".into(), dims: vec![], heap: None, inner: vec![], init: None, line: self.line }];
        let items: &'a [Item] = Box::leak(vec![Item::Decl(Decl::var(f.ret.clone().unwrap(), names, false, self.line))].into_boxed_slice());
        self.declarations(items, fs, false, &HashMap::new(), None)?;
        match self.scopes[fs].syms.get("r") {
            Some(&Sym::Sig(s)) => Ok(s),
            _ => self.err(format!("method '{}': this array result type is not supported", f.name)),
        }
    }

    /// The class of the method (or property initializer) compiled in scope `sid`, when
    /// `name` is a property (`prop`) or a method of the class (or of a base class) that no
    /// local name hides there: reached through `this` (IEEE 1800-2017 8.11).
    fn this_class_member(&self, name: &str, prop: bool, mut sid: usize) -> Option<u32> {
        if self.classes.list.is_empty() || name.contains('.') {
            return None;
        }
        let start = sid;
        // (the scopes inside the class's first: a local of that name hides the member; a
        // call names a subroutine, not a function's result variable)
        loop {
            let sc = &self.scopes[sid];
            if let Some(m) = &sc.members {
                if !m.contains(name) {
                    return None;
                }
                break;
            }
            let local = if prop { sc.syms.contains_key(name) || sc.name_imports.contains_key(name) } else { sc.funcs.contains_key(name) };
            if local {
                return None;
            }
            sid = sc.parent?;
        }
        let c = *self.classes.of_scope.get(&sid)?;
        self.lookup("this", start)?;
        let found = if prop { self.classes.list[c as usize].props.iter().any(|p| p.name == name) } else { self.find_method(c, name).is_some() };
        found.then_some(c)
    }

    /// Static method `name` of the class whose scope `sid` is in (the initializer of a
    /// static property of a parameterized class, declared in the class's scope): the method
    /// and the scope it is compiled in.
    pub(crate) fn class_static_method(&self, name: &str, sid: usize) -> Option<(&'a SubroutineDecl, usize)> {
        if name.contains('.') {
            return None;
        }
        let c = self.class_of_scope(sid)?;
        let (f, owner) = self.find_method(c, name)?;
        let o = &self.classes.list[owner as usize];
        // (the class may be being declared: its scope is the one `sid` is in)
        let scope = if owner == c { self.enclosing_class_scope(sid)?.0 } else { o.scope };
        o.decl.statics.iter().any(|s| s == name).then_some((f, scope))
    }

    /// `p` as `this.p` (`this_class_member`).
    pub(crate) fn this_member(&self, e: &Expr, sid: usize) -> Option<Expr> {
        let ExprKind::Ident(n) = &e.kind else { return None };
        self.this_class_member(n, true, sid)?;
        Some(ExprKind::Member(Box::new(ExprKind::Ident("this".into()).into()), n.clone()).into())
    }

    /// A dotted name `a.b.c.m` whose prefix `a.b.c` is a class handle in another scope (the
    /// front end knows only its own scope's handles): (the handle, `m`). Also `m` a method
    /// of the class through `this` (`this_class_member`).
    pub(crate) fn hier_handle(&self, name: &str, sid: usize) -> Option<(Expr, String)> {
        if self.classes.list.is_empty() {
            return None;
        }
        if self.lookup_func(name, sid).is_none() && self.this_class_member(name, false, sid).is_some() {
            return Some((ExprKind::Ident("this".into()).into(), name.to_string()));
        }
        let (base, m) = name.rsplit_once('.')?;
        let parts: Vec<String> = base.split('.').map(String::from).collect();
        // `h.m`: a handle of a type given by a type parameter (the lowering did not know it
        // is one)
        if parts.len() == 1 {
            return match self.lookup(&parts[0], sid)? {
                Sym::Sig(s) if matches!(self.sig_type(s), Type::Class(_)) => Some((ExprKind::Ident(parts[0].clone()).into(), m.to_string())),
                _ => None,
            };
        }
        match self.lookup_hier(&parts, sid)? {
            Sym::Sig(s) if matches!(self.sig_type(s), Type::Class(_)) => Some((ExprKind::Hier(parts).into(), m.to_string())),
            _ => None,
        }
    }

    /// `hier_member` of the name a select starts with (`h.q[i]`, `h.v[3:0]`): the select of
    /// the member. None if `e` is not one.
    pub(crate) fn hier_select_member(&self, e: &Expr, sid: usize) -> Option<Expr> {
        let b = |x: &Expr| Box::new(x.clone());
        Some(match &e.kind {
            ExprKind::Index(a, i) => ExprKind::Index(Box::new(self.hier_select_member(a, sid).or_else(|| self.hier_member(a, sid))?), b(i)),
            ExprKind::Range(a, l, r) => ExprKind::Range(Box::new(self.hier_select_member(a, sid).or_else(|| self.hier_member(a, sid))?), b(l), b(r)),
            ExprKind::IndexedRange(a, l, r, up) => {
                ExprKind::IndexedRange(Box::new(self.hier_select_member(a, sid).or_else(|| self.hier_member(a, sid))?), b(l), b(r), *up)
            }
            _ => return None,
        }
        .into())
    }

    /// `inst.obj.p`, `inst.s.f.g` (a hierarchical name that resolves to nothing else) as
    /// member selects of its longest prefix that is a class handle or a struct variable.
    pub(crate) fn hier_member(&self, e: &Expr, sid: usize) -> Option<Expr> {
        let ExprKind::Hier(p) = &e.kind else { return None };
        if self.lookup_hier(p, sid).is_some() {
            return None;
        }
        // (k = 1: a name of this scope that the lowering did not know, e.g. a foreach
        // variable of a struct key type)
        let look = |prefix: &[String]| if prefix.len() == 1 { self.lookup(&prefix[0], sid) } else { self.lookup_hier(prefix, sid) };
        for k in (1..p.len()).rev() {
            // (an element of an array variable: `inst.v[i].m`, the index in the segment)
            let mut prefix = p[..k].to_vec();
            let mut index = None;
            let sym = match look(&prefix) {
                None => {
                    let last = prefix.last_mut().unwrap();
                    let Some(i) = last.find('[').filter(|_| last.ends_with(']')) else { continue };
                    let ix = &last[i + 1..last.len() - 1];
                    index = Some(match ix.strip_prefix('@') {
                        Some(n) => ferrooxide_front::lower::hier_index_expr(n.parse().ok()?)?,
                        None => ExprKind::Num(ferrooxide_front::ast::dec(ix.parse().ok()?)).into(),
                    });
                    last.truncate(i);
                    match look(&prefix) {
                        Some(s) => s,
                        None => continue,
                    }
                }
                Some(s) => s,
            };
            match sym {
                sym if self.sym_has_members(&sym, &prefix, sid) => {
                    let mut x: Expr = if k == 1 { ExprKind::Ident(prefix.remove(0)) } else { ExprKind::Hier(prefix) }.into();
                    if let Some(i) = index {
                        x = ExprKind::Index(Box::new(x), Box::new(i)).into();
                    }
                    let x = crate::names::member_chain(x, &p[k..])?;
                    return Some(x);
                }
                _ => return None,
            }
        }
        None
    }

    /// Static method `m` of the class named `cn` (or of a base class): (method, the class
    /// declaring it).
    fn static_method(&self, cn: &str, m: &str, sid: usize) -> R<(&'a SubroutineDecl, u32)> {
        let c = self.named_class(cn, sid)?;
        let Some((f, owner)) = self.find_method(c, m) else {
            return self.err(format!("class '{cn}' has no method '{m}'"));
        };
        if !self.classes.list[owner as usize].decl.statics.iter().any(|s| s == m) {
            return self.err(format!("'{cn}::{m}' is not a static method (it needs an object)"));
        }
        Ok((f, owner))
    }

    /// `C::m(args)`: a call of a static method, without an object.
    pub(crate) fn static_call(&mut self, cn: &ClassRef, m: &str, args: &[Expr], sid: usize) -> R<(Option<u32>, u32, bool)> {
        let cn = &self.class_ref(cn, sid)?;
        let c = self.named_class(cn, sid)?;
        self.ensure_declared(c)?;
        let (f, owner) = self.static_method(cn, m, sid)?;
        let scope = self.class_scope(owner);
        self.call_resolved(f, scope, m, None, args, sid)
    }

    /// Method `m` of class `c` is virtual: declared so there or in a base class.
    fn is_virtual(&self, c: u32, m: &str) -> bool {
        let ci = &self.classes.list[c as usize];
        ci.decl.virtuals.iter().any(|v| v == m) || ci.base.is_some_and(|b| self.is_virtual(b, m)) || ci.ifaces.iter().any(|&i| self.is_virtual(i, m))
    }

    /// A call of virtual method `m` through a handle of class `c`: the implementation of the
    /// object's class, chosen at run time among those of `c` and the classes derived from it.
    fn virtual_call(
        &mut self,
        c: u32,
        dflt: (&'a SubroutineDecl, u32),
        m: &str,
        h: u32,
        args: &[Expr],
        sid: usize,
    ) -> R<(Option<u32>, u32, bool)> {
        // (an array result is wanted: `Subr::want_array`, for each implementation's call)
        let want = std::mem::take(&mut self.subr.want_array);
        // the classes derived from c by the implementation they use
        let mut impls: Vec<(u32, Vec<u32>)> = Vec::new();
        for d in 0..self.classes.list.len() as u32 {
            // (no objects of an interface class)
            if d == c || !self.derives(d, c) || self.classes.list[d as usize].decl.interface {
                continue;
            }
            // (no objects of a parameterized class that is not used, 8.25: checked again at
            // the end, `check_skipped_classes`)
            if !self.classes.list[d as usize].decl.params.is_empty() && !self.class_used(d) {
                self.classes.skipped.borrow_mut().insert(d);
                continue;
            }
            let (_, owner) = self.find_method(d, m).unwrap();
            if owner == dflt.1 {
                continue;
            }
            match impls.iter_mut().find(|x| x.0 == owner) {
                Some(x) => x.1.push(d),
                None => impls.push((owner, vec![d])),
            }
        }
        if impls.is_empty() {
            let scope = self.class_scope(dflt.1);
            self.subr.want_array = want;
            return self.call_resolved(dflt.0, scope, m, Some(h), args, sid);
        }
        // an unpacked array result: each implementation's copied into one variable
        let dscope = self.class_scope(dflt.1);
        let arr = match want && self.ret_array(dflt.0, dscope) {
            true => Some(self.result_array_var(dflt.0, dscope)?),
            false => None,
        };
        let cls = self.tmp(32);
        self.emit(Instr::Obj { op: ObjOp::Class, d: cls, a: h, b: NONE, off: 0, w: 0 });
        let ret_t = if dflt.0.ret.is_none() || arr.is_some() {
            None
        } else {
            Some(self.func_ret_type(dflt.0, self.class_scope(dflt.1))?)
        };
        let res = ret_t.map(|t| (self.tmp(t.width()), t));
        let mut ends = Vec::new();
        let result = |me: &mut Self, r: (Option<u32>, u32, bool)| -> R<()> {
            if let (Some(d), Some(s)) = (arr, me.subr.last_ret) {
                return me.copy_array(d, s, sid);
            }
            if let (Some((d, t)), Some(s)) = (res, r.0) {
                me.emit(Instr::Copy { d, s, w: t.width() });
            }
            Ok(())
        };
        for (owner, ids) in impls {
            let mut any = NONE;
            for id in ids {
                let k = self.const_slot(&Const::from_i64(id as i64, 32, false));
                let e = self.tmp(1);
                self.emit(Instr::Cmp { op: rt::CmpOp::Eq, d: e, a: cls, b: k, w: 32 });
                any = if any == NONE {
                    e
                } else {
                    let o = self.tmp(1);
                    self.emit(Instr::Bin { op: rt::BinOp::Or, d: o, a: any, b: e, w: 1 });
                    o
                };
            }
            let skip = self.emit(Instr::Jz { c: any, w: 1, to: 0 });
            let (f, _) = self.find_method(owner, m).unwrap();
            let scope = self.class_scope(owner);
            self.subr.want_array = want;
            let r = self.call_resolved(f, scope, m, Some(h), args, sid)?;
            result(self, r)?;
            ends.push(self.emit(Instr::Jmp { to: 0 }));
            let here = self.here();
            self.patch(skip, here);
        }
        self.subr.want_array = want;
        let r = self.call_resolved(dflt.0, dscope, m, Some(h), args, sid)?;
        result(self, r)?;
        let end = self.here();
        for j in ends {
            self.patch(j, end);
        }
        if let Some(d) = arr {
            self.subr.last_ret = Some(d);
            let i = self.sig(d);
            return Ok((Some(i.slot), i.width, i.signed));
        }
        Ok(match res {
            Some((d, t)) => (Some(d), t.width(), t.signed()),
            None => (None, 0, false),
        })
    }

    /// `lhs = rhs` where lhs is a property (`obj.p`); false if it is not one.
    pub(crate) fn prop_assign(&mut self, lhs: &Expr, rhs: &Expr, sid: usize) -> R<bool> {
        self.prop_store(lhs, PropRhs::Expr(rhs), sid)
    }

    /// The value of `rhs` for a property of type `t`.
    fn prop_rhs(&mut self, rhs: PropRhs, t: Type, layout: Option<&crate::types::Packed>, sid: usize) -> R<u32> {
        match (rhs, t) {
            (PropRhs::Expr(e), Type::Class(pc)) => self.handle_for(e, pc, sid),
            (PropRhs::Expr(e), t) => self.value_for(e, sid, t.width(), t, layout),
            (PropRhs::Slot(v, w), Type::Vec { w: tw, .. }) => Ok(self.resize(v, w, tw, false)),
            (PropRhs::Slot(v, _), _) => Ok(v),
        }
    }

    /// `lhs = rhs` where lhs is a property (`obj.p`); false if it is not one.
    pub(crate) fn prop_store(&mut self, lhs: &Expr, rhs: PropRhs, sid: usize) -> R<bool> {
        // `inst.obj.p = v`
        if let Some(m) = self.hier_member(lhs, sid) {
            return self.prop_store(&m, rhs, sid);
        }
        // an element of an array property
        if let Some((b, p, idx)) = self.prop_elem(lhs, sid)? {
            let v = self.prop_rhs(rhs, p.ty, None, sid)?;
            let h = self.handle_value(b, sid)?;
            let ix = self.prop_index(&p, &idx, sid)?;
            self.emit(Instr::Obj { op: ObjOp::SetAt(p.count()), d: ix, a: h, b: v, off: p.off, w: p.ty.width() });
            return Ok(true);
        }
        // a member (or a part of one) of a struct property
        if self.sigs.has_structs {
            if let Some((prop, off, w, walk)) = self.prop_part(lhs, sid)? {
                let t = match walk.leaf {
                    crate::types::Leaf::Real => Type::Real,
                    crate::types::Leaf::Str => Type::Str,
                    crate::types::Leaf::Bits => Type::vec(w as u32, walk.ty.as_ref().is_some_and(|t| t.signed)),
                };
                let mut v = self.prop_rhs(rhs, t, walk.ty.as_ref(), sid)?;
                // (a 2-state member of a 4-state struct: x and z bits become 0)
                if walk.leaf == crate::types::Leaf::Bits && walk.ty.as_ref().is_some_and(|t| t.two_state && t.class.is_none()) {
                    let d = self.tmp(w as u32);
                    self.emit(Instr::Un { op: rt::UnOp::To2, d, s: v, w: w as u32 });
                    v = d;
                }
                // (of an element of a fixed-size array property: into the element)
                if let Some((b, p, idx)) = self.prop_elem(&prop, sid)? {
                    let h = self.handle_value(b, sid)?;
                    let ix = self.prop_index(&p, &idx, sid)?;
                    let ew = p.ty.width();
                    let el = self.tmp(ew);
                    self.emit(Instr::Obj { op: ObjOp::GetAt(p.count()), d: el, a: h, b: ix, off: p.off, w: ew });
                    self.emit(Instr::Insert { d: el, dw: ew, s: v, sw: w as u32, off: off as u32 });
                    self.emit(Instr::Obj { op: ObjOp::SetAt(p.count()), d: ix, a: h, b: el, off: p.off, w: ew });
                    return Ok(true);
                }
                let ExprKind::Member(b, m) = &prop.kind else { unreachable!() };
                let c = self.handle_class(b, sid)?.unwrap();
                self.check_access(c, m, sid)?;
                let p = self.scalar_prop(c, m)?;
                let h = self.handle_value(b, sid)?;
                self.emit(Instr::Obj { op: ObjOp::Set, d: NONE, a: h, b: v, off: p.off + off as u32, w: w as u32 });
                return Ok(true);
            }
        }
        let ExprKind::Member(b, m) = &lhs.kind else { return Ok(false) };
        let Some(c) = self.handle_class(b, sid)? else { return Ok(false) };
        self.check_access(c, m, sid)?;
        let p = self.scalar_prop(c, m)?;
        let v = self.prop_rhs(rhs, p.ty, p.layout.as_deref(), sid)?;
        let h = self.handle_value(b, sid)?;
        self.emit(Instr::Obj { op: ObjOp::Set, d: NONE, a: h, b: v, off: p.off, w: p.ty.width() });
        Ok(true)
    }

    /// The assignment target `e` contains a property (`obj.p[3:0]`, ...), which is not
    /// supported as a part.
    pub(crate) fn has_prop(&mut self, e: &Expr, sid: usize) -> R<bool> {
        if let Some(m) = self.hier_member(e, sid) {
            return self.has_prop(&m, sid);
        }
        Ok(match &e.kind {
            ExprKind::Member(b, _) => self.handle_class(b, sid)?.is_some() || self.has_prop(b, sid)?,
            ExprKind::Index(a, _) | ExprKind::Range(a, ..) | ExprKind::IndexedRange(a, ..) => self.has_prop(a, sid)?,
            ExprKind::Concat(v) => {
                for x in v {
                    if self.has_prop(x, sid)? {
                        return Ok(true);
                    }
                }
                false
            }
            _ => false,
        })
    }
}

/// The value assigned to a property: an expression, or a computed value (slot, width) such
/// as an output argument's.
#[derive(Clone, Copy)]
pub(crate) enum PropRhs<'e> {
    /// an expression
    Expr(&'e Expr),
    /// a computed value: (slot, width)
    Slot(u32, u32),
}

impl<'a> Compiler<'a> {
}
