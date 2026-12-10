//! Module items: declarations, parameters, continuous assignments, processes, subroutines,
//! instances and gates, generate constructs, specify blocks.

use super::{item_loc, item_what, Lower};
use crate::ast::*;

use crate::syntax::kw::Kw;
use crate::syntax::tree as t;
use crate::Result;

impl Lower {
    /// A list of items in source order (`rest` of each is what follows it in the scope).
    pub(crate) fn item_list(&mut self, v: &[&t::Item], out: &mut Vec<Item>) -> Result<()> {
        for (k, it) in v.iter().enumerate() {
            self.module_item(it, &v[k + 1..], out)?;
        }
        Ok(())
    }

    /// The name and items of a generate block.
    fn gen_items(&mut self, b: &t::GenBlock) -> Result<(Option<String>, Vec<Item>)> {
        let name = b.name.as_ref().map(|n| self.name(n, b.loc));
        let mut items = Vec::new();
        let refs: Vec<&t::Item> = b.items.iter().collect();
        self.wild.skip += 1;
        self.in_generate += 1;
        let r = self.item_list(&refs, &mut items);
        self.in_generate -= 1;
        self.wild.skip -= 1;
        r?;
        // a conditional that is the whole block, without begin-end: no scope of its own
        if let (false, None, [Item::GenIf { direct, .. } | Item::GenCase { direct, .. }]) = (b.begin, &name, &mut items[..]) {
            *direct = true;
        }
        Ok((name, items))
    }

    /// The AST direction of a port direction (`ref` is not supported here).
    pub(crate) fn dir(&self, d: t::Dir, loc: t::Loc) -> Result<Dir> {
        match d {
            t::Dir::Input => Ok(Dir::Input),
            t::Dir::Output => Ok(Dir::Output),
            t::Dir::Inout => Ok(Dir::Inout),
            _ => self.unsupported(loc, "a ref port"),
        }
    }

    /// A delay `#d` / `#(d)` / `#(rise, fall, off)` (min:typ:max takes typ).
    pub(crate) fn delay(&mut self, d: &t::Delay) -> Result<Expr> {
        match d {
            t::Delay::Value(e) => self.expr(e),
            t::Delay::List(v) => {
                let mut out = Vec::new();
                for e in v {
                    out.push(self.expr(e)?);
                }
                Ok(ExprKind::DelayList { delays: out, lsb_picks: false }.into())
            }
        }
    }

    /// Lower a module item into `items` (`rest`: the items after it, for forward typedefs).
    pub(crate) fn module_item(&mut self, it: &t::Item, rest: &[&t::Item], items: &mut Vec<Item>) -> Result<()> {
        if self.in_program {
            // (IEEE 1800-2017 24.3)
            match it {
                t::Item::Process(p) if !matches!(p.kind, t::ProcKind::Initial | t::ProcKind::Final) => {
                    return self.err(p.loc, "Always statements are not allowed in program blocks.");
                }
                t::Item::Instances(_) => return self.err(item_loc(it), "Module instantiations are not allowed in program blocks."),
                t::Item::Gates(_) => {
                    return self.err(item_loc(it), "Gates and switches may not be instantiated in program blocks.");
                }
                _ => {}
            }
        }
        match it {
            t::Item::Empty(_) => {}
            t::Item::Attributes(v, loc) => {
                let mut attrs = Vec::new();
                for a in v {
                    let value = match &a.value {
                        Some(e) => Some(self.expr(e)?),
                        None => None,
                    };
                    attrs.push((a.name.clone(), value));
                }
                items.push(Item::Attributes { attrs, line: *loc });
            }
            // `export "DPI-C" function f;`: f callable from foreign code (IEEE 1800-2017 35.7)
            t::Item::Dpi(d) if !d.import => {
                if d.spec != "DPI-C" && d.spec != "DPI" {
                    return self.err(d.loc, format!("unknown foreign language \"{}\" (expected \"DPI-C\")", d.spec));
                }
                let name = d.proto.name.name.clone();
                items.push(Item::DpiExport(ForeignExport {
                    c_name: d.c_name.clone().unwrap_or_else(|| name.clone()),
                    name,
                    is_task: d.proto.is_task,
                    line: d.loc,
                }));
            }
            t::Item::Covergroup(cg) => {
                for x in self.cover_items(cg)? {
                    self.module_item(&x, rest, items)?;
                }
            }
            t::Item::Dpi(d) => {
                let s = self.dpi_import(d)?;
                items.push(Item::Subroutine(Box::new(s)));
            }
            t::Item::Directive(d, _) => self.directive(d),
            t::Item::Timeunits { unit, precision, loc } => {
                let (u, p) = self.timeunits(*unit, *precision, *loc)?;
                self.local_tu = (u.or(self.local_tu.0), p.or(self.local_tu.1));
            }
            t::Item::Param(p) => {
                // (with a parameter port list, the module's own parameters are local:
                // IEEE 1800-2017 6.20.1)
                let local = p.kw != Some(Kw::Parameter) || self.body_params_local;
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
                            let mut q = self.param_assign(local, false, &pt, d)?;
                            q.spec = p.kw == Some(Kw::Specparam);
                            items.push(Item::Param(Box::new(q)));
                        }
                    }
                }
            }
            t::Item::Typedef(td) => {
                self.typedef(td, rest)?;
                items.extend(std::mem::take(&mut self.new_typedefs).into_iter().map(Item::Typedef));
            }
            t::Item::Import(v, _) => self.import(v, false)?,
            t::Item::Export(v, loc) => {
                if let Some((p, n)) = v.iter().find(|(p, n)| p == "*" && n != "*") {
                    return self.err(*loc, format!("`{p}::{n}` is not a valid export"));
                }
                match &mut self.pkg_ctx {
                    Some(c) => c.exports.extend(v.iter().map(|(p, n)| Import { package: p.clone(), name: (n != "*").then(|| n.clone()), line: *loc })),
                    None => return self.err(*loc, "an export is only allowed in a package"),
                }
            }
            t::Item::Modport(v, _) => {
                for m in v {
                    let n = self.name(&m.name, m.loc);
                    self.modports.push(n);
                }
            }
            t::Item::ContAssign(c) => {
                let strength = c.strength.as_ref().and_then(super::types::drive_strength);
                let delay = match &c.delay {
                    Some(d) => Some(self.delay(d)?),
                    None => None,
                };
                for (l, r, loc) in &c.assigns {
                    let lhs = self.lvalue(l)?;
                    let rhs = self.expr(r)?;
                    items.push(Item::ContAssign { delay: delay.clone(), lhs, rhs, strength, line: *loc });
                }
            }
            t::Item::Process(p) => {
                let kind = p.kind;
                let clock = std::mem::replace(&mut self.sva.proc_clock, Self::infer_proc_clock(kind, &p.body));
                let n = self.sva.proc_asserts;
                let body = self.stmt(&p.body);
                self.sva.proc_clock = clock;
                let body = self.proc_flush(kind, n, body?);
                items.push(Item::Process { kind, body, line: p.loc });
            }
            t::Item::Class(c) => {
                let key = &**c as *const t::ClassDecl as usize;
                if self.early.contains(&key) {
                    return Ok(());
                }
                // a base class declared later in this scope (`typedef class B;`): lowered first
                if let Some((b, _)) = c.extends.as_ref().filter(|(b, _)| b.scopes.is_empty() && !self.classes.contains(&b.name)) {
                    if let Some(pos) = rest.iter().position(|it| matches!(it, t::Item::Class(x) if x.name == b.name)) {
                        if let t::Item::Class(bc) = rest[pos] {
                            self.module_item(rest[pos], &rest[pos + 1..], items)?;
                            self.early.insert(&**bc as *const t::ClassDecl as usize);
                        }
                    }
                }
                self.wild.skip += 1;
                let c = self.class_decl(c, rest);
                self.wild.skip -= 1;
                let c = c?;
                items.push(Item::Class(std::rc::Rc::new(c)));
            }
            // the body of a constraint prototype, merged into its class
            t::Item::Constraint(k) if k.name.scopes.len() == 1 => self.constraint_body_done(k)?,
            t::Item::Subroutine(s) => {
                // the body of an extern method, merged into its class
                if !s.name.scopes.is_empty() && self.extern_done.contains(&(format!("{}::{}", s.name.scopes[0].name, s.name.name), s.loc)) {
                    return Ok(());
                }
                let s = self.subroutine_in(s, false)?;
                items.push(Item::Subroutine(Box::new(s)));
            }
            t::Item::Generate(v, loc) => {
                // (IEEE 1800-2017 27.3: a generate region is a module item only)
                if self.in_generate > 0 {
                    return self.err(*loc, "a generate region inside a generate region or block");
                }
                let refs: Vec<&t::Item> = v.iter().collect();
                self.in_generate += 1;
                let r = self.item_list(&refs, items);
                self.in_generate -= 1;
                r?;
            }
            t::Item::GenFor(g) => {
                let init_var = self.name(&g.var, g.loc);
                // (IEEE 1800-2017 27.4: the loop variable is a genvar, which an enclosing
                // loop does not use already)
                if !g.genvar && !self.genvars.0.contains(&init_var) {
                    return self.err(g.loc, format!("'{init_var}' is not a genvar"));
                }
                if self.genvars.1.contains(&init_var) {
                    return self.err(g.loc, format!("genvar '{init_var}' is already the variable of an enclosing generate loop"));
                }
                self.genvars.1.push(init_var.clone());
                let r = self.gen_for(g, init_var);
                self.genvars.1.pop();
                items.push(r?);
            }
            t::Item::GenIf(g) => {

                let cond = self.expr(&g.cond)?;
                let (then_name, then_items) = self.gen_items(&g.then_)?;
                let (else_name, else_items) = match &g.else_ {
                    Some(b) => self.gen_items(b)?,
                    None => (None, Vec::new()),
                };
                items.push(Item::GenIf { cond, then_items, then_name, else_items, else_name, direct: false, line: g.loc });
            }
            t::Item::GenCase(g) => {
                let expr = self.expr(&g.expr)?;
                let mut arms = Vec::new();
                for (labels, b) in &g.arms {
                    let mut ls = Vec::new();
                    for l in labels {
                        ls.push(self.expr(l)?);
                    }
                    let (name, sub) = self.gen_items(b)?;
                    arms.push((ls, name, sub));
                }
                items.push(Item::GenCase { expr, arms, direct: false, line: g.loc });
            }
            t::Item::GenBlock(b) => {
                let (name, sub) = self.gen_items(b)?;
                items.push(Item::GenBlock { name, items: sub, line: b.loc });
            }
            t::Item::Defparam(v, _) => {
                for (target, value) in v {
                    let Some(path) = self.hier_path(target)? else {
                        return self.unsupported(target.loc, "this defparam target");
                    };
                    let value = self.expr(value)?;
                    items.push(Item::Defparam { target: path, value, line: target.loc });
                }
            }
            t::Item::Specify(v, _) => self.specify(v, items)?,
            t::Item::Nettype { ty, name, resolve, loc } => {
                // (IEEE 1800-2017 6.6.7: the data type of a net is 4-state integral or real,
                // or an unpacked array or struct of them)
                if resolve.is_none() {
                    self.decl_head(None, Some(t::NetTypeKw::Wire), false, ty, None, None, *loc)?;
                }
                // (a type name: its declarations are the compiler's nets)
                let name = self.name(name, *loc);
                let dt = self.data_type_req(ty)?;
                items.push(Item::Typedef(std::rc::Rc::new(Typedef { name: name.clone(), ty: dt, dims: vec![], heap: vec![], nettype: Some(resolve.is_some()), line: *loc })));
                self.types.insert(name, std::rc::Rc::new(super::types::TypeName::default()));
            }
            t::Item::Net(n) => {
                let mut d = match (&n.user, n.net) {
                    (Some(u), None) => {
                        if !matches!(n.ty.kind, t::TypeKind::Implicit) || !n.ty.packed.is_empty() {
                            return self.err(n.loc, "a net of a user-defined nettype takes no data type of its own");
                        }
                        let ty = t::DataType { kind: t::TypeKind::Named(Box::new(u.clone())), signed: None, packed: vec![], loc: n.loc };
                        self.decl_head(None, Some(t::NetTypeKw::Wire), false, &ty, n.strength.as_ref(), n.delay.as_ref(), n.loc)?
                    }
                    (None, Some(k)) => {
                        let mut d = self.decl_head(None, n.net, false, &n.ty, n.strength.as_ref(), n.delay.as_ref(), n.loc)?;
                        d.single = k == t::NetTypeKw::Uwire;
                        d
                    }
                    _ => return self.unsupported(n.loc, "this net declaration"),
                };
                d.names = self.declarators(&n.decls)?;
                // (IEEE 1800-2017 6.7.1: a net holds a 4-state integral or real value, or an
                // unpacked array or struct of them)
                if d.names.iter().any(|x| x.heap.is_some()) {
                    return self.err(n.loc, "a net cannot be of a class, dynamic array, queue or associative array type");
                }
                items.push(Item::Decl(d));
            }
            t::Item::Var(v) => {
                if v.lifetime == Some(t::Lifetime::Automatic) {
                    return self.unsupported(v.loc, "an automatic variable declaration");
                }
                if matches!(v.ty.kind, t::TypeKind::Implicit) && !v.var {
                    return self.unsupported(v.loc, "a declaration without a data type");
                }
                let mut d = self.decl_head(None, None, v.var, &v.ty, None, None, v.loc)?;
                d.konst = v.const_;
                d.names = self.declarators(&v.decls)?;
                items.push(Item::Decl(d));
            }
            t::Item::Port(p) => {
                let dir = self.dir(p.dir, p.loc)?;
                let mut d = self.module_port_head(Some(dir), p.net, p.var, &p.ty, p.loc)?;
                d.names = self.declarators(&p.decls)?;
                items.push(Item::Decl(d));
            }
            t::Item::Genvar(v) => {
                let line = v.first().map(|x| x.1).unwrap_or_default();
                self.decl_var = false;
                let mut names = Vec::new();
                for (n, loc) in v {
                    let n = self.name(n, *loc);
                    self.genvars.0.insert(n.clone());
                    self.declare_var(&n);
                    names.push(Declarator { name: n, dims: vec![], heap: None, inner: vec![], init: None, line: *loc });
                }
                let d = Decl { genvar: true, ..Decl::var(DataType::of(TypeKind::Implicit, line), names, false, line) };
                items.push(Item::Decl(d));
            }
            t::Item::Gates(g) => {
                let kind = g.kind.as_str().to_string();
                let strength = g.strength.as_ref().and_then(super::types::drive_strength);
                let delay = match &g.delay {
                    Some(d) => Some(self.delay(d)?),
                    None => None,
                };
                for gi in &g.insts {
                    let inst_name = gi.name.as_ref().map(|n| self.name(n, gi.loc));
                    let dims = match gi.dims.as_slice() {
                        [] => None,
                        [d] => Some(self.dim(d, gi.loc)?),
                        _ => return self.unsupported(gi.loc, "a multi-dimensional gate array"),
                    };
                    let mut terms = Vec::new();
                    for e in &gi.terms {
                        terms.push(self.expr(e)?);
                    }
                    items.push(Item::Gate { kind: kind.clone(), inst_name, dims, terms, strength, delay: delay.clone(), line: gi.loc });
                }
            }
            t::Item::Instances(i) => {
                if !self.checker_instances(i, items)? {
                    items.push(self.instances(i)?);
                }
            }
            // (a deferred assertion outside a procedure is in an always_comb of its own,
            // IEEE 1800-2017 16.4.3)
            t::Item::Assertion(a) if matches!(a.body, t::AssertBody::Immediate { deferred: Some(_), .. }) => {
                let body = self.deferred_assertion(a, a.label.as_ref())?;
                items.push(Item::Process { kind: ProcKind::AlwaysComb, body, line: a.loc });
            }
            t::Item::Assertion(a) if matches!(a.body, t::AssertBody::Immediate { .. }) => {
                return self.err(a.loc, "an immediate assertion outside a procedure (only deferred ones, `#0` or `final`)");
            }
            t::Item::Assertion(a) => {
                if let Some(a) = self.conc_assert(a)? {
                    items.push(Item::Assert(Box::new(a)));
                }
            }
            t::Item::ElabTask { name, args, loc } => {
                let mut v = Vec::new();
                for a in args {
                    v.push(match a {
                        t::Arg::Pos(None) => None,
                        t::Arg::Pos(Some(x)) => Some(self.arg(x)?),
                        t::Arg::Named(..) => return self.unsupported(*loc, "a named argument"),
                    });
                }
                if !matches!(name.as_str(), "$fatal" | "$error" | "$warning" | "$info") {
                    return self.err(*loc, format!("'{name}' is not an elaboration system task"));
                }
                items.push(Item::ElabTask { name: name.clone(), args: v, line: *loc });
            }
            t::Item::Property(_) | t::Item::Sequence(_) | t::Item::Let(_) | t::Item::Clocking(_) | t::Item::ClockingRef { .. } | t::Item::DefaultDisable(..) => {
                self.sva_item(it)?;
                if let t::Item::Clocking(c) = it {
                    if let Some(c) = self.clocking(c)? {
                        items.push(Item::Clocking(std::rc::Rc::new(c)));
                    }
                }
            }
            t::Item::Bind(b) => self.bind(b)?,
            other => return self.unsupported(item_loc(other), item_what(other)),
        }
        Ok(())
    }

    /// The step of a generate loop: the variable and its new value.
    fn gen_step(&mut self, s: &t::Stmt) -> Result<(String, Expr)> {
        let (lhs, rhs) = match &s.kind {
            t::StmtKind::Assign { lhs, op, timing: None, rhs } => {
                let r = self.expr(rhs)?;
                (lhs, match super::stmt::assign_binop(*op) {
                    None => r,
                    Some(b) => {
                        let t::ExprKind::Ident(n) = &lhs.kind else { return self.unsupported(s.loc, "this generate loop step") };
                        ExprKind::Binary(b, Box::new(ExprKind::Ident(n.clone()).into()), Box::new(r)).into()
                    }
                })
            }
            t::StmtKind::Expr(t::Expr { kind: t::ExprKind::IncDec { inc, e, .. }, .. }) => {
                let t::ExprKind::Ident(n) = &e.kind else { return self.unsupported(s.loc, "this generate loop step") };
                let op = if *inc { BinOp::Add } else { BinOp::Sub };
                (&**e, ExprKind::Binary(op, Box::new(ExprKind::Ident(n.clone()).into()), Box::new(ExprKind::Num(dec(1)).into())).into())
            }
            _ => return self.unsupported(s.loc, "this generate loop step"),
        };
        let t::ExprKind::Ident(n) = &lhs.kind else { return self.unsupported(s.loc, "this generate loop step") };
        Ok((self.name(n, lhs.loc), rhs))
    }

    /// Lower a generate loop.
    fn gen_for(&mut self, g: &t::GenFor, init_var: String) -> Result<Item> {
        let init = self.expr(&g.init)?;
        let cond = self.expr(&g.cond)?;
        let (step_var, step) = self.gen_step(&g.step)?;
        let (name, items) = self.gen_items(&g.body)?;
        Ok(Item::GenFor { init_var, init, cond, step_var, step, name, items, line: g.loc })
    }

    /// Lower module, interface or program instances.
    fn instances(&mut self, i: &t::Instances) -> Result<Item> {
        let module = i.module.clone();
        let mut params = Vec::new();
        if let Some(ps) = &i.params {
            for p in ps {
                params.push(match p {
                    t::ParamArg::Positional(e) => Conn::Positional(Some(self.expr(e)?)),
                    t::ParamArg::Empty => Conn::Positional(None),
                    t::ParamArg::Named(n, e) => Conn::Named(
                        self.name(n, i.loc),
                        match e {
                            Some(e) => Some(self.expr(e)?),
                            None => None,
                        },
                    ),
                });
            }
        }
        let mut insts = Vec::new();
        for x in &i.insts {
            let name = match &x.name {
                Some(n) => self.name(n, x.loc),
                None => {
                    self.unnamed += 1;
                    format!("${module}${}", self.unnamed)
                }
            };
            let dims = self.dims(&x.dims, x.loc)?;
            // (IEEE 1800-2017 23.3.2: by order or by name, not both)
            let by_order = x.conns.iter().any(|c| matches!(c, t::PortConn::Positional(_)));
            if by_order && x.conns.iter().any(|c| !matches!(c, t::PortConn::Positional(_))) {
                return self.err(x.loc, "port connections by order and by name are mixed");
            }
            let mut conns = Vec::new();
            for c in &x.conns {
                conns.push(match c {
                    t::PortConn::Positional(e) => Conn::Positional(match e {
                        Some(e) => Some(self.expr(e)?),
                        None => None,
                    }),
                    t::PortConn::Named(n, Some(e)) => Conn::Named(
                        n.clone(),
                        match e {
                            Some(e) => Some(self.expr(e)?),
                            None => None,
                        },
                    ),
                    t::PortConn::Named(n, None) => Conn::Named(n.clone(), Some(ExprKind::Ident(n.clone()).into())),
                    t::PortConn::Wildcard => Conn::Wildcard,
                });
            }
            insts.push(Instance { name, dims, conns, line: x.loc });
        }
        Ok(Item::Instances { module, params, insts, line: i.loc })
    }

    /// `bind` (IEEE 1800-2017 23.11) to a module or interface: its instance, kept for the
    /// end of the lowering (`lower_files`).
    pub(crate) fn bind(&mut self, b: &t::Bind) -> Result<()> {
        let t::ExprKind::Ident(target) = &b.target.kind else {
            return self.unsupported(b.loc, "a bind into one instance");
        };
        if !b.targets.is_empty() {
            return self.unsupported(b.loc, "a bind into a list of instances");
        }
        let inst = self.instances(&b.inst)?;
        self.binds.push((target.clone(), inst, self.file.clone(), b.loc));
        Ok(())
    }

    /// specparams and path delays are kept; conditions, edges and timing checks ignored.
    fn specify(&mut self, v: &[t::SpecifyItem], items: &mut Vec<Item>) -> Result<()> {
        for s in v {
            match s {
                t::SpecifyItem::Specparam(p) => {
                    let t::ParamKind::Value { ty, assigns } = &p.kind else {
                        return self.unsupported(p.loc, "a type specparam");
                    };
                    let pt = self.param_type(ty)?;
                    for d in assigns {
                        let mut p = self.param_assign(true, false, &pt, d)?;
                        p.spec = true;
                        items.push(Item::Param(Box::new(p)));
                    }
                }
                t::SpecifyItem::Path(p) => {
                    let mut srcs = Vec::new();
                    for e in &p.srcs {
                        spec_names(e, &mut srcs);
                    }
                    let mut dsts = Vec::new();
                    for e in &p.dsts {
                        spec_names(e, &mut dsts);
                    }
                    if p.data.is_some() {
                        dsts.truncate(1);
                    }
                    let delay = match &p.delays {
                        t::Delay::List(v) if v.len() > 3 => self.delay(&t::Delay::List(v[..3].to_vec()))?,
                        d => self.delay(d)?,
                    };
                    let whole = |v: &[t::Expr]| matches!(v, [t::Expr { kind: t::ExprKind::Ident(_), .. }]);
                    let parallel = !p.full && p.data.is_none() && whole(&p.srcs) && whole(&p.dsts);
                    items.push(Item::SpecPath { srcs, dsts, delay, parallel, line: p.loc });
                }
                t::SpecifyItem::TimingCheck { .. } | t::SpecifyItem::Pulse { .. } => {}
            }
        }
        Ok(())
    }

    /// A function or task.
    /// A function or task; `method`: of a class (its qualifiers are the class's business).
    pub(crate) fn subroutine_in(&mut self, s: &t::Subroutine, method: bool) -> Result<SubroutineDecl> {
        // (its typedefs, ports and variables stay inside)
        let saved_types = self.types.clone();
        let saved_vars = self.vars.clone();
        let nlocal = self.local_typedefs.len();
        let r = self.subroutine_here(s, method);
        self.local_typedefs.truncate(nlocal);
        self.types = saved_types;
        self.vars = saved_vars;
        r
    }

    /// An imported DPI function or task (IEEE 1800-2017 35.5): a subroutine whose body calls
    /// the C function (`Stmt::Foreign`).
    fn dpi_import(&mut self, d: &t::DpiDecl) -> Result<SubroutineDecl> {
        if d.spec != "DPI-C" && d.spec != "DPI" {
            return self.err(d.loc, format!("unknown foreign language \"{}\" (expected \"DPI-C\")", d.spec));
        }
        // (an imported subroutine has no static state: it may be called again before it
        // returns, IEEE 1800-2017 35.5.2)
        let mut proto = t::Subroutine { lifetime: Some(t::Lifetime::Automatic), body: Some((vec![], vec![])), ..d.proto.clone() };
        // (an open array of several dimensions, `int a[][]`, names the fixed-size array it is
        // given: its variable, never used, is a dynamic array of one)
        let mut open_dims = std::collections::HashMap::new();
        for p in proto.ports.iter_mut().flatten() {
            if p.dims.len() > 1 && p.dims.iter().all(|d| matches!(d, t::Dim::Unsized)) {
                open_dims.insert(p.name.clone(), p.dims.len() as u32);
                p.dims.truncate(1);
            }
        }
        let mut s = self.subroutine_in(&proto, false)?;
        let mut ports = Vec::new();
        for dc in s.decls.iter() {
            let Some(dir) = dc.dir else { continue };
            for n in &dc.names {
                let open = if matches!(n.heap, Some(HeapKind::Dynamic)) { open_dims.get(&n.name).copied().unwrap_or(1) } else { 0 };
                ports.push(ForeignPort { name: n.name.clone(), dir, ty: dc.ty.clone(), unpacked: !n.dims.is_empty(), open });
            }
        }
        // (the result's type as written: the subroutine's is a vector for a chandle)
        let ret = match (&d.proto.ret, &s.ret) {
            (Some(rt), Some(_)) if matches!(rt.kind, t::TypeKind::Chandle) => Some(std::rc::Rc::new(DataType::of(TypeKind::Chandle, rt.loc))),
            (_, Some(r)) => Some(std::rc::Rc::new(r.clone())),
            _ => None,
        };
        let ret = ret.map(|ty| ForeignPort { name: s.name.clone(), dir: Dir::Output, ty, unpacked: false, open: 0 });
        // (an open array output has the actual's size, 35.5.6.1: the actual goes in too)
        for dc in s.decls.iter_mut() {
            if dc.dir == Some(Dir::Output) && dc.names.iter().any(|n| n.heap.is_some()) {
                dc.dir = Some(Dir::Inout);
            }
        }
        // (IEEE 1800-2017 35.5.2: a pure function's result depends on its inputs alone)
        if d.property == Some(Kw::Pure) {
            if s.is_task {
                return self.err(d.loc, format!("imported task '{}' cannot be pure", s.name));
            }
            if let Some(p) = ports.iter().find(|p| p.dir != Dir::Input) {
                return self.err(d.loc, format!("pure imported function '{}' cannot have output or inout argument '{}'", s.name, p.name));
            }
        }
        let f = ForeignImport {
            c_name: d.c_name.clone().unwrap_or_else(|| s.name.clone()),
            is_task: s.is_task,
            pure: d.property == Some(Kw::Pure),
            context: d.property == Some(Kw::Context),
            ports,
            ret,
            line: d.loc,
        };
        s.body = Stmt::Foreign(std::rc::Rc::new(f));
        Ok(s)
    }

    /// Lower a function or task (`method`: of a class).
    fn subroutine_here(&mut self, s: &t::Subroutine, method: bool) -> Result<SubroutineDecl> {
        let line = s.loc;
        // `task port.name`: the body of the `extern` subroutine of the interface at `port`
        // (IEEE 1800-2017 25.7.4), named `port.name` here
        if let Some(port) = &s.iface {
            let mut name = s.name.clone();
            name.name = format!("{port}.{}", s.name.name);
            let plain = t::Subroutine { iface: None, name, ..s.clone() };
            return self.subroutine_here(&plain, method);
        }
        // `extern [forkjoin]` in an interface: a prototype whose body a connected module gives
        if s.quals.contains(&Kw::Extern) && !method {
            if s.body.is_some() {
                return self.err(s.loc, "an `extern` task or function has no body here");
            }
            let quals = s.quals.iter().copied().filter(|q| !matches!(q, Kw::Extern | Kw::Forkjoin)).collect();
            let forkjoin = s.quals.contains(&Kw::Forkjoin);
            if forkjoin && !s.is_task {
                return self.err(s.loc, "only a task can be `extern forkjoin`");
            }
            let proto = t::Subroutine { quals, body: Some((vec![], vec![])), ..s.clone() };
            let mut d = self.subroutine_here(&proto, method)?;
            d.body = Stmt::Exported { forkjoin };
            return Ok(d);
        }
        if !s.quals.is_empty() && !method {
            return self.unsupported(s.loc, "a qualified subroutine (class method)");
        }
        if !s.name.scopes.is_empty() {
            return self.unsupported(s.loc, "an out-of-class method body");
        }
        let Some((body_items, body_stmts)) = &s.body else {
            return self.unsupported(s.loc, "a subroutine prototype");
        };
        let is_task = s.is_task;
        // without its own lifetime: the module's or package's default (IEEE 1800-2017 6.21)
        let automatic = match s.lifetime {
            Some(l) => l == t::Lifetime::Automatic,
            None => self.default_automatic,
        };
        // the return type, and the type the lowering knows the result variable by (none for a
        // builtin type with at most one range)
        // (None: a task or a void function; a function without a return type: a scalar)
        let mut ret = (!is_task).then(|| DataType::int(t::IntKw::Logic, None, vec![], s.loc));
        let mut ret_var = false;
        if let Some(rt) = &s.ret {
            if matches!(rt.kind, t::TypeKind::Struct(_) | t::TypeKind::Enum(_) | t::TypeKind::Named(_)) {
                ret = Some(self.data_type_req(rt)?);
                ret_var = true;
            } else {
                let int = |k: t::IntKw| DataType::int(k, rt.signed.filter(|s| !s), vec![], rt.loc);
                let vector = |k: t::IntKw| DataType::int(k, rt.signed.filter(|s| *s), vec![], rt.loc);
                ret = match &rt.kind {
                    t::TypeKind::Void => None,
                    t::TypeKind::Implicit | t::TypeKind::Int(t::IntKw::Logic | t::IntKw::Reg) => Some(vector(t::IntKw::Logic)),
                    t::TypeKind::Int(t::IntKw::Bit) => Some(vector(t::IntKw::Bit)),
                    t::TypeKind::Int(k @ (t::IntKw::Integer | t::IntKw::Int | t::IntKw::Byte | t::IntKw::Shortint | t::IntKw::Longint)) => Some(int(*k)),
                    t::TypeKind::Int(t::IntKw::Time) => Some(DataType::int(t::IntKw::Time, rt.signed.filter(|s| *s), vec![], rt.loc)),
                    t::TypeKind::Real(k) => Some(DataType::of(TypeKind::Real(*k), rt.loc)),
                    t::TypeKind::String => Some(DataType::of(TypeKind::String, rt.loc)),
                    // a chandle: a 64-bit 2-state value (see `decl_head`)
                    t::TypeKind::Chandle => Some(DataType::int(t::IntKw::Bit, rt.signed.filter(|s| *s), vec![(super::types::num(63), super::types::num(0))], rt.loc)),
                    _ => return self.unsupported(rt.loc, "this return type"),
                };
                if !rt.packed.is_empty() {
                    match &mut ret {
                        Some(DataType { kind: TypeKind::Int(t::IntKw::Logic | t::IntKw::Bit), packed, .. }) if packed.is_empty() => {
                            *packed = self.dims(&rt.packed, rt.loc)?;
                        }
                        _ => return self.err(rt.loc, "packed dimensions after a return type that has a width"),
                    }
                    ret_var = rt.packed.len() > 1;
                }
            }
        }
        let name = if method && s.name.name == "new" { s.name.name.clone() } else { self.name(&s.name.name, s.name.loc) };
        // the function's own name is its result variable
        self.decl_var = ret_var;
        self.declare_var(&name);
        let mut decls = Vec::new();
        // `ref` ports: passed in and out (`Inout`), checked by the compiler; `const ref`: in
        let mut refs = Vec::new();
        if let Some(ports) = &s.ports {
            let mut cur: Option<Decl> = None;
            let mut cur_ref = false;
            for (i, p) in ports.iter().enumerate() {
                if p.dir.is_some() || p.ty.is_some() || p.var || cur.is_none() {
                    let dir = match p.dir {
                        Some(t::Dir::Ref) => {
                            cur_ref = true;
                            Some(Dir::Inout)
                        }
                        Some(t::Dir::ConstRef) => {
                            cur_ref = false;
                            Some(Dir::Input)
                        }
                        Some(d) => {
                            cur_ref = false;
                            Some(self.dir(d, p.loc)?)
                        }
                        None => Some(cur.as_ref().and_then(|c| c.dir).unwrap_or(Dir::Input)),
                    };
                    let implicit = t::DataType { kind: t::TypeKind::Implicit, signed: None, packed: vec![], loc: p.loc };
                    let mut d = self.decl_head(dir, None, p.var, p.ty.as_ref().unwrap_or(&implicit), None, None, p.loc)?;
                    if !d.explicit_kind {
                        d.is_net = false;
                    }
                    cur = Some(d);
                }
                // (a port of a prototype without a name: one no source text can name)
                let n = if p.name.is_empty() { format!("arg#{}", i + 1) } else { self.name(&p.name, p.loc) };
                if cur_ref {
                    refs.push(n.clone());
                }
                let (dims, heap) = self.declarator_dims(&p.dims, p.loc)?;
                self.declare_var(&n);
                let init = match &p.default {
                    Some(e) => Some(self.expr(e)?),
                    None => None,
                };
                let mut d = cur.clone().unwrap();
                d.names = vec![Declarator { name: n, dims, heap, inner: vec![], init, line: p.loc }];
                decls.push(d);
            }
        }
        // declarations (also non-ANSI ports) and statements, in source order
        let mut params = Vec::new();
        let mut typedefs = Vec::new();
        for it in body_items {
            let (dir, net, var, ty, dl, loc) = match it {
                t::Item::Port(p) => (Some(self.dir(p.dir, p.loc)?), p.net, p.var, &p.ty, &p.decls, p.loc),
                t::Item::Var(v) => (None, None, v.var, &v.ty, &v.decls, v.loc),
                t::Item::Param(_) => {
                    for p in self.local_params(it)? {
                        params.extend(p.ty.iter().flat_map(|t| t.enums_vec()).map(LocalConst::Enum));
                        params.push(LocalConst::Param(Box::new(p)));
                    }
                    continue;
                }
                // (an enum's constants: constants of the subroutine)
                t::Item::Typedef(td) => {
                    self.typedef(td, &[])?;
                    for td in std::mem::take(&mut self.new_typedefs) {
                        params.extend(td.ty.enums_vec().into_iter().map(LocalConst::Enum));
                        self.local_typedefs.push(td.clone());
                        typedefs.push(td);
                    }
                    continue;
                }
                other => return self.unsupported(item_loc(other), &format!("{} in a subroutine", item_what(other))),
            };
            let mut d = self.decl_head(dir, net, var, ty, None, None, loc)?;
            if !d.explicit_kind {
                d.is_net = false;
            }
            d.names = self.declarators(dl)?;
            // (`automatic` in a static subroutine: initialized at each call)
            d.automatic = !automatic && matches!(it, t::Item::Var(v) if v.lifetime == Some(t::Lifetime::Automatic));
            // (declared `static`: in an automatic subroutine, one variable for all calls; a
            // method is made automatic later)
            d.static_ = matches!(it, t::Item::Var(v) if v.lifetime == Some(t::Lifetime::Static));
            d.konst = matches!(it, t::Item::Var(v) if v.const_);
            params.extend(d.ty.enums_vec().into_iter().map(LocalConst::Enum));
            decls.push(d);
        }
        let mut stmts = Vec::new();
        self.in_subroutine = true;
        let saved_fn = std::mem::replace(&mut self.in_function, !is_task);
        let nlocals = self.wild.locals.len();
        self.wild.locals.push(name.clone());
        self.wild.locals.extend(decls.iter().flat_map(|d| d.names.iter().map(|n| n.name.clone())));
        self.wild.locals.extend(params.iter().flat_map(LocalConst::names));
        let r = body_stmts.iter().try_for_each(|st| {
            stmts.push(self.stmt(st)?);
            Ok(())
        });
        self.wild.locals.truncate(nlocals);
        self.in_function = saved_fn;
        self.in_subroutine = false;
        r?;
        let body = if stmts.len() == 1 { stmts.pop().unwrap() } else { Stmt::Block { name: None, decls: vec![], imports: vec![], params: vec![], typedefs: vec![], stmts, fork: None } };
        let written = decls.clone();
        let (decls, scalar_vec_ports) = super::merge_port_types(decls);
        let decls_written = if decls.len() != written.len() || decls.iter().zip(&written).any(|(a, b)| a.names.len() != b.names.len()) { written } else { Vec::new() };

        Ok(SubroutineDecl { name, is_task, automatic, ret, decls, refs, scalar_vec_ports, decls_written, params, typedefs, body, line })
    }
}

/// The names in a specify path terminal (outside brackets).
fn spec_names(e: &t::Expr, out: &mut Vec<String>) {
    match &e.kind {
        t::ExprKind::Ident(n) => out.push(n.clone()),
        t::ExprKind::Index(a, _) | t::ExprKind::Range(a, ..) => spec_names(a, out),
        t::ExprKind::Member(a, m) => {
            spec_names(a, out);
            out.push(m.clone());
        }
        _ => {}
    }
}
