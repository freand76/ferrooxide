//! Module items: the walk over a module or generate scope.

use crate::*;

impl<'a> Compiler<'a> {
    /// Port `name` was declared without a range, its net or variable declaration (at `line`)
    /// with [a:b]: an error (IEEE 1364-2005 12.3.3), or a warning with `-gno-io-range-error`.
    /// For an argument of a task or function (`subroutine`) a warning by default, an
    /// extension: old generated netlists declare arguments so, and only the vector can be
    /// meant.
    pub(super) fn scalar_port(&mut self, name: &str, line: Loc, a: i64, b: i64, subroutine: bool) -> R<()> {
        let msg = format!("Scalar port ``{name}'' has a vectored net declaration [{a}:{b}].");
        if !self.dialect.io_range_warn.unwrap_or(subroutine) {
            self.line = line;
            return self.err(msg);
        }
        let w = format!("{}: warning: {msg}", line.at(&self.file));
        if !self.dialect.no_anachronisms && self.diag.warned.insert(w.clone()) {
            self.diag.warnings.push(w);
        }
        Ok(())
    }

    /// Rejects names declared twice among `decls` (the declarations of one scope, or of one
    /// subroutine; IEEE 1364-2005 12.3.3, 1800-2017 23.2.2.1): at most one direction and one
    /// net or variable declaration each; a direction declaration with a data type declares
    /// the port completely; with both, the ranges are the same (a typed declaration, or one
    /// without a range, goes only with a direction declaration without a range).
    pub(crate) fn check_redeclared<'d>(&mut self, decls: impl Iterator<Item = &'d Decl>, subroutine: bool, sid: usize) -> R<()> {
        let mut seen: HashMap<&str, (Option<&Decl>, Option<&Decl>)> = HashMap::new();
        for d in decls {
            if d.genvar {
                continue;
            }
            for dl in &d.names {
                let e = seen.entry(dl.name.as_str()).or_default();
                let slot = if d.dir.is_some() { &mut e.0 } else { &mut e.1 };
                if slot.is_some() {
                    self.line = dl.line;
                    let what = if d.dir.is_some() { "port " } else { "" };
                    return self.err(format!("{what}'{}' is declared more than once", dl.name));
                }
                *slot = Some(d);
                let (Some(p), Some(v)) = *e else { continue };
                self.line = dl.line;
                let lines = format!("lines {} and {}", p.line.line.min(v.line.line), p.line.line.max(v.line.line));
                // (IEEE 1800-2017 23.2.2.3: an inout port of a module is a net)
                if !subroutine && p.dir == Some(Dir::Inout) && !v.is_net && !v.real_net {
                    return self.err(format!("inout port '{}' cannot be a variable", dl.name));
                }
                if p.explicit_kind {
                    return self.err(format!(
                        "port '{}' is declared twice ({lines}): a port declaration with a data type declares it completely",
                        dl.name
                    ));
                }
                if !p.range_written {
                    continue; // (a range on the net only: the scalar port check)
                }
                // (types that cannot be resolved here, e.g. with a subroutine's own
                // parameters, are not compared; nor those of type parameters)
                let saved = self.line;
                let (tp, tv) = (self.decl_ty(p, sid).ok(), self.decl_ty(v, sid).ok());
                self.line = saved;
                if tp.as_ref().is_some_and(|t| t.r.param) || tv.as_ref().is_some_and(|t| t.r.param) {
                    continue;
                }
                let ranges = |t: &crate::resolve::DeclTy| -> Vec<(i64, i64)> { t.range.iter().chain(&t.packed).copied().collect() };
                let same = v.range_written
                    && match (tp, tv) {
                        (Some(a), Some(b)) => ranges(&a) == ranges(&b),
                        _ => true,
                    };
                if !same {
                    return self.err(format!("port '{}': its declarations ({lines}) have different ranges", dl.name));
                }
            }
        }
        Ok(())
    }

    /// The items of a module (`module_level`; `port_conns`: its ports' connections in the
    /// parent scope) or generate scope `sid`, in phases: 1. subroutines, parameters, classes;
    /// 2. declarations; 3. implicit nets, path delays, static subroutines; 4. the rest.
    pub(crate) fn elab_items(
        &mut self,
        items: &'a [Item],
        sid: usize,
        module_level: bool,
        port_conns: &HashMap<String, Option<Expr>>,
        parent_scope: Option<usize>,
    ) -> R<()> {
        if !module_level {
            self.hier.scope_items.entry(sid).or_default().push(items);
        }
        self.scope_defs(items, sid, module_level)?;
        let port_dirs = self.declarations(items, sid, module_level, port_conns, parent_scope)?;
        // (a typedef nothing uses is checked too: its names are defined, IEEE 1800-2017 6.18)
        for it in items {
            if let Item::Typedef(td) = it {
                self.line = td.line;
                self.resolve_dt(&DataType::of(TypeKind::Named { scope: None, name: td.name.clone() }, td.line), sid)?;
            }
        }
        // function and task ports declared without a range that get one later: warned about
        // (as the reference does) by subroutine name
        let mut subs: Vec<&SubroutineDecl> = items.iter().filter_map(|it| if let Item::Subroutine(f) = it { Some(&**f) } else { None }).collect();
        subs.sort_by(|a, b| a.name.cmp(&b.name));
        for f in subs {
            let written = if f.decls_written.is_empty() { &f.decls } else { &f.decls_written };
            self.check_redeclared(written.iter(), true, sid)?;
            for (n, l) in &f.scalar_vec_ports {
                let Some(d) = f.decls.iter().find(|d| d.dir.is_some() && d.names.iter().any(|x| &x.name == n)) else { continue };
                let Some((a, b)) = self.decl_ty(d, sid)?.range else { continue };
                self.scalar_port(n, *l, a, b, true)?;
            }
        }
        // 3b. implicit nets: undeclared names on the left of continuous assignments and as gate
        // terminals become 1-bit wires
        let mut implicit: Vec<&String> = Vec::new();
        fn lhs_names<'e>(e: &'e Expr, out: &mut Vec<&'e String>) {
            match &e.kind {
                ExprKind::Ident(n) => out.push(n),
                ExprKind::Concat(v) => v.iter().for_each(|x| lhs_names(x, out)),
                _ => {}
            }
        }
        // (IEEE 1800-2017 6.10: also the names used in the terminals of primitive instances and
        // in the expressions connected to ports; a name connected alone to a module's port
        // gets the port's width, `declare_port`)
        fn names_in<'e>(e: &'e Expr, out: &mut Vec<&'e String>) {
            match &e.kind {
                ExprKind::Ident(n) => out.push(n),
                ExprKind::Concat(v) => v.iter().for_each(|x| names_in(x, out)),
                ExprKind::Unary(_, a) | ExprKind::Cast(_, a) => names_in(a, out),
                ExprKind::Binary(_, a, b) => {
                    names_in(a, out);
                    names_in(b, out);
                }
                ExprKind::Cond(a, b, c) => {
                    names_in(a, out);
                    names_in(b, out);
                    names_in(c, out);
                }
                ExprKind::Index(a, i) => {
                    names_in(a, out);
                    names_in(i, out);
                }
                _ => {}
            }
        }
        for it in items {
            match it {
                Item::ContAssign { lhs, .. } => lhs_names(lhs, &mut implicit),
                Item::Gate { terms, .. } => terms.iter().for_each(|t| lhs_names(t, &mut implicit)),
                Item::Instances { module, insts, .. } => {
                    let udp = self.find_module(module, sid).is_some_and(|m| m.udp.is_some());
                    for inst in insts {
                        for c in &inst.conns {
                            if let Conn::Positional(Some(e)) | Conn::Named(_, Some(e)) = c {
                                if udp || !matches!(e.kind, ExprKind::Ident(_)) {
                                    names_in(e, &mut implicit);
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        for n in implicit {
            if self.lookup(n, sid).is_none() {
                self.implicit_net(n, 1, sid)?;
            }
        }
        // 3b'. specify path delays on output ports
        if module_level {
            self.check_paths(items, sid)?;
        }
        if module_level && self.dialect.specify {
            self.path_delays(items, sid, &port_dirs)?;
        }
        // 3c. static tasks and functions, so hierarchical names can reach their variables
        for it in items {
            if let Item::Subroutine(f) = it {
                if !f.automatic {
                    self.func_instance(f, sid, &f.name)?;
                }
            }
        }
        // 4. everything else; interface instances first, so that modules can be connected to
        // interfaces declared after them
        let mut genblk = 0;
        let is_iface = |it: &Item| matches!(it, Item::Instances { module, .. } if self.find_module(module, sid).is_some_and(|m| m.interface));
        let order: Vec<&'a Item> = items.iter().filter(|it| is_iface(it)).chain(items.iter().filter(|it| !is_iface(it))).collect();
        for it in order {
            self.elab_item(it, sid, &mut genblk)?;
        }
        Ok(())
    }

    /// 1. subroutines, classes and local parameters of generate scopes
    fn scope_defs(&mut self, items: &'a [Item], sid: usize, module_level: bool) -> R<()> {
        for it in items {
            match it {
                Item::Subroutine(f) => {
                    self.scopes[sid].funcs.insert(f.name.clone(), f);
                }
                Item::Typedef(t) => {
                    self.scopes[sid].typedefs.insert(t.name.clone(), t.clone());
                }
                _ => {}
            }
        }
        // (the classes' ids before the parameters, which may name a class's constants:
        // `class_member` declares such a class then; a module's are reserved already)
        self.reserve_classes(items, sid);
        if !module_level {
            for it in items {
                for e in it.enums() {
                    self.declare_enum(e, sid)?;
                }
                if let Item::TypeParam { name, default: Some(d), line, .. } = it {
                    self.line = *line;
                    let t = self.type_value(d, sid)?;
                    self.scopes[sid].syms.insert(name.clone(), Sym::Type(t));
                }
                if let Item::Param(p) = it {
                    self.line = p.line;
                    self.declare_param(p, None, sid)?;
                }
            }
        }
        self.register_defparams(items, sid)?;
        // (after the parameters, which property types may use)
        self.declare_classes(items, sid)
    }

    /// Declare the classes among `items` in scope `sid` (and the specializations the scope
    /// uses): the ids first, so that a property can be a handle of a class declared after
    /// it.
    pub(crate) fn declare_classes(&mut self, items: &'a [Item], sid: usize) -> R<()> {
        let ids = self.reserve_classes(items, sid);
        // the specializations this scope names, their declarations once the classes' are
        // done (or when one is a base class)
        self.classes.declaring.push(NONE);
        self.spec_uses(items.iter().filter_map(|it| if let Item::SpecUse(u) = it { Some(u) } else { None }), sid);
        let r = self.spec_typedefs(items.iter().filter_map(|it| if let Item::Typedef(t) = it { Some(&**t) } else { None }), sid);
        self.classes.declaring.pop();
        r?;
        let mut k = 0;
        for it in items {
            if let Item::Class(c) = it {
                // (a class with a parameter without a default exists only as specializations;
                // one may be declared already, as the base of an earlier specialization)
                if !Self::needs_params(c) && self.classes.list[ids[k] as usize].scope == crate::class::UNDECLARED {
                    self.declare_class(c, sid, &c.name, &[], ids[k])?;
                }
                k += 1;
            }
        }
        self.declare_pending()
    }

    /// The ids of the classes among `items` in scope `sid`, reserved unless they are.
    pub(crate) fn reserve_classes(&mut self, items: &'a [Item], sid: usize) -> Vec<u32> {
        let mut ids = Vec::new();
        for it in items {
            if let Item::Class(c) = it {
                let id = match self.classes.by_name.get(&(sid, c.name.clone())) {
                    Some(&id) if std::ptr::eq(self.classes.list[id as usize].decl, &**c) => id,
                    _ => {
                        let id = self.reserve_class(c, &c.name, sid);
                        self.classes.by_name.insert((sid, c.name.clone()), id);
                        id
                    }
                };
                ids.push(id);
            }
        }
        ids
    }

    /// 4. an item other than a declaration (`genblk`: the number of the last generate block)
    fn elab_item(&mut self, it: &'a Item, sid: usize, genblk: &mut usize) -> R<()> {
        match it {
            Item::Decl(_)
            | Item::Param(_)
            | Item::TypeParam { .. }
            | Item::Subroutine(_)
            | Item::Class(_)
            | Item::SpecUse(_)
            | Item::Defparam { .. }
            | Item::Typedef(_)
            | Item::SpecPath { .. } => {}
            Item::DpiExport(e) => self.subr.dpi_exports.push((sid, e)),
            Item::ContAssign { delay, lhs, rhs, strength, line } => {
                self.nets.cur_strength = *strength;
                // (a whole unpacked array becomes an alias or one assignment per element in
                // `alias_assigns`)
                self.push_job(Job::Assign { lhs: lhs.clone(), rhs: rhs.clone(), delay: delay.clone(), scope: sid, line: *line });
                self.nets.cur_strength = None;
            }
            Item::Process { kind, body, line } => {
                self.code.jobs.push(Job::Proc { kind: *kind, body, scope: sid, line: *line });
            }
            Item::Instances { module, params, insts, line } => self.instances(module, params, insts, *line, sid)?,
            Item::Assert(a) => self.code.jobs.push(Job::Assert { a, scope: sid }),
            Item::ElabTask { name, args, line } => self.elab_task(name, args, *line, sid)?,
            Item::Clocking(c) => self.clocking_block(c, sid)?,
            Item::Attributes { attrs, line } => {
                // (IEEE 1800-2017 5.12: a value is a constant expression)
                if let Some((n, _)) = attrs.iter().find(|(_, v)| v.as_ref().is_some_and(|v| !self.is_const_expr(v, sid))) {
                    self.line = *line;
                    return self.err(format!("the value of attribute '{n}' is not a constant expression"));
                }
            }
            Item::GenFor { .. } => self.gen_for(it, sid, genblk)?,
            Item::GenIf { .. } => self.gen_if(it, sid, genblk)?,
            Item::GenCase { .. } => self.gen_case(it, sid, genblk)?,
            Item::GenBlock { name, items: its, line } => {
                self.line = *line;
                *genblk += 1;
                self.gen_scope(its, name, *genblk, sid)?;
            }
            Item::Gate { kind, terms, line, dims, strength, delay, .. } => {
                self.line = *line;
                self.nets.cur_strength = *strength;
                self.nets.cur_delay = delay.clone();
                let r = self.gate_items(kind, terms, dims, sid, *line);
                self.nets.cur_strength = None;
                self.nets.cur_delay = None;
                r?;
            }
        }
        Ok(())
    }

    /// Instances of module or primitive `module` (with parameter values `params`).
    fn instances(&mut self, module: &str, params: &'a [Conn], insts: &'a [Instance], line: Loc, sid: usize) -> R<()> {
        self.line = line;
        let m = match self.find_module(module, sid) {
            Some(m) => m,
            None => return self.err(format!("unknown module '{module}'")),
        };
        if m.udp.is_some() {
            // a user-defined primitive: positional terminals, an optional delay
            // (rise and fall at most: its output is never z)
            if params.len() > 2 {
                return self.err(format!("primitive '{module}' takes at most two delays, not {}", params.len()));
            }
            let delay = match params.first() {
                Some(Conn::Positional(Some(e))) => Some(e.clone()),
                _ => None,
            };
            for inst in insts {
                let mut terms = Vec::new();
                for (k, c) in inst.conns.iter().enumerate() {
                    match c {
                        Conn::Positional(Some(e)) | Conn::Named(_, Some(e)) => terms.push(e.clone()),
                        // an extension: an input terminal is an expression in IEEE 1800-2017
                        // (A.5.4), but an empty one can only mean an input nothing drives
                        Conn::Positional(None) if k > 0 && k < m.ports.len() => {
                            let at = inst.line.at(&self.file);
                            let w = format!("{at}: warning: input terminal {} ({}) of primitive '{module}' is unconnected and reads as x", k + 1, m.ports[k]);
                            if self.diag.warned.insert(w.clone()) {
                                self.diag.warnings.push(w);
                            }
                            terms.push(ExprKind::Num(Number { size: Some(1), signed: false, base: 2, based: true, digits: "z".into(), fill: false }).into());
                        }
                        _ => return self.err("unconnected UDP terminal"),
                    }
                }
                if terms.len() != m.ports.len() {
                    return self.err(format!("primitive '{module}' needs {} terminals", m.ports.len()));
                }
                self.code.jobs.push(Job::Udp { module: m, terms, delay: delay.clone(), scope: sid, line: inst.line });
            }
            return Ok(());
        }
        let mut ovs = Vec::new();
        for p in params {
            match p {
                Conn::Positional(Some(e)) => ovs.push((None, self.pval(e, sid)?)),
                Conn::Positional(None) => ovs.push((None, PVal::Default)),
                Conn::Named(n, Some(e)) => ovs.push((Some(n.clone()), self.pval(e, sid)?)),
                _ => {}
            }
        }
        for inst in insts {
            self.line = inst.line;
            if inst.name.starts_with('$') {
                return self.err(format!("Instantiation of module {} requires an instance name.", m.name));
            }
            if inst.dims.len() > 1 {
                return self.err("multi-dimensional arrays of instances are not supported");
            }
            if let Some((l, r)) = inst.dims.first() {
                // an array of instances: name[i] for i from l to r, terminals sliced
                let (l, r) = (self.const_int(l, sid)?, self.const_int(r, sid)?);
                let n = ((l - r).abs() + 1) as u32;
                let pws = self.port_widths(m, &ovs)?;
                self.hier.inst_arrays.insert((sid, inst.name.clone()), (l, r));
                // elaborated lowest index first (the standard leaves the order open; a fixed
                // one makes the time-0 order of the instances' processes repeat)
                for i in l.min(r)..=l.max(r) {
                    let k = (i - l).unsigned_abs() as u32;
                    let mut conns = Vec::new();
                    for (pos, c) in inst.conns.iter().enumerate() {
                        let (port, e) = match c {
                            Conn::Positional(e) => (m.ports.get(pos).cloned().unwrap_or_default(), e),
                            Conn::Named(nm, e) => (nm.clone(), e),
                            Conn::Wildcard => {
                                conns.push(Conn::Wildcard);
                                continue;
                            }
                        };
                        let e = match e {
                            // an interface port (IEEE 1800-2017 23.3.3.5): an interface
                            // instance array as large connects element by element, from the
                            // left; any other interface instance connects to every instance
                            Some(e) if m.iface_ports.iter().any(|p| p.0 == port && p.2.is_none()) => {
                                let arr = match &e.kind {
                                    ExprKind::Ident(an) => self.inst_array_of(an, sid).map(|lr| (an.clone(), lr)),
                                    _ => None,
                                };
                                match arr {
                                    Some((an, (al, ar))) => {
                                        if (al - ar).abs() + 1 != n as i64 {
                                            return self.err(format!("interface port '{port}' of instance array '{}': the connected '{an}' has {} elements, the instance array {n}", inst.name, (al - ar).abs() + 1));
                                        }
                                        let ai = if al <= ar { al + k as i64 } else { al - k as i64 };
                                        Some(ExprKind::Ident(format!("{an}[{ai}]")).into())
                                    }
                                    None => Some(e.clone()),
                                }
                            }
                            Some(e) => {
                                let pw = pws.get(&port).copied().unwrap_or(1);
                                let tw = self.type_of(e, sid)?.width();
                                if n > 1 && tw == pw * n {
                                    Some(self.array_slice(e, k, n, pw, sid)?)
                                } else if tw == pw || tw < pw * n {
                                    Some(e.clone())
                                } else {
                                    return self.err(format!(
                                        "port '{port}' of instance array '{}': {tw} bits do not fit {n} x {pw}",
                                        inst.name
                                    ));
                                }
                            }
                            None => None,
                        };
                        conns.push(match c {
                            Conn::Positional(_) => Conn::Positional(e),
                            _ => Conn::Named(port, e),
                        });
                    }
                    // the generated connections live as long as the elaboration
                    let conns: &'a [Conn] = Box::leak(conns.into_boxed_slice());
                    let iname = format!("{}[{}]", inst.name, i);
                    let path = format!("{}.{}", self.scopes[sid].name, iname);
                    let child = self.instantiate(m, path, &ovs, Some((conns, sid)))?;
                    self.scopes[sid].children.insert(iname, child);
                }
                continue;
            }
            let path = format!("{}.{}", self.scopes[sid].name, inst.name);
            let child = self.instantiate(m, path, &ovs, Some((&inst.conns, sid)))?;
            self.scopes[sid].children.insert(inst.name.clone(), child);
        }
        Ok(())
    }

    /// An elaboration system task (IEEE 1800-2017 20.11) reached in scope `sid`: its message,
    /// as the reference words it; `$error` and `$fatal` make elaboration fail.
    fn elab_task(&mut self, name: &str, args: &[Option<Expr>], line: Loc, sid: usize) -> R<()> {
        if self.diag.elab_fatal {
            return Ok(());
        }
        self.line = line;
        // (`$fatal`'s first argument, when not the message, is the finish number)
        let args = match (name, args.first()) {
            ("$fatal", Some(Some(e))) if !matches!(e.kind, ExprKind::Str(_)) => &args[1..],
            _ => args,
        };
        let scope = self.scopes[sid].name.rsplit('.').next().unwrap_or_default().to_string();
        let msg = if args.is_empty() {
            String::new()
        } else {
            self.code.pb.push(PState { proc: NONE, ..Default::default() });
            let fa = self.fmt_args(args, sid).and_then(|x| self.finish_subs().map(|_| x));
            let st = self.pop_pb();
            let fa = fa?;
            if let Err(m) = rt::vm::eval_const(&st.code, &mut self.prog.mem, &self.prog.signals) {
                return self.err(m);
            }
            let texp = self.texp(sid);
            // the instance's module, for %l
            let mut x = Some(sid);
            let cell = loop {
                match x {
                    Some(s) if self.hier.scope_module.contains_key(&s) => break format!("work.{}", self.hier.scope_module[&s].name),
                    Some(s) => x = self.scopes[s].parent,
                    None => break String::new(),
                }
            };
            String::from_utf8_lossy(&rt::fmt::format_args(&fa, &self.prog.mem, &scope, &cell, 'd', texp)).into_owned()
        };
        let kind = match name {
            "$fatal" => "FATAL",
            "$error" => "ERROR",
            "$warning" => "WARNING",
            _ => "INFO",
        };
        let pad = " ".repeat(kind.len() + 2);
        let sep = if msg.is_empty() { "" } else { " " };
        self.diag.elab_msgs.push(format!("{kind}: {}:{sep}{msg}\n{pad}During elaboration  Scope: {scope}", self.loc()));
        if matches!(name, "$fatal" | "$error") {
            self.diag.elab_errors.push((self.file.clone(), line));
            self.diag.elab_fatal |= name == "$fatal";
        }
        Ok(())
    }

    /// A named block `name` (its child scope `key`) may be declared in scope `sid`: no
    /// signal, parameter or other block there has the name (IEEE 1800-2017 23.9).
    pub(crate) fn scope_name_free(&mut self, name: &str, key: &str, sid: usize) -> R<()> {
        if self.scopes[sid].syms.contains_key(name) || self.scopes[sid].children.contains_key(key) {
            return self.err(format!("'{name}' is already declared in this scope"));
        }
        Ok(())
    }
}

impl<'a> Compiler<'a> {
    /// The range of the instance array `name` visible from scope `sid`.
    fn inst_array_of(&self, name: &str, mut sid: usize) -> Option<(i64, i64)> {
        loop {
            if let Some(&lr) = self.hier.inst_arrays.get(&(sid, name.to_string())) {
                return Some(lr);
            }
            sid = self.scopes[sid].parent?;
        }
    }
}
