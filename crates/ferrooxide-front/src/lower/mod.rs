//! Lowering: the syntax tree (`crate::syntax::tree`) to the AST the compiler reads
//! (`crate::ast`), walking the tree in source order. It desugars and resolves no names:
//! names, types, scoped names, imports and exports stay as written (the compiler gives
//! them their meaning); it expands case-inside, unique/priority, `iff`, `++`, time
//! literals, hierarchical-name segments and unnamed instances, merges out-of-class bodies
//! into their classes, and lists what the compiler needs in order (the specializations
//! a scope names, the names a package uses, the names a module uses before declaring
//! them). Its tables hold only what source order decides: the kinds of type names
//! (forward typedefs), the classes and packages declared so far. What has nothing behind
//! it fails with "... is not supported" at its line.

mod assert;
mod checker;
mod class;
mod constraint;
mod cover;
mod expr;
mod items;
mod matches;
mod randseq;
mod stmt;
mod types;

use crate::ast::*;
pub use types::{minus_one, tag_bits, Package};
use crate::syntax::kw::Kw;
use crate::syntax::tree as t;
use crate::{Error, Options, Result};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The state of the lowering of one compilation unit.
pub(crate) struct Lower {
    /// the preprocessed file being lowered
    file: String,
    /// the `timescale in effect
    timescale: Option<(i32, i32)>,
    /// the `default_nettype in effect (None: wire)
    default_nettype: Option<String>,
    /// the `unconnected_drive in effect: pull1 (true) / pull0 (false)
    unconnected_drive: Option<bool>,
    /// counter for names of unnamed instances (per file)
    unnamed: u32,
    /// the kinds of the type names in scope (forward typedefs; file scope and packages carry
    /// over to the next file)
    types: HashMap<String, Rc<types::TypeName>>,
    /// the variables declared in the current module (names that are keywords elsewhere:
    /// `new`, `string`)
    vars: HashSet<String>,
    /// the declaration being lowered declares variables (`declare_var`)
    decl_var: bool,
    /// the specializations named in the module, package or class being lowered
    /// (`Item::SpecUse`)
    pub(crate) specs: Vec<SpecUse>,
    /// the typedefs of the blocks and subroutines being lowered (`SpecUse::typedefs`)
    pub(crate) local_typedefs: Vec<Rc<Typedef>>,
    /// a counter for names the lowering makes
    pub(crate) spec_count: usize,
    /// typedefs lowered ahead of their place for a forward declaration (node addresses)
    early: HashSet<usize>,
    /// the typedefs `typedef` lowered, for its caller to put in the scope's items
    new_typedefs: Vec<Rc<Typedef>>,
    /// the `bind` directives (IEEE 1800-2017 23.11): (target module, its instance, the
    /// file and location of the directive), added to the modules when all files are lowered
    binds: Vec<(String, Item, String, t::Loc)>,
    /// the checkers of all files, by name (`checker.rs`)
    checkers: HashMap<String, Rc<t::ModuleDecl>>,
    /// the `let` declarations of the packages, by package (their bodies with the package's
    /// names qualified)
    pub(crate) pkg_lets: HashMap<String, HashMap<String, Rc<t::LetDecl>>>,
    /// the `let` declarations at file scope
    pub(crate) unit_lets: HashMap<String, Rc<t::LetDecl>>,
    /// lets imported by name (`import p::f;`): (package, name, at file scope); the compiler
    /// does not see these imports
    pub(crate) let_imports: Vec<(String, String, bool)>,
    /// parameters and typedefs at file scope (in the `$unit` module)
    unit_items: Vec<Item>,
    /// variables, functions and tasks at file scope (in the `$unit` module) and the types
    unit_vars: Vec<Item>,
    /// the names the file-scope variable declarations declared (variables of every module)
    unit_var_types: HashSet<String>,
    /// the imports at file scope
    unit_pkgs: Vec<Import>,
    /// the name of the `$unit` module
    unit_name: String,
    /// `timeunit` / `timeprecision` at file scope and in the current module
    file_tu: (Option<i32>, Option<i32>),
    /// the time unit and precision where nothing in the source gives them (`--timescale`)
    default_tu: (i32, i32),
    /// (see `file_tu`)
    local_tu: (Option<i32>, Option<i32>),
    /// modules made for packages (added after the file's modules)
    pkg_modules: Vec<Module>,
    /// names that are keywords of the active keyword set, until the next module ends
    kw_names: Vec<(String, Loc)>,
    /// the `begin_keywords versions in effect (innermost last; none: IEEE 1800-2017)
    keywords: Vec<String>,
    /// the packages lowered so far
    packages: HashMap<String, Rc<Package>>,
    /// the imports of the current module (or package)
    mod_pkgs: Vec<Import>,
    /// lowering a package: its imports, exports and the names it refers to
    pkg_ctx: Option<PkgCtx>,
    /// the modport names the interface being lowered declares
    modports: Vec<String>,
    /// lowering a function or task body
    in_subroutine: bool,
    /// lowering a function body
    in_function: bool,
    /// in a `module automatic` / `package automatic`: subroutines are automatic by default
    default_automatic: bool,
    /// lowering the items of a program
    in_program: bool,
    /// the module being lowered has a parameter port list: its own parameters are local
    body_params_local: bool,
    /// the classes declared so far in the scopes being lowered
    classes: HashSet<String>,
    /// out-of-class bodies (`function C::f ... endfunction`) of the class being lowered, by
    /// method name, and the bodies merged into their prototypes (name, line)
    extern_bodies: HashMap<String, t::Subroutine>,
    /// the bodies of the constraint prototypes of the class being lowered
    extern_cbodies: HashMap<String, t::ConstraintDecl>,
    /// the out-of-class bodies merged so far: (`C::name`, location)
    extern_done: HashSet<(String, t::Loc)>,
    /// the classes of embedded covergroups (see `cover.rs`)
    cover_embedded: HashSet<String>,
    /// the wildcard imports of the module being lowered and the names used through them
    wild: WildCheck,
    /// the genvars declared in the module, and those of the generate loops being lowered
    genvars: (HashSet<String>, Vec<String>),
    /// in a generate region or block (no generate region may start there)
    in_generate: usize,
    /// the iterator names of the array method `with` expressions being lowered
    iters: Vec<String>,
    /// the assertion context of the module (named sequences and properties, clocking)
    sva: assert::Sva,
}

/// IEEE 1800-2017 26.3: a name a module uses through a wildcard import must come from one
/// package only, and the module may not declare it after the use; the names the compiler
/// checks for this.
#[derive(Default)]
pub(crate) struct WildCheck {
    /// checking a module's items (not a package, the file scope or a nested module)
    on: bool,
    /// the module has wildcard imports
    any: bool,
    /// the module's own names declared so far
    declared: HashSet<String>,
    /// names used before the module declared them, and their first uses
    used: HashSet<String>,
    /// (see `used`)
    uses: Vec<(String, Loc)>,
    /// names declared by the blocks and subroutines being lowered
    pub(crate) locals: Vec<String>,
    /// in a generate block or a class (their names are not the module's)
    pub(crate) skip: usize,
}

/// While lowering a package: what its `export` items need.
#[derive(Default)]
struct PkgCtx {
    /// the package's name
    name: String,
    /// names the package refers to
    refs: HashSet<String>,
    /// its `export` items
    exports: Vec<Import>,
}

/// Lower the parsed files (one compilation unit unless `separate_units`).
pub fn lower_files(files: &[t::SourceFile], opts: &Options) -> Result<Vec<Module>> {
    let mut l = Lower::new();
    l.default_tu = opts.timescale.unwrap_or(DEFAULT_TIMESCALE);
    l.collect_checkers(files);
    let mut modules = Vec::new();
    // the built-in package `std`, imported (`import std::*`) into every compilation unit
    let (std, files) = match files.split_first() {
        Some((f, rest)) if f.name == crate::syntax::STD_FILE => (Some(f), rest),
        _ => (None, files),
    };
    if let Some(f) = std {
        l.file = f.name.clone();
        modules.extend(l.source(&f.items)?);
    }
    let import_std = |l: &mut Lower| -> Result<()> {
        if std.is_some() {
            l.import(&[t::Import { package: "std".into(), name: None, loc: t::Loc { line: 1, ..t::Loc::NONE } }], true)?;
        }
        Ok(())
    };
    import_std(&mut l)?;
    for (k, f) in files.iter().enumerate() {
        if opts.separate_units && k > 0 {
            modules.extend(l.unit_module());
            l.timescale = None;
            l.default_nettype = None;
            l.unconnected_drive = None;
            l.types = HashMap::new();
            l.unit_vars.clear();
            l.unit_pkgs.clear();
            l.unit_items.clear();
            l.unit_lets.clear();
            l.let_imports.clear();
            l.unit_var_types = HashSet::new();
            l.file_tu = (None, None);
            l.unit_name = format!("$unit#{k}");
            import_std(&mut l)?;
        }
        l.file = f.name.clone();
        l.unnamed = 0;
        l.kw_names.clear();
        l.mod_pkgs.clear();
        l.local_tu = (None, None);
        modules.extend(l.source(&f.items)?);
    }
    modules.extend(l.unit_module());
    // `bind m inst (...)`: an instance in each instance of module m
    for (target, inst, file, loc) in std::mem::take(&mut l.binds) {
        let mut found = false;
        for m in modules.iter_mut().filter(|m| m.name == target && m.udp.is_none()) {
            m.items.push(inst.clone());
            found = true;
        }
        if !found {
            return Err(Error::at(format!("bind target '{target}' is not a module or interface (a bind into one instance is not supported)"), loc, &file));
        }
    }
    Ok(modules)
}

impl Lower {
    /// A lowering with nothing declared.
    fn new() -> Lower {
        Lower {
            file: String::new(),
            timescale: None,
            default_nettype: None,
            unconnected_drive: None,
            unnamed: 0,
            types: HashMap::new(),
            vars: HashSet::new(),
            decl_var: false,
            specs: Vec::new(),
            local_typedefs: Vec::new(),
            spec_count: 0,
            early: HashSet::new(),
            new_typedefs: Vec::new(),
            binds: Vec::new(),
            checkers: HashMap::new(),
            pkg_lets: HashMap::new(),
            unit_lets: HashMap::new(),
            let_imports: Vec::new(),
            unit_items: Vec::new(),
            unit_vars: Vec::new(),
            unit_var_types: HashSet::new(),
            unit_pkgs: Vec::new(),
            unit_name: "$unit".into(),
            file_tu: (None, None),
            default_tu: DEFAULT_TIMESCALE,
            local_tu: (None, None),
            pkg_modules: Vec::new(),
            kw_names: Vec::new(),
            keywords: Vec::new(),
            packages: HashMap::new(),
            mod_pkgs: Vec::new(),
            pkg_ctx: None,
            modports: Vec::new(),
            in_subroutine: false,
            in_function: false,
            default_automatic: false,
            in_program: false,
            body_params_local: false,
            classes: HashSet::new(),
            extern_bodies: HashMap::new(),
            extern_cbodies: HashMap::new(),
            extern_done: HashSet::new(),
            cover_embedded: HashSet::new(),
            wild: WildCheck::default(),
            genvars: Default::default(),
            in_generate: 0,
            iters: Vec::new(),
            sva: assert::Sva::default(),
        }
    }

    /// An error at `loc`.
    pub(crate) fn err<X>(&self, loc: t::Loc, msg: impl Into<String>) -> Result<X> {
        Err(Error::at(msg, loc, &self.file))
    }

    /// "`what` is not supported" at `loc`.
    pub(crate) fn unsupported<X>(&self, loc: t::Loc, what: &str) -> Result<X> {
        self.err(loc, format!("{what} is not supported"))
    }

    /// A name read from the source: keywords used as names are noted (an error in
    /// SystemVerilog, the lint check in Verilog-2005).
    pub(crate) fn name(&mut self, n: &str, loc: t::Loc) -> String {
        self.note_ref(n);
        if Kw::lookup(n).is_some_and(|k| self.reserved(k)) {
            self.kw_names.push((n.to_string(), loc));
        }
        n.to_string()
    }

    /// Whether `k` is a keyword of the keyword set in effect (IEEE 1800-2017 22.14).
    pub(crate) fn reserved(&self, k: Kw) -> bool {
        let Some(v) = self.keywords.last().map(String::as_str).filter(|v| v.starts_with("1364")) else { return true };
        let s = k.as_str();
        // added by 1364-2001: the configuration keywords and a few others; by 1364-2005: uwire
        const CONFIG: &[&str] = &["cell", "config", "design", "endconfig", "incdir", "include", "instance", "liblist", "library", "use"];
        const V2001: &[&str] = &["noshowcancelled", "pulsestyle_ondetect", "pulsestyle_onevent", "showcancelled"];
        !(k.is_sv()
            || (s == "uwire" && v != "1364-2005")
            || (CONFIG.contains(&s) && matches!(v, "1364-1995" | "1364-2001-noconfig"))
            || (V2001.contains(&s) && v == "1364-1995"))
    }

    /// Apply a compiler directive.
    fn directive(&mut self, d: &t::Directive) {
        match d {
            t::Directive::Timescale(u, p) => self.timescale = Some((*u, *p)),
            t::Directive::DefaultNettype(n) => self.default_nettype = if n == "wire" { None } else { Some(n.clone()) },
            t::Directive::UnconnectedDrive(d) => self.unconnected_drive = *d,
            t::Directive::Keywords(Some(v)) => self.keywords.push(v.clone()),
            t::Directive::Keywords(None) => _ = self.keywords.pop(),
            t::Directive::ResetAll => {
                self.timescale = Some(self.default_tu);
                self.default_nettype = None;
                self.unconnected_drive = None;
            }
        }
    }

    // ---------------------------------------------------------------- source

    /// Lower the descriptions of a source file: its modules (packages and the file scope come
    /// later).
    fn source(&mut self, descs: &[t::Description]) -> Result<Vec<Module>> {
        let mut mods = Vec::new();
        // file-scope items, for forward typedefs (the rest of the file scope)
        let file_items: Vec<&t::Item> = descs.iter().filter_map(|d| if let t::Description::Item(i) = d { Some(i) } else { None }).collect();
        let mut nitem = 0;
        for d in descs {
            match d {
                t::Description::Directive(d, _) => self.directive(d),
                t::Description::Module(m) => match m.kind {
                    _ if m.extern_ => return self.unsupported(m.loc, "an extern module declaration"),
                    t::ModuleKind::Module | t::ModuleKind::Macromodule | t::ModuleKind::Interface | t::ModuleKind::Program => {
                        mods.push(self.module(m, false)?)
                    }
                    // (expanded where instantiated, `checker.rs`)
                    t::ModuleKind::Checker => {}
                },
                t::Description::Udp(u) => mods.push(self.primitive(u)?),
                t::Description::Package(p) => self.package(p)?,
                t::Description::Config(c) => return self.unsupported(c.loc, "a configuration"),
                t::Description::Item(it) => {
                    nitem += 1;
                    let rest: Vec<&t::Item> = file_items[nitem..].to_vec();
                    self.unit_item(it, &rest)?;
                }
            }
        }
        mods.append(&mut self.pkg_modules);
        Ok(mods)
    }

    /// An item at file scope ($unit).
    fn unit_item(&mut self, it: &t::Item, rest: &[&t::Item]) -> Result<()> {
        match it {
            t::Item::Import(v, _) => self.import(v, true),
            // (see `module_item`)
            // (attributes at file scope name nothing that could make them invalid)
            t::Item::Empty(_) | t::Item::Attributes(..) => Ok(()),
            t::Item::Directive(d, _) => {
                self.directive(d);
                Ok(())
            }
            t::Item::Timeunits { unit, precision, loc } => {
                let (u, p) = self.timeunits(*unit, *precision, *loc)?;
                // (after a `timescale they are ignored, as in the reference)
                if self.timescale.is_none() {
                    self.file_tu = (u.or(self.file_tu.0), p.or(self.file_tu.1));
                }
                Ok(())
            }
            t::Item::Typedef(_) | t::Item::Subroutine(_) | t::Item::Dpi(_) => self.unit_scoped(it, rest),
            t::Item::Covergroup(cg) => {
                for x in self.cover_items(cg)? {
                    self.unit_item(&x, rest)?;
                }
                Ok(())
            }
            // (IEEE 1800-2017 11.12: in the compilation unit after it)
            t::Item::Let(d) => {
                self.unit_lets.insert(d.name.clone(), Rc::new((**d).clone()));
                Ok(())
            }
            t::Item::Constraint(k) if k.name.scopes.len() == 1 => self.constraint_body_done(k),
            t::Item::Class(c) => {
                // in the `$unit` scope, as file-scope functions
                let c = self.class_decl(c, rest)?;
                self.unit_vars.push(Item::Class(Rc::new(c)));
                Ok(())
            }
            t::Item::Param(p) if matches!(p.kw, Some(crate::syntax::kw::Kw::Parameter | crate::syntax::kw::Kw::Localparam)) => {
                self.unit_scoped(it, rest)
            }
            t::Item::Net(_) | t::Item::Var(_) => {
                // a file-scope variable: one instance, shared by all modules
                let before: HashSet<String> = self.vars.clone();
                let mut v = Vec::new();
                self.module_item(it, rest, &mut v)?;
                for k in &self.vars {
                    if !before.contains(k) {
                        self.unit_var_types.insert(k.clone());
                    }
                }
                for it in v {
                    if matches!(it, Item::Decl(_)) {
                        self.unit_vars.push(it);
                    } else {
                        self.unit_items.push(it);
                    }
                }
                Ok(())
            }
            t::Item::Bind(b) => self.bind(b),
            other => self.unsupported(item_loc(other), &format!("{} at file scope", item_what(other))),
        }
    }

    /// Typedefs, parameters, functions and tasks at file scope: types refer to the
    /// file scope's parameters; subroutines run in the `$unit` scope.
    fn unit_scoped(&mut self, it: &t::Item, rest: &[&t::Item]) -> Result<()> {
        let mut v = Vec::new();
        self.module_item(it, rest, &mut v)?;
        for it in v {
            if matches!(it, Item::Subroutine(_)) {
                self.unit_vars.push(it);
            } else {
                self.unit_items.push(it);
            }
        }
        Ok(())
    }

    /// After the last file: the `$unit` module holding the file-scope variables, if any.
    fn unit_module(&mut self) -> Option<Module> {
        self.unit_vars.extend(self.specs.drain(..).map(Item::SpecUse));
        if self.unit_vars.is_empty() && !self.unit_items.iter().any(|i| matches!(i, Item::Param(_) | Item::Typedef(_))) {
            return None;
        }
        let mut items = self.unit_items.clone();
        items.append(&mut self.unit_vars);
        self.local_tu = (None, None);
        Some(self.package_module(self.unit_name.clone(), items, self.unit_pkgs.clone()))
    }

    /// `timeunit` / `timeprecision` values as powers of ten (only 1, 10 or 100 units).
    pub(crate) fn timeunits(&self, unit: Option<(f64, i32)>, prec: Option<(f64, i32)>, loc: t::Loc) -> Result<(Option<i32>, Option<i32>)> {
        let one = |x: Option<(f64, i32)>| -> Result<Option<i32>> {
            match x {
                None => Ok(None),
                Some((v, e)) if v == 1.0 || v == 10.0 || v == 100.0 => Ok(Some(e + v.log10().round() as i32)),
                Some(_) => self.err(loc, "expected a time literal of 1, 10 or 100 units"),
            }
        };
        Ok((one(unit)?, one(prec)?))
    }

    /// The time unit and precision in effect.
    pub(crate) fn eff_timescale(&self) -> Option<(i32, i32)> {
        let d = self.default_tu;
        let base = self.timescale.or(match self.file_tu {
            (None, None) => None,
            (u, p) => Some((u.unwrap_or(d.0), p.unwrap_or(d.1))),
        });
        let eff = match self.local_tu {
            (None, None) => base,
            (u, p) => Some((u.or(base.map(|b| b.0)).unwrap_or(d.0), p.or(base.map(|b| b.1)).unwrap_or(d.1))),
        };
        // (`--timescale`: as given in the source)
        eff.or((d != DEFAULT_TIMESCALE).then_some(d))
    }

    /// A time literal in units of the current module, rounded to its precision, as a real.
    pub(crate) fn time_literal(&self, v: f64, e: i32) -> Expr {
        let (unit, prec) = self.eff_timescale().unwrap_or(self.default_tu);
        let scale = |v: f64, k: i32| if k >= 0 { v * 10f64.powi(k) } else { v / 10f64.powi(-k) };
        let steps = scale(v, e - prec).round();
        ExprKind::Real(scale(steps, prec - unit)).into()
    }

    /// The module that holds a package's items.
    fn package_module(&self, name: String, items: Vec<Item>, imports: Vec<Import>) -> Module {
        Module {
            name,
            timescale: self.eff_timescale(),
            default_nettype: self.default_nettype.clone(),
            unconnected_drive: None,
            file: self.file.clone(),
            line: Loc::NONE,
            ports: vec![],
            items,
            udp: None,
            keyword_names: vec![],
            interface: false,
            iface_ports: vec![],
            modports: vec![],
            package: true,
            imports,
            unit_imports: vec![],
            exports: vec![],
            refs: vec![],
            wild_uses: vec![],
            program: false,
            nested: vec![],
            is_nested: false,
        }
    }

    // ---------------------------------------------------------------- modules

    /// A module, interface or program; `nested`: declared inside another one, whose names
    /// (types, variables, imports, time unit) it sees.
    fn module(&mut self, m: &t::ModuleDecl, nested: bool) -> Result<Module> {
        let saved_auto = std::mem::replace(&mut self.default_automatic, m.lifetime == Some(t::Lifetime::Automatic));
        let saved_specs = std::mem::take(&mut self.specs);
        let r = self.module_inner(m, nested);
        self.default_automatic = saved_auto;
        let specs = std::mem::replace(&mut self.specs, saved_specs);
        r.map(|mut md| {
            md.items.extend(specs.into_iter().map(Item::SpecUse));
            md
        })
    }

    /// Lower a module, interface, program or checker (`nested`: declared in another).
    fn module_inner(&mut self, m: &t::ModuleDecl, nested: bool) -> Result<Module> {
        let line = m.loc;
        let interface = m.kind == t::ModuleKind::Interface;
        let program = m.kind == t::ModuleKind::Program;
        let saved_program = std::mem::replace(&mut self.in_program, program);
        let saved_local = std::mem::replace(&mut self.body_params_local, m.params.is_some());
        let mname = self.name(&m.name, m.loc);
        let mut iface_ports = Vec::new();
        self.modports.clear();
        let saved_types = self.types.clone();
        self.local_tu = (None, None);
        if !nested {
            self.vars.clear();
            self.vars.extend(self.unit_var_types.iter().cloned());
            self.mod_pkgs.clear();
            self.let_imports.retain(|x| x.2);
        }
        let mut items = Vec::new();
        self.import(&m.imports, false)?;
        let mut ports = Vec::new();
        // port expressions (`a[3:0]`, `.p({a, b})`): (port name, expression, line)
        let mut port_exprs: Vec<(String, &t::Expr)> = Vec::new();
        if let Some(params) = &m.params {
            self.param_ports(params, &mut items)?;
        }
        match &m.ports {
            t::Ports::None => {}
            t::Ports::Wildcard => return self.unsupported(m.loc, "a `.*` port list"),
            t::Ports::Checker(_) => return self.unsupported(m.loc, "a checker"),
            t::Ports::NonAnsi(v) => {
                for p in v {
                    match (&p.name, &p.expr) {
                        (None, None) => ports.push(String::new()),
                        (None, Some(t::Expr { kind: t::ExprKind::Ident(n), loc })) => ports.push(self.name(n, *loc)),
                        (Some(pn), Some(t::Expr { kind: t::ExprKind::Ident(n), loc })) if pn == n => ports.push(self.name(n, *loc)),
                        (pn, Some(e)) => {
                            // (an unnamed one can only be connected by position)
                            let pn = pn.clone().unwrap_or_else(|| format!("$port{}", ports.len() + 1));
                            ports.push(pn.clone());
                            port_exprs.push((pn, e));
                        }
                        (Some(_), None) => return self.unsupported(p.loc, "a named port without an expression"),
                    }
                }
            }
            t::Ports::Ansi(v) => self.ansi_ports(v, &mut ports, &mut iface_ports, &mut items)?,
        }
        let refs: Vec<&t::Item> = m.items.iter().filter(|i| !matches!(i, t::Item::Module(_))).collect();
        // (the names of a nested module are checked with the enclosing one's)
        let saved_wild = (!nested).then(|| std::mem::take(&mut self.wild));
        let saved_genvars = std::mem::take(&mut self.genvars);
        if !nested {
            self.wild.on = true;
            self.wild.any = m.imports.iter().any(|i| i.name.is_none());
            self.wild.declared.extend(ports.iter().cloned());
            self.wild.declared.extend(iface_ports.iter().map(|p| p.0.clone()));
        }
        // (named sequences and properties and the default clocking are known in the whole
        // module)
        let saved_sva = std::mem::take(&mut self.sva);
        let r = self.wild_declared(&t::Item::Empty(m.loc), &items).and_then(|_| self.sva_prescan(&refs)).and_then(|_| {
            for (k, it) in refs.iter().enumerate() {
                let n = items.len();
                self.module_item(it, &refs[k + 1..], &mut items)?;
                self.wild_declared(it, &items[n..])?;
                items.append(&mut self.sva.seq_items);
            }
            Ok(())
        });
        self.sva = saved_sva;
        let mut wild_uses = Vec::new();
        if let Some(w) = saved_wild {
            wild_uses = std::mem::replace(&mut self.wild, w).uses;
        }
        self.genvars = saved_genvars;
        r?;
        // a port of a non-ANSI list is declared with a direction in the module
        if let t::Ports::NonAnsi(v) = &m.ports {
            for p in v {
                if let Some(t::Expr { kind: t::ExprKind::Ident(n), loc }) = &p.expr {
                    let declared = items.iter().any(|i| matches!(i, Item::Decl(d) if d.dir.is_some() && d.names.iter().any(|x| &x.name == n)));
                    if !declared && !iface_ports.iter().any(|ip| &ip.0 == n) {
                        return self.err(*loc, format!("port '{n}' has no direction declaration"));
                    }
                }
            }
        }
        // (IEEE 1800-2017 23.2.2.1: a port declaration names a port of the list, or a name of
        // a port expression)
        if matches!(m.ports, t::Ports::NonAnsi(_) | t::Ports::None) {
            fn names(e: &t::Expr, out: &mut Vec<String>) {
                match &e.kind {
                    t::ExprKind::Ident(n) => out.push(n.clone()),
                    t::ExprKind::Index(a, _) | t::ExprKind::Range(a, ..) => names(a, out),
                    t::ExprKind::Concat(v) => v.iter().for_each(|x| names(x, out)),
                    _ => {}
                }
            }
            let mut ok: Vec<String> = ports.clone();
            for (_, e) in &port_exprs {
                names(e, &mut ok);
            }
            for it in &items {
                if let Item::Decl(d) = it {
                    if d.dir.is_some() {
                        if let Some(x) = d.names.iter().find(|x| !ok.contains(&x.name)) {
                            return self.err(x.line, format!("'{}' is declared as a port but is not in the port list of '{mname}'", x.name));
                        }
                    }
                }
            }
        }
        if !port_exprs.is_empty() {
            self.port_exprs(port_exprs, &mut items)?;
        }
        let mut nested_mods = Vec::new();
        for it in &m.items {
            if let t::Item::Module(n) = it {
                nested_mods.push(self.nested_module(m, n)?);
            }
        }
        self.in_program = saved_program;
        self.body_params_local = saved_local;
        self.types = saved_types;
        // names of the packages it uses and of the file scope are found in their scopes
        let imports = std::mem::take(&mut self.mod_pkgs);
        let mut unit_imports = self.unit_pkgs.clone();
        unit_imports.push(Import { package: self.unit_name.clone(), name: None, line: Loc::NONE });
        Ok(Module {
            name: mname,
            timescale: self.eff_timescale(),
            default_nettype: self.default_nettype.clone(),
            unconnected_drive: self.unconnected_drive,
            file: self.file.clone(),
            line,
            ports,
            items,
            udp: None,
            keyword_names: std::mem::take(&mut self.kw_names),
            interface,
            iface_ports,
            modports: std::mem::take(&mut self.modports),
            package: false,
            imports,
            unit_imports,
            exports: vec![],
            refs: vec![],
            wild_uses,
            program,
            nested: nested_mods,
            is_nested: nested,
        })
    }

    /// Ports that are expressions of the module's signals (IEEE 1800-2017 23.2.2.1): each a
    /// net `pn` of the expression's width, with the port's direction (that of the signals,
    /// whose declarations keep it, though they are not in the port list), driving them
    /// (input) or driven by them (output).
    fn port_exprs(&mut self, v: Vec<(String, &t::Expr)>, items: &mut Vec<Item>) -> Result<()> {
        let mut ports = Vec::new();
        for (pn, e) in v {
            let (x, dir) = self.port_expr(&pn, e, items)?;
            ports.push((pn, x, dir, e.loc));
        }
        for (pn, x, dir, line) in ports {
            let one = ExprKind::Num(crate::ast::dec(1));
            let msb = ExprKind::Binary(BinOp::Sub, Box::new(ExprKind::SysCall("$bits".into(), vec![x.clone()]).into()), Box::new(one.into()));
            items.push(Item::Decl(Decl {
                dir: Some(dir),
                is_net: true,
                explicit_kind: false,
                ..Decl::var(DataType { kind: TypeKind::Implicit, signed: None, packed: vec![(msb.into(), ExprKind::Num(crate::ast::dec(0)).into())], line }, vec![Declarator { name: pn.clone(), dims: vec![], heap: None, inner: vec![], init: None, line }], false, line)
            }));
            let p: Expr = ExprKind::Ident(pn).into();
            let (lhs, rhs) = if dir == Dir::Input { (x, p) } else { (p, x) };
            items.push(Item::ContAssign { delay: None, lhs, rhs, strength: None, line });
        }
        Ok(())
    }

    /// Port expression `e` of port `pn` and the direction of the signals it names.
    fn port_expr(&mut self, pn: &str, e: &t::Expr, items: &[Item]) -> Result<(Expr, Dir)> {
        fn names(e: &Expr, out: &mut Vec<String>) -> bool {
            match &e.kind {
                ExprKind::Ident(n) => {
                    out.push(n.clone());
                    true
                }
                ExprKind::Index(a, _) | ExprKind::Range(a, _, _) | ExprKind::IndexedRange(a, _, _, _) => names(a, out),
                ExprKind::Concat(v) => v.iter().all(|x| names(x, out)),
                _ => false,
            }
        }
        let x = self.lvalue(e)?;
        let mut ns = Vec::new();
        if !names(&x, &mut ns) {
            return self.unsupported(e.loc, "this port expression");
        }
        let mut dir = None;
        for it in items.iter() {
            if let Item::Decl(d) = it {
                if let Some(dd) = d.dir.filter(|_| d.names.iter().any(|n| ns.contains(&n.name))) {
                    if dir.is_some_and(|x| x != dd) {
                        return self.err(e.loc, "the signals of a port expression have different directions");
                    }
                    dir = Some(dd);
                }
            }
        }
        match dir {
            Some(Dir::Inout) => self.unsupported(e.loc, "an inout port expression"),
            Some(d) => Ok((x, d)),
            None => self.err(e.loc, format!("port '{pn}': its signals are not declared as ports")),
        }
    }

    /// A module or program declared in module `outer`: lowered with the enclosing module's
    /// names in scope, which are restored afterwards.
    fn nested_module(&mut self, outer: &t::ModuleDecl, n: &t::ModuleDecl) -> Result<Module> {
        if n.extern_ {
            return self.unsupported(n.loc, "an extern module declaration");
        }
        if n.kind == t::ModuleKind::Checker {
            return self.unsupported(n.loc, "a checker");
        }
        if outer.kind == t::ModuleKind::Program {
            return self.err(n.loc, "module, program, or interface declarations are not allowed in program blocks");
        }
        if outer.kind == t::ModuleKind::Interface && !matches!(n.kind, t::ModuleKind::Program | t::ModuleKind::Interface) {
            return self.err(n.loc, "module declarations are not allowed in interfaces");
        }
        // the enclosing module's time unit and precision apply unless it declares its own
        let eff = self.eff_timescale();
        let saved_ts = std::mem::replace(&mut self.timescale, eff);
        let saved_tu = self.local_tu;
        let saved_vars = self.vars.clone();
        let saved_pkgs = self.mod_pkgs.clone();
        let saved_modports = std::mem::take(&mut self.modports);
        let saved_kw = std::mem::take(&mut self.kw_names);
        let r = self.module(n, true);
        self.timescale = saved_ts;
        self.local_tu = saved_tu;
        self.vars = saved_vars;
        self.mod_pkgs = saved_pkgs;
        self.modports = saved_modports;
        self.kw_names = saved_kw;
        r
    }

    /// The `#(...)` parameter port list of a module.
    pub(crate) fn param_ports(&mut self, params: &[t::ParamDecl], items: &mut Vec<Item>) -> Result<()> {
        use crate::syntax::kw::Kw;
        let mut local = false;
        for p in params {
            match p.kw {
                Some(Kw::Parameter) => local = false,
                Some(Kw::Localparam) => local = true,
                _ => {}
            }
            match &p.kind {
                t::ParamKind::Type { assigns } => {
                    for (n, d, loc) in assigns {
                        let it = self.type_param(local, n, d.as_ref(), *loc)?;
                        items.push(it);
                    }
                }
                t::ParamKind::Value { ty, assigns } => {
                    let pt = self.param_type(ty)?;
                    for d in assigns {
                        let it = self.param_assign(local, true, &pt, d)?;
                        items.push(Item::Param(Box::new(it)));
                    }
                }
            }
        }
        Ok(())
    }

    /// An ANSI port list: what a port omits it inherits from the one before.
    fn ansi_ports(
        &mut self,
        v: &[t::AnsiPort],
        ports: &mut Vec<String>,
        iface_ports: &mut Vec<(String, String, Option<Range>, Option<String>)>,
        items: &mut Vec<Item>,
    ) -> Result<()> {
        let mut cur: Option<Decl> = None;
        let mut cur_iface: Option<(String, Option<String>)> = None;
        for p in v {
            let pline = p.loc;
            if p.expr.is_some() {
                return self.unsupported(p.loc, "an explicit port `.name(expr)`");
            }
            let iface = match &p.header {
                t::PortHeader::Interface { name: Some(n), modport } if p.dir.is_none() => Some((n.clone(), modport.clone())),
                // a generic interface port (`interface p`, IEEE 1800-2017 25.3.3): no
                // interface name, it takes that of the connected instance
                t::PortHeader::Interface { name: None, modport } if p.dir.is_none() => Some((String::new(), modport.clone())),
                t::PortHeader::Interface { .. } => return self.err(p.loc, "an interface port cannot have a direction"),
                t::PortHeader::None if p.dir.is_none() && cur_iface.is_some() => cur_iface.clone(),
                _ => None,
            };
            if let Some((iface, modport)) = iface {
                let pname = self.name(&p.name, p.loc);
                let dims = match p.dims.as_slice() {
                    [] => None,
                    [d] => Some(self.dim(d, p.loc)?),
                    _ => return self.unsupported(p.loc, "a multi-dimensional interface port array"),
                };
                if p.default.is_some() {
                    return self.unsupported(p.loc, "a default value of an interface port");
                }
                iface_ports.push((pname.clone(), iface.clone(), dims, modport.clone()));
                ports.push(pname);
                cur = None;
                cur_iface = Some((iface, modport));
                continue;
            }
            cur_iface = None;
            let dir = match p.dir {
                None => None,
                Some(t::Dir::Input) => Some(Dir::Input),
                Some(t::Dir::Output) => Some(Dir::Output),
                Some(t::Dir::Inout) => Some(Dir::Inout),
                Some(_) => return self.unsupported(p.loc, "a ref port"),
            };
            match (&p.header, dir) {
                (t::PortHeader::Data { net, var, ty }, Some(_)) => cur = Some(self.module_port_head(dir, *net, *var, ty, p.loc)?),
                (_, Some(_)) => {
                    let ty = t::DataType { kind: t::TypeKind::Implicit, signed: None, packed: vec![], loc: p.loc };
                    cur = Some(self.decl_head(dir, None, false, &ty, None, None, p.loc)?);
                }
                _ if cur.is_none() => return self.err(p.loc, "expected port direction"),
                (t::PortHeader::Data { net, var, ty }, None) => {
                    // a new type without a direction: inherits the direction
                    let dir = cur.as_ref().unwrap().dir;
                    cur = Some(self.module_port_head(dir, *net, *var, ty, p.loc)?);
                }
                _ => {}
            }
            let pname = self.name(&p.name, p.loc);
            // (IEEE 1800-2017 23.2.2.4: not for an inout port)
            if p.default.is_some() && cur.as_ref().is_some_and(|d| d.dir == Some(Dir::Inout)) {
                return self.err(p.loc, format!("inout port '{pname}' cannot have a default value"));
            }
            let (dims, heap) = self.declarator_dims(&p.dims, p.loc)?;
            let init = match &p.default {
                Some(e) => Some(self.expr(e)?),
                None => None,
            };
            self.declare_var(&pname);
            let mut d = cur.clone().unwrap();
            d.line = pline;
            d.names = vec![Declarator { name: pname.clone(), dims, heap, inner: vec![], init, line: pline }];
            items.push(Item::Decl(d));
            ports.push(pname);
        }
        Ok(())
    }

    /// `primitive name (ports); declarations; [initial q = v;] table ... endtable endprimitive`
    fn primitive(&mut self, u: &t::UdpDecl) -> Result<Module> {
        let name = self.name(&u.name, u.loc);
        let mut items = Vec::new();
        let mut sequential = false;
        let mut init = None;
        let ports: Vec<String> = u.ports.clone();
        for it in &u.decls {
            let (dir, net, var, ty, decls, loc) = match it {
                t::Item::Port(p) => (Some(p.dir), p.net, p.var, &p.ty, &p.decls, p.loc),
                t::Item::Var(v) => (None, None, v.var, &v.ty, &v.decls, v.loc),
                t::Item::Net(n) => (None, n.net, false, &n.ty, &n.decls, n.loc),
                other => return self.unsupported(item_loc(other), &format!("{} in a primitive", item_what(other))),
            };
            let dir = match dir {
                None => None,
                Some(t::Dir::Input) => Some(Dir::Input),
                Some(t::Dir::Output) => Some(Dir::Output),
                Some(_) => return self.unsupported(loc, "this port direction in a primitive"),
            };
            let mut d = self.decl_head(dir, net, var, ty, None, None, loc)?;
            if !d.is_net {
                sequential = true;
            }
            let mut names = Vec::new();
            for x in decls {
                let n = self.name(&x.name, x.loc);
                if !x.dims.is_empty() {
                    return self.unsupported(x.loc, "an array in a primitive");
                }
                // `output reg q = 1'b0`: the initial value
                if let Some(e) = &x.init {
                    if d.is_net {
                        return self.err(x.loc, "an initial value needs an `output reg`");
                    }
                    let v = self.expr(e)?;
                    if init.is_none() {
                        init = Some(v);
                    }
                }
                names.push(Declarator { name: n, dims: vec![], heap: None, inner: vec![], init: None, line: x.loc });
            }
            d.names = names;
            items.push(Item::Decl(d));
        }
        if let Some((_, e)) = &u.init {
            init = Some(self.expr(e)?);
        }
        let rows = u.rows.clone();
        let sequential = sequential || rows.iter().any(|r| r.1.is_some());
        Ok(Module {
            name,
            timescale: self.eff_timescale(),
            default_nettype: None,
            unconnected_drive: None,
            file: self.file.clone(),
            line: u.loc,
            ports,
            items,
            udp: Some(UdpDef { sequential, rows, init }),
            keyword_names: std::mem::take(&mut self.kw_names),
            interface: false,
            iface_ports: vec![],
            modports: vec![],
            package: false,
            imports: vec![],
            unit_imports: vec![],
            exports: vec![],
            refs: vec![],
            wild_uses: vec![],
            program: false,
            nested: vec![],
            is_nested: false,
        })
    }

    // ---------------------------------------------------------------- packages

    /// `package name; items endpackage`
    fn package(&mut self, p: &t::PackageDecl) -> Result<()> {
        let saved_auto = std::mem::replace(&mut self.default_automatic, p.lifetime == Some(t::Lifetime::Automatic));
        let r = self.package_inner(p);
        self.default_automatic = saved_auto;
        r
    }

    /// Lower a package (its module is added after the file's modules).
    fn package_inner(&mut self, p: &t::PackageDecl) -> Result<()> {
        let name = self.name(&p.name, p.loc);
        let saved_types = self.types.clone();
        let saved_pkgs = std::mem::take(&mut self.mod_pkgs);
        let saved_vars = std::mem::take(&mut self.vars);
        let saved_tu = std::mem::take(&mut self.local_tu);
        let saved_ctx = self.pkg_ctx.replace(PkgCtx { name: name.clone(), ..Default::default() });
        let saved_specs = std::mem::take(&mut self.specs);
        let saved_sva = std::mem::take(&mut self.sva);
        let mut own = Vec::new();
        let refs: Vec<&t::Item> = p.items.iter().collect();
        let r = refs.iter().enumerate().try_for_each(|(k, it)| self.module_item(it, &refs[k + 1..], &mut own));
        let lets = std::mem::replace(&mut self.sva, saved_sva).lets;
        r?;
        self.package_lets(&name, lets, &own);
        own.extend(std::mem::replace(&mut self.specs, saved_specs).into_iter().map(Item::SpecUse));
        let ctx = std::mem::replace(&mut self.pkg_ctx, saved_ctx).unwrap_or_default();
        // the kinds of the package's typedefs (and those it imports): those added while
        // lowering it
        let mut types = HashMap::new();
        for (k, v) in &self.types {
            if saved_types.get(k).is_none_or(|o| !Rc::ptr_eq(o, v)) {
                types.insert(k.clone(), v.clone());
            }
        }
        // (the packages it imports are found through its scope's imports)
        let used = std::mem::replace(&mut self.mod_pkgs, saved_pkgs);
        let mut items = Vec::new();
        let mut var_items = Vec::new();
        for it in own {
            // variables, functions and tasks stay in the package's own scope
            if matches!(it, Item::Decl(_) | Item::Subroutine(_)) {
                var_items.push(it);
            } else {
                items.push(it);
            }
        }
        self.vars = saved_vars;
        let mut all = items;
        all.extend(var_items);
        let mut m = self.package_module(name.clone(), all, used);
        m.exports = ctx.exports;
        m.refs = ctx.refs.into_iter().collect();
        m.refs.sort();
        self.pkg_modules.push(m);
        self.local_tu = saved_tu;
        self.types = saved_types;
        self.packages.insert(name, Rc::new(Package { types }));
        Ok(())
    }

    /// Notes a name the package being lowered refers to (wildcard exports).
    pub(crate) fn note_ref(&mut self, n: &str) {
        if let Some(c) = &mut self.pkg_ctx {
            if !c.refs.contains(n) {
                c.refs.insert(n.to_string());
            }
        }
    }

    /// `import p::*, q::name;` (in a module, a package, or at file scope): for the
    /// compiler, which checks them; the lowering knows the kinds of the package's types
    /// (forward typedefs).
    pub(crate) fn import(&mut self, v: &[t::Import], file_scope: bool) -> Result<()> {
        for im in v {
            let Some(p) = self.packages.get(&im.package).cloned() else {
                return self.err(im.loc, format!("unknown package '{}'", im.package));
            };
            match &im.name {
                None => {
                    for (k, v) in &p.types {
                        self.types.insert(k.clone(), v.clone());
                    }
                    if self.wild.on && !file_scope {
                        self.wild.any = true;
                    }
                }
                Some(n) => {
                    if let Some(t) = p.types.get(n) {
                        self.types.insert(n.clone(), t.clone());
                    }
                    // (a let: expanded here, nothing for the compiler to import)
                    if self.pkg_lets.get(&im.package).is_some_and(|m| m.contains_key(n)) {
                        self.let_imports.push((im.package.clone(), n.clone(), file_scope));
                        continue;
                    }
                }
            }
            let what = Import { package: im.package.clone(), name: im.name.clone(), line: im.loc };
            let list = if file_scope { &mut self.unit_pkgs } else { &mut self.mod_pkgs };
            if !list.iter().any(|i| i.package == what.package && i.name == what.name) {
                list.push(what);
            }
        }
        Ok(())
    }

    /// A simple name used in the module: when no declaration of the module (so far) or of
    /// an enclosing block has it, it may come from a wildcard import (the compiler checks
    /// it: `Module::wild_uses`).
    pub(crate) fn wild_ref(&mut self, n: &str, loc: t::Loc) -> Result<()> {
        let w = &self.wild;
        if !w.on || !w.any || w.skip > 0 || w.declared.contains(n) || w.used.contains(n) || w.locals.iter().any(|l| l == n) {
            return Ok(());
        }
        self.wild.used.insert(n.to_string());
        self.wild.uses.push((n.to_string(), loc));
        Ok(())
    }

    /// The names a module item declared (`items`: what it was lowered to): uses after it
    /// are not through a wildcard import.
    fn wild_declared(&mut self, it: &t::Item, items: &[Item]) -> Result<()> {
        if !self.wild.on {
            return Ok(());
        }
        let mut names: Vec<(String, Loc)> = Vec::new();
        for i in items {
            names.extend(i.enum_names());
            match i {
                Item::Decl(d) => names.extend(d.names.iter().map(|n| (n.name.clone(), n.line))),
                Item::Param(p) => names.push((p.name.clone(), p.line)),
                Item::TypeParam { name, line, .. } => names.push((name.clone(), *line)),
                Item::Subroutine(s) => names.push((s.name.clone(), s.line)),
                Item::Class(c) => names.push((c.name.clone(), c.line)),
                _ => {}
            }
        }
        if let t::Item::Typedef(t::Typedef::Type { name, loc, .. } | t::Typedef::Forward { name, loc, .. } | t::Typedef::IfaceType { name, loc, .. }) = it {
            names.push((name.clone(), *loc));
        }
        for (n, _) in names {
            self.wild.declared.insert(n);
        }
        Ok(())
    }
}

/// Where an item starts.
pub(crate) fn item_loc(it: &t::Item) -> t::Loc {
    use t::Item as I;
    match it {
        I::Net(d) => d.loc,
        I::Var(d) => d.loc,
        I::Port(d) => d.loc,
        I::Param(p) => p.loc,
        I::Typedef(t::Typedef::Type { loc, .. } | t::Typedef::Forward { loc, .. } | t::Typedef::IfaceType { loc, .. }) => *loc,
        I::Import(_, l) | I::Export(_, l) | I::NetAlias(_, l) | I::Generate(_, l) | I::Defparam(_, l) | I::Specify(_, l) | I::Modport(_, l) => *l,
        I::Genvar(v) => v.first().map(|x| x.1).unwrap_or_default(),
        I::ContAssign(c) => c.loc,
        I::Process(p) => p.loc,
        I::Subroutine(s) => s.loc,
        I::Dpi(d) => d.loc,
        I::Instances(i) => i.loc,
        I::Gates(g) => g.loc,
        I::GenFor(g) => g.loc,
        I::GenIf(g) => g.loc,
        I::GenCase(g) => g.loc,
        I::GenBlock(b) => b.loc,
        I::Clocking(c) => c.loc,
        I::ClockingRef { loc, .. } | I::Timeunits { loc, .. } | I::ElabTask { loc, .. } | I::Nettype { loc, .. } => *loc,
        I::DefaultDisable(_, l) | I::Directive(_, l) | I::Empty(l) | I::Attributes(_, l) => *l,
        I::Assertion(a) => a.loc,
        I::Property(p) => p.loc,
        I::Sequence(s) => s.loc,
        I::Let(l) => l.loc,
        I::Covergroup(c) => c.loc,
        I::Class(c) => c.loc,
        I::Constraint(c) => c.loc,
        I::Bind(b) => b.loc,
        I::Module(m) => m.loc,
    }
}

/// What an item is, for messages.
pub(crate) fn item_what(it: &t::Item) -> &'static str {
    use t::Item as I;
    match it {
        I::Net(_) => "a net declaration",
        I::Var(_) => "a variable declaration",
        I::Port(_) => "a port declaration",
        I::Param(_) => "a parameter",
        I::Typedef(_) => "a typedef",
        I::Import(..) => "an import",
        I::Export(..) => "an export",
        I::Genvar(_) => "a genvar",
        I::ContAssign(_) => "a continuous assignment",
        I::NetAlias(..) => "a net alias",
        I::Process(_) => "a process",
        I::Subroutine(_) => "a function or task",
        I::Dpi(_) => "a DPI import or export",
        I::Instances(_) => "an instance",
        I::Gates(_) => "a gate",
        I::Generate(..) | I::GenFor(_) | I::GenIf(_) | I::GenCase(_) | I::GenBlock(_) => "a generate construct",
        I::Defparam(..) => "a defparam",
        I::Specify(..) => "a specify block",
        I::Modport(..) => "a modport",
        I::Clocking(_) | I::ClockingRef { .. } => "a clocking block",
        I::DefaultDisable(..) => "default disable iff",
        I::Assertion(_) => "a concurrent assertion",
        I::Property(_) => "a property declaration",
        I::Sequence(_) => "a sequence declaration",
        I::Let(_) => "a let declaration",
        I::Covergroup(_) => "a covergroup",
        I::Class(_) => "a class",
        I::Constraint(_) => "a constraint",
        I::Bind(_) => "bind",
        I::Module(_) => "a nested module",
        I::Timeunits { .. } => "timeunit",
        I::ElabTask { .. } => "an elaboration system task",
        I::Nettype { .. } => "a user-defined nettype",
        I::Directive(..) => "a compiler directive",
        I::Empty(_) => "';'",
        I::Attributes(..) => "an attribute instance",
    }
}

thread_local! {
    /// Index expressions of hierarchical-name segments that are not literals (`blk[i].x`): the
    /// segment is stored as `blk[@N]` and resolved by the compiler in the referencing scope.
    static HIER_INDEX: std::cell::RefCell<Vec<Expr>> = const { std::cell::RefCell::new(Vec::new()) };
    static ENUM_NAMES: std::cell::RefCell<HashMap<usize, String>> = std::cell::RefCell::new(HashMap::new());
}

/// The name of the typedef that declared the enum with constants `names` (None: an
/// anonymous enum), for `$typename`.
pub fn enum_type_name(names: &Rc<Vec<String>>) -> Option<String> {
    ENUM_NAMES.with(|m| m.borrow().get(&(Rc::as_ptr(names) as usize)).cloned())
}

/// Record the typedef name of an enum type (the first one: a typedef of it names the same
/// type).
pub(crate) fn set_enum_type_name(names: &Rc<Vec<String>>, name: &str) {
    ENUM_NAMES.with(|m| {
        m.borrow_mut().entry(Rc::as_ptr(names) as usize).or_insert_with(|| name.to_string());
    })
}

/// The index expression of a `name[@N]` hierarchical-name segment.
pub fn hier_index_expr(n: usize) -> Option<Expr> {
    HIER_INDEX.with(|h| h.borrow().get(n).cloned())
}

/// Store the index expression of a computed `name[@N]` segment; returns N.
pub(crate) fn push_hier_index(e: Expr) -> usize {
    HIER_INDEX.with(|h| {
        let mut h = h.borrow_mut();
        h.push(e);
        h.len() - 1
    })
}

/// Non-ANSI subroutine ports typed by a second declaration (`input x; integer x;`): the
/// port takes the type, and the type-only declaration is dropped.
pub(crate) fn merge_port_types(decls: Vec<Decl>) -> (Vec<Decl>, Vec<(String, crate::ast::Loc)>) {
    let typed: Vec<&Decl> = decls.iter().filter(|d| d.dir.is_none()).collect();
    let find = |n: &str| typed.iter().find(|d| d.names.iter().any(|x| x.name == n)).copied();
    let port_names: Vec<String> =
        decls.iter().filter(|d| d.dir.is_some()).flat_map(|d| d.names.iter().map(|x| x.name.clone())).collect();
    if !port_names.iter().any(|n| find(n).is_some()) {
        return (decls, Vec::new());
    }
    let mut out = Vec::new();
    let mut scalar_vec = Vec::new();
    for d in &decls {
        if d.dir.is_some() {
            for x in &d.names {
                let mut nd = d.clone();
                nd.names = vec![x.clone()];
                if let Some(t) = find(&x.name) {
                    nd.net = t.net;
                    nd.is_net = t.is_net;
                    nd.explicit_kind = true;
                    // (a port declared with no type of its own: `input x;`, `input [3:0] x;`)
                    let plain = |d: &Decl| matches!(d.ty.kind, TypeKind::Implicit | TypeKind::Int(IntKw::Logic | IntKw::Reg | IntKw::Bit));
                    if t.range_written && plain(d) && d.ty.packed.is_empty() {
                        scalar_vec.push((x.name.clone(), t.line));
                    }
                    // the port takes the type; a plain kind without a range keeps the port's
                    let mut ty = (*t.ty).clone();
                    if plain(t) && ty.packed.is_empty() {
                        ty.packed = d.ty.packed.clone();
                    }
                    if d.ty.signed == Some(true) {
                        ty.signed = Some(true);
                    }
                    nd.ty = Rc::new(ty);
                }
                out.push(nd);
            }
        } else {
            let mut nd = d.clone();
            nd.names.retain(|x| !port_names.contains(&x.name));
            if !nd.names.is_empty() {
                out.push(nd);
            }
        }
    }
    (out, scalar_vec)
}

