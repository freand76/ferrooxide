//! Statements, with the expansions the compiler expects: foreach as nested for loops,
//! `case inside` as `case (1'b1)`, unique/priority checks, `@(e iff g)`, `x++`, compound
//! assignments.

use super::{item_loc, item_what, Lower};
use crate::ast::*;

use crate::syntax::kw::Kw;
use crate::syntax::tree as t;
use crate::Result;

pub(crate) fn assign_binop(op: t::AssignOp) -> Option<BinOp> {
    use t::AssignOp as A;
    Some(match op {
        A::Eq => return None,
        A::Add => BinOp::Add,
        A::Sub => BinOp::Sub,
        A::Mul => BinOp::Mul,
        A::Div => BinOp::Div,
        A::Mod => BinOp::Mod,
        A::And => BinOp::And,
        A::Or => BinOp::Or,
        A::Xor => BinOp::Xor,
        A::Shl => BinOp::Shl,
        A::Shr => BinOp::Shr,
        A::AShl => BinOp::AShl,
        A::AShr => BinOp::AShr,
    })
}

/// Whether evaluating an expression assigns something (an increment in it).
pub(crate) fn side_effects(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::IncDec { .. } | ExprKind::AssignExpr { .. } => true,
        ExprKind::Index(a, b) | ExprKind::Binary(_, a, b) => side_effects(a) || side_effects(b),
        ExprKind::Range(a, b, c) | ExprKind::IndexedRange(a, b, c, _) | ExprKind::Cond(a, b, c) => side_effects(a) || side_effects(b) || side_effects(c),
        ExprKind::Unary(_, a) | ExprKind::Cast(_, a) | ExprKind::Member(a, _) => side_effects(a),
        ExprKind::Concat(v) | ExprKind::Call(_, v) | ExprKind::SysCall(_, v) | ExprKind::StaticCall(_, _, v) => v.iter().any(side_effects),
        _ => false,
    }
}

/// A syntax-tree expression that changes a variable (`i++`, `(a = b)`).
pub(crate) fn syn_side_effects(e: &t::Expr) -> bool {
    use t::ExprKind as K;
    match &e.kind {
        K::IncDec { .. } | K::Assign(..) => true,
        K::Index(a, b) | K::Binary(_, a, b) => syn_side_effects(a) || syn_side_effects(b),
        K::Range(a, _, b, c) | K::Cond(a, b, c) => syn_side_effects(a) || syn_side_effects(b) || syn_side_effects(c),
        K::Unary(_, a) | K::Member(a, _) => syn_side_effects(a),
        K::Call { args, .. } | K::SysCall { args, .. } => args.iter().any(|x| matches!(x, t::Arg::Pos(Some(e)) | t::Arg::Named(_, Some(e)) if syn_side_effects(e))),
        _ => false,
    }
}

fn block(stmts: Vec<Stmt>) -> Stmt {
    Stmt::Block { name: None, decls: vec![], imports: vec![], params: vec![], typedefs: vec![], stmts, fork: None }
}

impl Lower {
    /// An immediate assertion (IEEE 1800-2017 16.3): `assert`/`assume` run the pass action
    /// when the expression is true, else the fail action (by default `$error`). `cover` does
    /// nothing, as in the reference (ICARUS_NOTES 11). A label names a scope around it (for
    /// `%m`).
    fn immediate_assertion(&mut self, a: &t::Assertion, label: Option<&String>) -> Result<Stmt> {
        let line = a.loc;
        let expr = match &a.body {
            t::AssertBody::Immediate { deferred: None, expr } => expr,
            t::AssertBody::Immediate { deferred: Some(_), .. } => return self.deferred_assertion(a, label),
            _ => return self.unsupported(a.loc, "a concurrent assertion inside a procedure"),
        };
        if a.kind == t::AssertKind::Restrict {
            return self.unsupported(a.loc, "an immediate restrict");
        }
        if a.kind == t::AssertKind::Cover {
            return Ok(Stmt::Null);
        }
        let cond = self.expr(expr)?;
        let pass = match &a.action.pass {
            Some(st) => self.stmt(st)?,
            None => Stmt::Null,
        };
        let fail = match &a.action.fail {
            Some(st) => Some(self.stmt(st)?),
            None => Some(Stmt::SysTask { name: "$error".into(), args: Vec::new(), line }),
        };
        let st = Stmt::If { cond, then_s: Box::new(pass), else_s: fail.map(Box::new), line };
        Ok(match label {
            Some(l) => Stmt::Block { name: Some(self.name(l, a.loc)), decls: vec![], imports: vec![], params: vec![], typedefs: vec![], stmts: vec![st], fork: None },
            None => st,
        })
    }

    /// A deferred immediate assertion (IEEE 1800-2017 16.4): `assert #0 (e)`, `assert final
    /// (e)`; the default fail action is `$error`, `cover` has a pass action only.
    pub(crate) fn deferred_assertion(&mut self, a: &t::Assertion, label: Option<&String>) -> Result<Stmt> {
        let line = a.loc;
        let t::AssertBody::Immediate { deferred: Some(k), expr } = &a.body else { unreachable!() };
        if a.kind == t::AssertKind::Restrict {
            return self.err(a.loc, "`restrict` takes a property");
        }
        let cover = a.kind == t::AssertKind::Cover;
        let cond = self.expr(expr)?;
        let pass = match &a.action.pass {
            Some(st) => self.stmt(st)?,
            None => Stmt::Null,
        };
        let fail = match &a.action.fail {
            Some(st) => self.stmt(st)?,
            None if cover => Stmt::Null,
            None => Stmt::SysTask { name: "$error".into(), args: Vec::new(), line },
        };
        let st = Stmt::Deferred { final_: *k == t::Deferral::Final, cover, cond, pass: Box::new(pass), fail: Box::new(fail), line };
        Ok(match label {
            Some(l) => Stmt::Block { name: Some(self.name(l, a.loc)), decls: vec![], imports: vec![], params: vec![], typedefs: vec![], stmts: vec![st], fork: None },
            None => st,
        })
    }

    /// `import P::*;` / `import P::x;` in a block: the package's types and variables become
    /// visible here (over those of enclosing scopes); returns the block's imports for the
    /// compiler (`P`: all names of P, `P::x`: one name).
    fn block_import(&mut self, v: &[t::Import]) -> Result<Vec<String>> {
        let mut out = Vec::new();
        for im in v {
            let Some(p) = self.packages.get(&im.package).cloned() else {
                return self.err(im.loc, format!("unknown package '{}'", im.package));
            };
            if !p.exports.is_empty() {
                return self.unsupported(im.loc, "an import in a block of a package that exports names");
            }
            self.use_package(&im.package);
            match &im.name {
                None => {
                    for (k, t) in &p.types {
                        self.types.insert(k.clone(), t.clone());
                    }
                    for (k, t) in &p.vars {
                        self.vars.insert(k.clone(), t.clone());
                    }
                    out.push(im.package.clone());
                }
                Some(n) => {
                    if !(p.names.contains(n) || p.types.contains_key(n) || p.vars.contains_key(n) || p.funcs.contains(n)) {
                        return self.err(im.loc, format!("'{n}' is not declared in package '{}'", im.package));
                    }
                    if let Some(t) = p.types.get(n) {
                        self.types.insert(n.clone(), t.clone());
                    }
                    if let Some(t) = p.vars.get(n) {
                        self.vars.insert(n.clone(), t.clone());
                    }
                    out.push(format!("{}::{n}", im.package));
                }
            }
        }
        Ok(out)
    }

    /// The parameters of a `parameter`/`localparam` item in a block or subroutine (a
    /// `parameter` can be changed by a `defparam`).
    pub(crate) fn local_params(&mut self, it: &t::Item) -> Result<Vec<ParamDecl>> {
        let t::Item::Param(p) = it else { return Ok(vec![]) };
        if matches!(p.kind, t::ParamKind::Type { .. }) {
            return self.unsupported(p.loc, "a type parameter here");
        }
        let mut v = Vec::new();
        self.module_item(it, &[], &mut v)?;
        let mut out = Vec::new();
        for x in v {
            match x {
                Item::Param(mut q) => {
                    q.local = p.kw != Some(Kw::Parameter);
                    out.push(q);
                }
                _ => return self.unsupported(p.loc, "this parameter here"),
            }
        }
        Ok(out)
    }

    /// The declarations of a block (no directions).
    pub(crate) fn block_decls(&mut self, v: &[t::Item]) -> Result<(Vec<Decl>, Vec<ParamDecl>, Vec<std::rc::Rc<Typedef>>)> {
        let mut decls = Vec::new();
        let mut params = Vec::new();
        let mut typedefs = Vec::new();
        for it in v {
            let (net, var, ty, dl, strength, delay, loc) = match it {
                t::Item::Var(v) => {
                    (None, v.var, &v.ty, &v.decls, None, None, v.loc)
                }
                t::Item::Net(n) if n.user.is_none() => (n.net, false, &n.ty, &n.decls, n.strength.as_ref(), n.delay.as_ref(), n.loc),
                t::Item::Param(_) => {
                    params.extend(self.local_params(it)?);
                    continue;
                }
                // (handled by the block)
                t::Item::Import(..) => continue,
                // a typedef: a type name in the rest of the block (enum constants would be
                // the block's names)
                t::Item::Typedef(td @ t::Typedef::Type { ty, loc, .. }) => {
                    if matches!(ty.kind, t::TypeKind::Enum(_)) {
                        return self.unsupported(*loc, "an enum typedef in a block");
                    }
                    self.typedef(td, &[])?;
                    typedefs.append(&mut self.new_typedefs);
                    continue;
                }
                other => return self.unsupported(item_loc(other), &format!("{} in a block", item_what(other))),
            };
            let mut d = self.decl_head(None, net, var, ty, strength, delay, loc)?;
            if !d.explicit_kind {
                d.is_net = false;
            }
            d.names = self.declarators(dl)?;
            self.member_defaults(&mut d, loc)?;
            d.automatic = matches!(it, t::Item::Var(v) if v.lifetime == Some(t::Lifetime::Automatic));
            d.static_ = matches!(it, t::Item::Var(v) if v.lifetime == Some(t::Lifetime::Static));
            d.konst = matches!(it, t::Item::Var(v) if v.const_);
            decls.push(d);
        }
        Ok((decls, params, typedefs))
    }

    pub(crate) fn stmt(&mut self, s: &t::Stmt) -> Result<Stmt> {
        let line = s.loc;
        if s.label.is_some() && !matches!(s.kind, t::StmtKind::Block { .. } | t::StmtKind::Assertion(_)) {
            return self.unsupported(s.loc, "a statement label");
        }
        Ok(match &s.kind {
            t::StmtKind::Null => Stmt::Null,
            t::StmtKind::Block { fork, name, decls, stmts } => {
                // (IEEE 1800-2017 13.4.4: a function may only start processes that it does
                // not wait for)
                if self.in_function && matches!(fork, Some(t::Join::All | t::Join::Any)) {
                    return self.err(s.loc, "a function can contain only fork-join_none");
                }
                let name = match (name, &s.label) {
                    (Some(n), _) | (None, Some(n)) => Some(self.name(n, s.loc)),
                    _ => None,
                };
                // `import` in the block: the package's types and variables are visible in it
                // (and its typedefs only in it); its variables are visible only in it too
                let saved = decls.iter().any(|d| matches!(d, t::Item::Import(..) | t::Item::Typedef(_))).then(|| self.types.clone());
                let saved_vars = (!decls.is_empty()).then(|| self.vars.clone());
                let mut imports = Vec::new();
                for d in decls {
                    if let t::Item::Import(v, _) = d {
                        imports.extend(self.block_import(v)?);
                    }
                }
                let (decls, params, typedefs) = self.block_decls(decls)?;
                let nlocals = self.wild.locals.len();
                self.wild.locals.extend(decls.iter().flat_map(|d| d.names.iter().map(|n| n.name.clone())));
                self.wild.locals.extend(params.iter().map(|p| p.name.clone()));
                let mut v = Vec::new();
                let r = stmts.iter().try_for_each(|st| {
                    v.push(self.stmt(st)?);
                    Ok(())
                });
                self.wild.locals.truncate(nlocals);
                r?;
                if let Some(types) = saved {
                    self.types = types;
                }
                if let Some(vars) = saved_vars {
                    self.vars = vars;
                }
                let fork = fork.map(|j| match j {
                    t::Join::All => Join::All,
                    t::Join::Any => Join::Any,
                    t::Join::None => Join::None,
                });
                Stmt::Block { name, decls, imports, params, typedefs, stmts: v, fork }
            }
            t::StmtKind::Timed { timing, body } => match timing {
                t::Timing::Delay(d) => {
                    let d = self.delay(d)?;
                    let body = self.stmt(body)?;
                    Stmt::Timed { timing: Timing::Delay(d), body: Box::new(body), line }
                }
                t::Timing::Event(ec) => {
                    let (ec, guard) = self.event_ctl_iff(ec, s.loc)?;
                    let body = self.stmt(body)?;
                    let Some(g) = guard else {
                        return Ok(Stmt::Timed { timing: Timing::Event(ec), body: Box::new(body), line });
                    };
                    // @(e iff g) s: wait again while g is false when e happens
                    let again = Stmt::While {
                        cond: ExprKind::Unary(UnOp::LNot, Box::new(g)).into(),
                        body: Box::new(Stmt::Timed { timing: Timing::Event(ec.clone()), body: Box::new(Stmt::Null), line }),
                        line,
                    };
                    Stmt::Timed { timing: Timing::Event(ec), body: Box::new(block(vec![again, body])), line }
                }
                t::Timing::Cycle(_) => return self.unsupported(s.loc, "a cycle delay"),
                t::Timing::Repeat(..) => return self.unsupported(s.loc, "repeat as a statement's timing control"),
            },
            t::StmtKind::Trigger { nonblocking, timing: None, target } => {
                let target = match self.dotted(target)? {
                    // `-> obj.e`: an event property of a handle
                    Some(p) if p.contains('.') && self.is_class_var(p.split('.').next().unwrap()) => self.expr(target)?,
                    Some(p) if p.contains('.') => Expr::new(ExprKind::Hier(p.split('.').map(String::from).collect()), line),
                    Some(p) => Expr::new(ExprKind::Ident(p), line),
                    // `-> P::e`: an event of a package; `-> a.g[1].e`: through an indexed
                    // scope; `-> obj.e`: an event property
                    None => self.expr(target)?,
                };
                Stmt::Trigger { target, nonblocking: *nonblocking, line }
            }
            t::StmtKind::Trigger { .. } => return self.unsupported(s.loc, "a nonblocking event trigger with a delay or event control"),
            t::StmtKind::If { qual, cond, then_, else_ } => {
                if matches!(cond.kind, t::ExprKind::Matches(..) | t::ExprKind::TripleAnd(..)) {
                    if qual.is_some() {
                        return self.unsupported(cond.loc, "a pattern-matching condition in a unique or priority if");
                    }
                    return self.if_matches(cond, then_, else_.as_deref(), s.loc);
                }
                let cond = self.expr(cond)?;
                let then_s = Box::new(self.stmt(then_)?);
                let else_s = match else_ {
                    Some(e) => Some(Box::new(self.stmt(e)?)),
                    None => None,
                };
                let mut st = Stmt::If { cond, then_s, else_s, line };
                if matches!(qual, Some(Kw::Unique | Kw::Priority)) {
                    // an if / else-if chain without a final else (IEEE 1800 12.4.2)
                    fn last_else(s: &mut Stmt, line: Loc) {
                        if let Stmt::If { else_s, .. } = s {
                            match else_s {
                                None => *else_s = Some(Box::new(Stmt::SysTask { name: "$__unhandled_if".into(), args: Vec::new(), line })),
                                Some(e) => last_else(e, line),
                            }
                        }
                    }
                    last_else(&mut st, line);
                }
                st
            }
            t::StmtKind::Case { qual, kw, expr, mode, items } => {
                let kind = match kw {
                    t::CaseKw::Case => CaseKind::Case,
                    t::CaseKw::Casez => CaseKind::CaseZ,
                    t::CaseKw::Casex => CaseKind::CaseX,
                };
                let mut e = self.expr(expr)?;
                let sel = match mode {
                    t::CaseMode::Normal => None,
                    t::CaseMode::Inside if kind == CaseKind::Case => {
                        // an item matches when `e inside {item}`: `case (1'b1)` with the tests
                        let one = ExprKind::Num(Number { size: Some(1), signed: false, base: 2, based: true, digits: "1".into(), fill: false });
                        Some(std::mem::replace(&mut e, one.into()))
                    }
                    t::CaseMode::Inside => return self.unsupported(s.loc, "casez/casex inside"),
                    t::CaseMode::Matches => {
                        if *qual == Some(Kw::Unique) || *qual == Some(Kw::Unique0) {
                            return self.unsupported(s.loc, "unique case matches");
                        }
                        return self.case_matches(kind, *qual, expr, items, s.loc);
                    }
                };
                let mut arms = Vec::new();
                let mut default = None;
                for it in items {
                    if it.labels.is_empty() {
                        default = Some(Box::new(self.stmt(&it.body)?));
                        continue;
                    }
                    let mut labels = Vec::new();
                    for l in &it.labels {
                        labels.push(match (&sel, l) {
                            (Some(e), l) => self.set_item(e, l)?,
                            (None, t::ValueRange::Value(v)) => self.expr(v)?,
                            (None, t::ValueRange::Range(..)) => return self.unsupported(it.loc, "a range label outside case inside"),
                        });
                    }
                    let st = self.stmt(&it.body)?;
                    arms.push((labels, st));
                }
                // a value no item matches is reported at run time (not for unique0)
                if matches!(qual, Some(Kw::Unique | Kw::Priority)) && default.is_none() {
                    default = Some(Box::new(Stmt::SysTask { name: "$__unhandled_case".into(), args: Vec::new(), line }));
                }
                Stmt::Case { kind, expr: e, arms, default, line }
            }
            t::StmtKind::For { init, cond, step, body } => {
                let mut decls: Vec<Decl> = Vec::new();
                let mut inits = Vec::new();
                for fi in init {
                    match fi {
                        t::ForInit::Decl { var, ty, name, init, loc } => {
                            // (loop variables are automatic, IEEE 1800-2017 12.7.1)
                            if let Some(ty) = ty {
                                let mut d = self.decl_head(None, None, *var, ty, None, None, *loc)?;
                                d.names.clear();
                                d.automatic = true;
                                decls.push(d);
                            } else if *var {
                                let ty = t::DataType { kind: t::TypeKind::Implicit, signed: None, packed: vec![], loc: *loc };
                                let mut d = self.decl_head(None, None, true, &ty, None, None, *loc)?;
                                d.names.clear();
                                d.automatic = true;
                                decls.push(d);
                            }
                            let name = self.name(name, *loc);
                            // (kept to the end of the enclosing block: at worst a use of
                            // an imported name goes unchecked)
                            self.wild.locals.push(name.clone());
                            let v = self.expr(init)?;
                            let Some(d) = decls.last_mut() else { return self.unsupported(*loc, "this for-loop initialization") };
                            d.names.push(Declarator { name: name.clone(), dims: vec![], heap: None, inner: vec![], init: None, line: *loc });
                            inits.push(Stmt::Assign { lhs: ExprKind::Ident(name).into(), rhs: v, nonblocking: false, timing: None, line: *loc });
                        }
                        t::ForInit::Assign(st) => inits.push(self.simple_assign(st)?),
                    }
                }
                let cond = match cond {
                    Some(c) => self.expr(c)?,
                    None => ExprKind::Num(dec(1)).into(),
                };
                let mut steps = Vec::new();
                for st in step {
                    steps.push(self.simple_assign(st)?);
                }
                let body = self.stmt(body)?;
                let one = |mut v: Vec<Stmt>| if v.len() == 1 { v.pop().unwrap() } else { block(v) };
                let f = Stmt::For { init: Box::new(one(inits)), cond, step: Box::new(one(steps)), body: Box::new(body), line };
                if decls.is_empty() {
                    f
                } else {
                    Stmt::Block { name: None, decls, imports: vec![], params: vec![], typedefs: vec![], stmts: vec![f], fork: None }
                }
            }
            t::StmtKind::Foreach { array, vars, body } => self.foreach(array, vars, body, s.loc)?,
            t::StmtKind::While { cond, body } => {
                let cond = self.expr(cond)?;
                Stmt::While { cond, body: Box::new(self.stmt(body)?), line }
            }
            t::StmtKind::DoWhile { body, cond } => {
                let body = Box::new(self.stmt(body)?);
                let cond = self.expr(cond)?;
                Stmt::DoWhile { cond, body, line }
            }
            t::StmtKind::Repeat { count, body } => {
                let count = self.expr(count)?;
                Stmt::Repeat { count, body: Box::new(self.stmt(body)?), line }
            }
            t::StmtKind::Forever(b) => Stmt::Forever { body: Box::new(self.stmt(b)?), line },
            t::StmtKind::Wait { cond, body } => {
                let cond = self.expr(cond)?;
                Stmt::Wait { cond, body: Box::new(self.stmt(body)?), line }
            }
            t::StmtKind::ProcCont { kw, lhs, rhs } => {
                let lhs = self.lvalue(lhs)?;
                let rhs = match rhs {
                    Some(r) if matches!(kw, Kw::Force | Kw::Assign) => Some(self.expr(r)?),
                    _ => None,
                };
                Stmt::Force { lhs, rhs, line }
            }
            t::StmtKind::Disable(e) => {
                let Some(p) = self.dotted(e)? else { return self.unsupported(s.loc, "this disable target") };
                Stmt::Disable { name: p, line }
            }
            t::StmtKind::DisableFork => Stmt::Disable { name: "fork".into(), line },
            t::StmtKind::Return(v) => {
                let value = match v {
                    Some(e) => Some(self.expr(e)?),
                    None => None,
                };
                Stmt::Return { value, line }
            }
            t::StmtKind::Break => Stmt::Break { line },
            t::StmtKind::Continue => Stmt::Continue { line },
            t::StmtKind::Expr(e) => self.expr_stmt(e, s.loc)?,
            t::StmtKind::Assign { .. } | t::StmtKind::NonBlocking { .. } => {
                // (the old parser read a statement's leading name twice: segments too)
                let lhs = match &s.kind {
                    t::StmtKind::Assign { lhs, .. } | t::StmtKind::NonBlocking { lhs, .. } => lhs,
                    _ => unreachable!(),
                };
                if !matches!(lhs.kind, t::ExprKind::Concat(_)) {
                    self.hier_path(lhs)?;
                }
                self.simple_assign(s)?
            }
            t::StmtKind::WaitFork => Stmt::WaitFork { line },
            t::StmtKind::WaitOrder { .. } => return self.unsupported(s.loc, "wait_order"),
            t::StmtKind::RandCase(arms) => self.randcase(arms, line)?,
            t::StmtKind::RandSequence { start, prods } => self.randsequence(start.as_ref(), prods, s.loc)?,
            t::StmtKind::Assertion(a) => self.immediate_assertion(a, s.label.as_ref().or(a.label.as_ref()))?,
            // `expect(e);` in Verilog code: a call of a task named `expect`
            t::StmtKind::Expect { prop: t::Prop::Expr(e), action } if action.pass.is_none() && action.fail.is_none() => {
                let e = self.arg(e)?;
                Stmt::TaskCall { name: self.name("expect", s.loc), args: vec![e], line }
            }
            t::StmtKind::Expect { .. } => return self.unsupported(s.loc, "expect"),
            t::StmtKind::Item(_) => return self.unsupported(s.loc, "a declaration in a statement"),
        })
    }

    /// An expression used as a statement: a task call, `x++`.
    fn expr_stmt(&mut self, e: &t::Expr, loc: t::Loc) -> Result<Stmt> {
        let line = loc;
        match &e.kind {
            // (IEEE 1800-2017 20.14.2: no coverage is kept, there is no database to name or load)
            t::ExprKind::SysCall { name, args, .. } if matches!(name.as_str(), "$set_coverage_db_name" | "$load_coverage_db") => {
                if args.len() != 1 {
                    return self.err(loc, format!("{name} takes one argument"));
                }
                Ok(Stmt::Null)
            }
            // (a coverage function called as a task: its result discarded)
            t::ExprKind::SysCall { name, .. } if super::expr::COVERAGE_FUNCS.iter().any(|f| f.0 == name) => {
                self.expr(e)?;
                Ok(Stmt::Null)
            }
            t::ExprKind::SysCall { name, args, .. } => {
                let mut v = Vec::new();
                for a in args {
                    v.push(match a {
                        t::Arg::Pos(None) => None,
                        t::Arg::Pos(Some(x)) => Some(self.arg(x)?),
                        t::Arg::Named(..) => return self.unsupported(loc, "a named argument"),
                    });
                }
                Ok(Stmt::SysTask { name: name.clone(), args: v, line })
            }
            t::ExprKind::IncDec { .. } => {
                if let t::ExprKind::IncDec { prefix: false, e: x, .. } = &e.kind {
                    if !matches!(x.kind, t::ExprKind::Concat(_)) {
                        self.hier_path(x)?;
                    }
                }
                self.simple_assign(&t::Stmt { kind: t::StmtKind::Expr(e.clone()), label: None, loc })
            }
            // `obj.randomize();`: its value is not used
            t::ExprKind::Call { func, .. } if Self::randomize_form(func).is_some() => Ok(Stmt::Discard { e: self.expr(e)?, line }),
            t::ExprKind::Call { with_: None, .. } | t::ExprKind::Member(..) if self.class_call(e) || self.nested_call(e) => match self.expr(e)?.kind {
                ExprKind::MethodCall(obj, name, args) => Ok(Stmt::MethodCall { obj: *obj, name, args, line }),
                ExprKind::Member(obj, name) => Ok(Stmt::MethodCall { obj: *obj, name, args: vec![], line }),
                _ => self.unsupported(loc, "this expression as a statement"),
            },
            t::ExprKind::Call { with_: None, .. } | t::ExprKind::Scoped(..) if self.class_scoped(e) => match self.expr(e)?.kind {
                ExprKind::StaticCall(class, name, args) => Ok(Stmt::StaticCall { class, name, args, line }),
                _ => self.unsupported(loc, "this expression as a statement"),
            },
            // `q.sort with (e);`: an array method with `with` called for its effect
            t::ExprKind::Call { with_: Some(_), .. } => Ok(Stmt::Discard { e: self.expr(e)?, line }),
            t::ExprKind::Call { func, args, with_: None, .. } => {
                let name = self.task_name(func, loc)?;
                let args = self.call_args(args)?;
                Ok(Stmt::TaskCall { name, args, line })
            }
            t::ExprKind::Ident(_) | t::ExprKind::Member(..) | t::ExprKind::Index(..) | t::ExprKind::Scoped(_) => {
                let name = self.task_name(e, loc)?;
                Ok(Stmt::TaskCall { name, args: vec![], line })
            }
            t::ExprKind::Cast(t::CastTarget::Type(ty), x) if matches!(ty.kind, t::TypeKind::Void) => {
                if !matches!(x.kind, t::ExprKind::Call { .. } | t::ExprKind::SysCall { .. } | t::ExprKind::Member(..)) {
                    return self.err(loc, "a void cast needs a function call");
                }
                Ok(Stmt::Discard { e: self.expr(x)?, line })
            }
            _ => self.unsupported(loc, "this expression as a statement"),
        }
    }

    /// A call of a static method (`C::m(..)`, `C::m`).
    fn class_scoped(&self, e: &t::Expr) -> bool {
        let f = match &e.kind {
            t::ExprKind::Call { func, .. } => func,
            _ => e,
        };
        // (also of a class declared later, `typedef class C;`, through a type parameter, and
        // through a typedef of a class in a class, `C::T::m(..)`)
        let t::ExprKind::Scoped(n) = &f.kind else { return false };
        match n.scopes.as_slice() {
            [c] => {
                self.classes.contains_key(&c.name)
                    || (!self.packages.contains_key(&c.name) && self.types.get(&c.name).is_some_and(|t| t.class.is_some() || t.param.is_some()))
            }
            [c, d] => {
                (c.params.is_none() && d.params.is_none() && self.classes.get(&c.name).is_some_and(|cn| cn.types.get(&d.name).is_some_and(|t| t.class.is_some())))
                    // `P::C #(..)::m(..)`: a specialization of package P's class C
                    || (c.params.is_none() && d.params.is_some() && self.packages.get(&c.name).is_some_and(|k| k.classes.contains_key(&d.name)))
            }
            _ => false,
        }
    }

    /// A method call of an element of an array of queues, dynamic or associative arrays
    /// (`a[k].push_back(x)`).
    fn nested_call(&self, e: &t::Expr) -> bool {
        let t::ExprKind::Call { func, .. } = &e.kind else { return false };
        let t::ExprKind::Member(a, _) = &func.kind else { return false };
        let t::ExprKind::Index(b, _) = &a.kind else { return false };
        let mut b: &t::Expr = b;
        while let t::ExprKind::Index(x, _) = &b.kind {
            b = x;
        }
        matches!(&b.kind, t::ExprKind::Ident(n) if self.vars.get(n).is_some_and(|v| v.0.inner_heap.is_some()))
    }

    /// A call through a class handle (`obj.m(..)`, `this.m`, `super.new(..)`).
    fn class_call(&self, e: &t::Expr) -> bool {
        let mut cur = e;
        loop {
            match &cur.kind {
                t::ExprKind::Call { func, .. } => cur = func,
                t::ExprKind::Member(a, _) | t::ExprKind::Index(a, _) => cur = a,
                t::ExprKind::This | t::ExprKind::Super => return true,
                t::ExprKind::Ident(n) => return !std::ptr::eq(cur, e) && self.is_class_var(n),
                _ => return false,
            }
        }
    }

    /// The name of a called task: `t`, `a.b.t`, `blk[1].t`, `pkg::t`.
    fn task_name(&mut self, f: &t::Expr, loc: t::Loc) -> Result<String> {
        if let t::ExprKind::Scoped(n) = &f.kind {
            if n.scopes.len() == 1 && n.params.is_none() && n.scopes[0].params.is_none() {
                let p = &n.scopes[0].name;
                if let Some(pk) = self.packages.get(p).cloned() {
                    if pk.funcs.contains(&n.name) {
                        self.use_package(p);
                        return Ok(format!("{p}.{}", n.name));
                    }
                    if let Some(t) = pk.types.get(&n.name) {
                        self.types.insert(n.name.clone(), t.clone());
                    }
                    self.use_package(p);
                    return Ok(n.name.clone());
                }
                // `P::t` inside package P: its own t
                if self.pkg_ctx.as_ref().is_some_and(|c| c.name == *p) {
                    return Ok(n.name.clone());
                }
            }
            return self.unsupported(loc, "this scoped task name");
        }
        // `P::v.m(..)`: a method of package P's variable v (`q.push_back(x)`)
        let mut members = Vec::new();
        let mut base = f;
        while let t::ExprKind::Member(a, m) = &base.kind {
            members.push(m.clone());
            base = a;
        }
        if let t::ExprKind::Scoped(n) = &base.kind {
            if let ([p], false, None) = (n.scopes.as_slice(), members.is_empty(), &n.params) {
                if p.params.is_none() && self.packages.get(&p.name).is_some_and(|pk| pk.vars.contains_key(&n.name)) {
                    let mut path = vec![p.name.clone(), n.name.clone()];
                    self.use_package(&p.name);
                    path.extend(members.into_iter().rev());
                    return Ok(path.join("."));
                }
                if p.params.is_none() && self.pkg_ctx.as_ref().is_some_and(|c| c.name == p.name) {
                    let mut path = vec![n.name.clone()];
                    path.extend(members.into_iter().rev());
                    return Ok(path.join("."));
                }
                // `C::v.m(..)`: a method of class C's static property v (its variable)
                if let Some(v) = self.classes.get(&p.name).filter(|_| p.params.is_none()).and_then(|c| c.statics.get(&n.name)).cloned() {
                    let mut path = vec![v];
                    path.extend(members.into_iter().rev());
                    return Ok(path.join("."));
                }
            }
        }
        match self.hier_path(f)? {
            Some(p) => Ok(p.join(".")),
            None => self.unsupported(loc, "this task call"),
        }
    }

    /// `a.b.c` (no indexes) for triggers and disable.
    fn dotted(&mut self, e: &t::Expr) -> Result<Option<String>> {
        fn go(l: &mut Lower, e: &t::Expr, out: &mut Vec<String>) -> bool {
            match &e.kind {
                t::ExprKind::Ident(n) => {
                    out.push(l.name(n, e.loc));
                    true
                }
                t::ExprKind::Member(a, m) => {
                    if matches!(a.kind, t::ExprKind::Root) {
                        out.push(l.name(m, e.loc));
                        return true;
                    }
                    let ok = go(l, a, out);
                    out.push(m.clone());
                    ok
                }
                _ => false,
            }
        }
        let mut v = Vec::new();
        Ok(go(self, e, &mut v).then(|| v.join(".")))
    }

    /// An assignment without terminator: `lhs = e`, `lhs <= #d e`, `lhs op= e`, `x++`, `++x`.
    pub(crate) fn simple_assign(&mut self, s: &t::Stmt) -> Result<Stmt> {
        let line = s.loc;
        match &s.kind {
            t::StmtKind::Expr(t::Expr { kind: t::ExprKind::IncDec { inc, e, .. }, .. }) => {
                let lhs = self.lvalue(e)?;
                if side_effects(&lhs) {
                    let op = if *inc { t::AssignOp::Add } else { t::AssignOp::Sub };
                    let one = t::Expr::new(t::ExprKind::Num(crate::lexer::Number { size: None, signed: true, base: 10, based: false, digits: "1".into(), fill: false }), s.loc);
                    return self.hoisted_assign(e, op, &one, s.loc, "an increment of a target with side effects");
                }
                let op = if *inc { BinOp::Add } else { BinOp::Sub };
                let rhs = ExprKind::Binary(op, Box::new(lhs.clone()), Box::new(ExprKind::Num(dec(1)).into()));
                Ok(Stmt::Assign { lhs, rhs: rhs.into(), nonblocking: false, timing: None, line })
            }
            t::StmtKind::Assign { lhs, op, timing, rhs } if *op != t::AssignOp::Eq => {
                if timing.is_some() {
                    return self.unsupported(s.loc, "a timing control in a compound assignment");
                }
                let l = self.lvalue(lhs)?;
                if side_effects(&l) {
                    return self.hoisted_assign(lhs, *op, rhs, s.loc, "a compound assignment to a target with side effects");
                }
                let lhs = l;
                let r = self.expr(rhs)?;
                let rhs = ExprKind::Binary(assign_binop(*op).unwrap(), Box::new(lhs.clone()), Box::new(r));
                Ok(Stmt::Assign { lhs, rhs: rhs.into(), nonblocking: false, timing: None, line })
            }
            t::StmtKind::Assign { lhs, timing, rhs, .. } | t::StmtKind::NonBlocking { lhs, timing, rhs } => {
                let nonblocking = matches!(s.kind, t::StmtKind::NonBlocking { .. });
                let lhs = self.lvalue(lhs)?;
                let timing = match timing {
                    Some(tm) => Some(self.assign_timing(tm, s.loc)?),
                    None => None,
                };
                let rhs = self.expr(rhs)?;
                Ok(Stmt::Assign { lhs, rhs, nonblocking, timing, line })
            }
            _ => self.unsupported(s.loc, "this statement here"),
        }
    }

    /// `lhs op= rhs` where indexes of `lhs` have side effects (`x[i++] += 2`): those are
    /// evaluated once, into variables of their types, before the assignment (IEEE 1800-2017
    /// 11.4.1: the target's index expressions are evaluated once). `what` names it where a
    /// type is not known.
    fn hoisted_assign(&mut self, lhs: &t::Expr, op: t::AssignOp, rhs: &t::Expr, loc: t::Loc, what: &str) -> Result<Stmt> {
        let mut decls = Vec::new();
        let mut lhs = lhs.clone();
        self.hoist_indexes(&mut lhs, &mut decls, loc, what)?;
        let assign = t::Stmt { kind: t::StmtKind::Assign { lhs, op, timing: None, rhs: rhs.clone() }, label: None, loc };
        self.stmt(&t::Stmt { kind: t::StmtKind::Block { fork: None, name: None, decls, stmts: vec![assign] }, label: None, loc })
    }

    fn hoist_indexes(&mut self, e: &mut t::Expr, decls: &mut Vec<t::Item>, loc: t::Loc, what: &str) -> Result<()> {
        let hoist = |l: &mut Self, x: &mut t::Expr, decls: &mut Vec<t::Item>| -> Result<()> {
            if !syn_side_effects(x) {
                return Ok(());
            }
            if l.expr_type(x)?.is_none() {
                return l.unsupported(loc, what);
            }
            l.spec_count += 1;
            let n = format!("idx${}", l.spec_count);
            let init = std::mem::replace(x, t::Expr::new(t::ExprKind::Ident(n.clone()), x.loc));
            // (`automatic var type(e) n = e;`: the index's own type, set at each entry)
            let dt = t::DataType { kind: t::TypeKind::TypeOf(Box::new(init.clone())), signed: None, packed: vec![], loc };
            decls.push(t::Item::Var(t::VarDecl { const_: false, var: true, lifetime: Some(t::Lifetime::Automatic), ty: dt, decls: vec![t::Declarator { name: n, dims: vec![], init: Some(init), loc }], loc }));
            Ok(())
        };
        let other = syn_side_effects(e);
        match &mut e.kind {
            t::ExprKind::Index(a, i) => {
                self.hoist_indexes(a, decls, loc, what)?;
                hoist(self, i, decls)
            }
            t::ExprKind::Range(a, _, b, c) => {
                self.hoist_indexes(a, decls, loc, what)?;
                hoist(self, b, decls)?;
                hoist(self, c, decls)
            }
            t::ExprKind::Member(a, _) => self.hoist_indexes(a, decls, loc, what),
            _ if other => self.unsupported(loc, what),
            _ => Ok(()),
        }
    }

    /// The timing control of an assignment.
    fn assign_timing(&mut self, tm: &t::Timing, loc: t::Loc) -> Result<Timing> {
        Ok(match tm {
            t::Timing::Delay(d) => Timing::Delay(self.delay(d)?),
            t::Timing::Event(ec) => Timing::Event(self.event_ctl(ec, loc)?),
            t::Timing::Repeat(n, ec) => {
                let n = self.expr(n)?;
                Timing::Repeat(n, self.event_ctl(ec, loc)?)
            }
            t::Timing::Cycle(_) => return self.unsupported(loc, "a cycle delay"),
        })
    }

    pub(crate) fn event_ctl(&mut self, ec: &t::EventCtl, loc: t::Loc) -> Result<EventCtl> {
        let (ec, guard) = self.event_ctl_iff(ec, loc)?;
        if guard.is_some() {
            return self.err(loc, "`iff` is only supported in an event control before a statement");
        }
        Ok(ec)
    }

    /// An event control with an optional `iff` condition, the same for every item.
    fn event_ctl_iff(&mut self, ec: &t::EventCtl, loc: t::Loc) -> Result<(EventCtl, Option<Expr>)> {
        match ec {
            t::EventCtl::Star => Ok((EventCtl::Star, None)),
            t::EventCtl::Expr(_) => self.unsupported(loc, "this event control"),
            // `@($global_clock)`: the event of the global clocking block (IEEE 1800-2017 14.14)
            t::EventCtl::List(items) if matches!(items.as_slice(), [it] if it.edge.is_none() && it.iff.is_none() && matches!(&it.expr.kind, t::ExprKind::SysCall { name, args, .. } if name == "$global_clock" && args.is_empty())) => {
                match self.sva.global_clock.clone() {
                    Some(g) => self.event_ctl_iff(&g, loc),
                    None => self.unsupported(loc, "$global_clock without a global clocking block in the module"),
                }
            }
            t::EventCtl::List(items) => {
                let mut v = Vec::new();
                let mut guards = Vec::new();
                for it in items {
                    // (`edge e`: a posedge or a negedge of e, IEEE 1800-2017 9.4.2)
                    let edges: &[Edge] = match it.edge {
                        None => &[Edge::Any],
                        Some(t::Edge::Pos) => &[Edge::Pos],
                        Some(t::Edge::Neg) => &[Edge::Neg],
                        Some(t::Edge::Both) => &[Edge::Pos, Edge::Neg],
                    };
                    let e = self.expr(&it.expr)?;
                    let g = match &it.iff {
                        Some(g) => Some(self.expr(g)?),
                        None => None,
                    };
                    for &edge in edges {
                        v.push((edge, e.clone()));
                        guards.push(g.clone());
                    }
                }
                let guard = match guards.first() {
                    Some(Some(g)) if guards.iter().all(|x| x.as_ref().is_some_and(|x| format!("{x:?}") == format!("{g:?}"))) => Some(g.clone()),
                    _ if guards.iter().all(|x| x.is_none()) => None,
                    _ => return self.err(loc, "`iff` on only some items of an event control is not supported"),
                };
                Ok((EventCtl::List(v), guard))
            }
        }
    }

    /// foreach (a[i, , k]) body: nested loops from the left to the right bound of each named
    /// dimension, with int loop variables.
    /// `foreach (aa[k])` of an associative array: `k` of the key type through the keys in
    /// order (`for (ok = aa.first(k); ok; ok = aa.next(k))`).
    /// `randcase w1: s1; ... endcase` (IEEE 1800-2017 18.16): a block with a random number
    /// below the sum of the weights, `r`, running the arm whose running sum of weights first
    /// exceeds it; none when the weights add up to 0.
    fn randcase(&mut self, arms: &[(t::Expr, t::Stmt)], line: Loc) -> Result<Stmt> {
        let mut ws = Vec::new();
        let mut bodies = Vec::new();
        for (w, s) in arms {
            ws.push(self.expr(w)?);
            bodies.push(self.stmt(s)?);
        }
        self.spec_count += 1;
        let r = format!("$randcase{}", self.spec_count);
        let bin = |op, a: Expr, b: Expr| ExprKind::Binary(op, Box::new(a), Box::new(b));
        // (the sums take the 64 bits of the comparison with r)
        let wide = |w: &Expr| w.clone();
        let mut sums = Vec::new();
        let mut acc: Option<Expr> = None;
        for w in &ws {
            let s = match acc {
                None => wide(w),
                Some(a) => bin(BinOp::Add, a, wide(w)).into(),
            };
            sums.push(s.clone());
            acc = Some(s);
        }
        let total = acc.unwrap_or(ExprKind::Num(dec(0)).into());
        let mut chain: Option<Stmt> = None;
        for (s, b) in sums.into_iter().zip(bodies).rev() {
            chain = Some(Stmt::If { cond: bin(BinOp::Lt, ExprKind::Ident(r.clone()).into(), s).into(), then_s: Box::new(b), else_s: chain.map(Box::new), line });
        }
        let pick = Stmt::Assign {
            lhs: ExprKind::Ident(r.clone()).into(),
            rhs: ExprKind::SysCall("$urandom_range".into(), vec![bin(BinOp::Sub, total.clone(), ExprKind::Num(dec(1)).into()).into(), ExprKind::Num(dec(0)).into()]).into(),
            nonblocking: false,
            timing: None,
            line,
        };
        let body = Stmt::Block { name: None, decls: vec![], imports: vec![], params: vec![], typedefs: vec![], stmts: chain.into_iter().collect(), fork: None };
        let run = Stmt::If { cond: bin(BinOp::Ne, total, ExprKind::Num(dec(0)).into()).into(), then_s: Box::new(Stmt::Block { name: None, decls: vec![], imports: vec![], params: vec![], typedefs: vec![], stmts: vec![pick, body], fork: None }), else_s: None, line };
        let d = Decl::var(DataType::int(IntKw::Logic, None, vec![(ExprKind::Num(dec(63)).into(), ExprKind::Num(dec(0)).into())], line), vec![Declarator { name: r, dims: vec![], heap: None, inner: vec![], init: None, line }], true, line);
        Ok(Stmt::Block { name: None, decls: vec![d], imports: vec![], params: vec![], typedefs: vec![], stmts: vec![run], fork: None })
    }

    fn foreach_assoc(&mut self, name: &str, v: &str, key: Option<&super::SvType>, body: Stmt, line: Loc) -> Stmt {
        let ok = format!("{v}$ok");
        let call = |m: &str| ExprKind::Call(format!("{name}.{m}"), vec![ExprKind::Ident(v.to_string()).into()]);
        let set = |rhs: Expr| Stmt::Assign { lhs: ExprKind::Ident(ok.clone()).into(), rhs, nonblocking: false, timing: None, line };
        let lp = Stmt::For {
            init: Box::new(set(call("first").into())),
            cond: ExprKind::Ident(ok.clone()).into(),
            step: Box::new(set(call("next").into())),
            body: Box::new(body),
            line,
        };
        let decl = |kind: NetKind, signed: bool, range: Option<Range>, n: &str| {
            Decl::var(DataType::of_sv(&std::rc::Rc::new(super::SvType::flat(kind, signed, range.into_iter().collect())), line), vec![Declarator { name: n.to_string(), dims: vec![], heap: None, inner: vec![], init: None, line }], true, line)
        };
        // the loop variable: of the key type (`[*]`: 64-bit)
        let kd = match key {
            Some(k) if k.kind == NetKind::String => decl(NetKind::String, false, None, v),
            Some(k) if k.has_struct() || k.class.is_some() || k.enum_names.is_some() => Decl::var(DataType::of_sv(&std::rc::Rc::new(k.clone()), line), vec![Declarator { name: v.to_string(), dims: vec![], heap: None, inner: vec![], init: None, line }], true, line),
            Some(k) => {
                let (kind, signed, range, _) = k.decl_parts();
                let range = range.or_else(|| Some((super::types::minus_one(k.width()), ExprKind::Num(dec(0)).into())));
                decl(if kind == NetKind::Bit { NetKind::Bit } else { NetKind::Reg }, signed, range, v)
            }
            None => decl(NetKind::Reg, false, Some((ExprKind::Num(dec(63)).into(), ExprKind::Num(dec(0)).into())), v),
        };
        Stmt::Block { name: None, decls: vec![kd, decl(NetKind::Int(32), true, None, &ok)], imports: vec![], params: vec![], typedefs: vec![], stmts: vec![lp], fork: None }
    }

    /// `foreach (q[i])` of a queue or dynamic array: `i` from 0 to `q.size() - 1`.
    fn foreach_heap(&mut self, name: &str, vars: &[Option<String>], body: &t::Stmt, loc: t::Loc) -> Result<Stmt> {
        let line = loc;
        let heap = self.vars[name].0.heap.clone();
        // (a struct, class handle or enum key: the loop variable's members or methods are
        // named in the body)
        let key_struct = match &heap {
            Some(HeapKind::Assoc(Some(k))) if k.has_struct() || k.class.is_some() || k.enum_names.is_some() => Some(k.clone()),
            _ => None,
        };
        let saved = match (vars, &key_struct) {
            ([Some(v)], Some(k)) => {
                let v = self.name(v, loc);
                Some((v.clone(), self.vars.insert(v, (k.clone(), vec![]))))
            }
            _ => None,
        };
        let body = self.stmt(body);
        if let Some((v, old)) = saved {
            match old {
                Some(o) => self.vars.insert(v, o),
                None => self.vars.remove(&v),
            };
        }
        let body = body?;
        let v = match vars {
            [Some(v)] => self.name(v, loc),
            [None] | [] => return Ok(Stmt::Null),
            _ => return self.err(loc, format!("foreach: '{name}' has only 1 dimension")),
        };
        if let Some(HeapKind::Assoc(key)) = heap {
            return Ok(self.foreach_assoc(name, &v, key.as_deref(), body, line));
        }
        let var = || Box::new(Expr::from(ExprKind::Ident(v.clone())));
        let size = Box::new(Expr::from(ExprKind::Call(format!("{name}.size"), vec![])));
        let lp = Stmt::For {
            init: Box::new(Stmt::Assign { lhs: ExprKind::Ident(v.clone()).into(), rhs: ExprKind::Num(dec(0)).into(), nonblocking: false, timing: None, line }),
            cond: ExprKind::Binary(BinOp::Lt, var(), size).into(),
            step: Box::new(Stmt::Assign {
                lhs: ExprKind::Ident(v.clone()).into(),
                rhs: ExprKind::Binary(BinOp::Add, var(), Box::new(ExprKind::Num(dec(1)).into())).into(),
                nonblocking: false,
                timing: None,
                line,
            }),
            body: Box::new(body),
            line,
        };
        let d = Decl::var(DataType::int(IntKw::Int, None, vec![], line), vec![Declarator { name: v.clone(), dims: vec![], heap: None, inner: vec![], init: None, line }], true, line);
        Ok(Stmt::Block { name: None, decls: vec![d], imports: vec![], params: vec![], typedefs: vec![], stmts: vec![lp], fork: None })
    }

    fn foreach(&mut self, array: &t::Expr, vars: &[Option<String>], body: &t::Stmt, loc: t::Loc) -> Result<Stmt> {
        let line = loc;
        // an array named here: loops made here; anything else (a member, an element, a
        // name declared elsewhere): by the compiler, which knows its type
        let local = match &array.kind {
            // (an array of arrays: by the compiler)
            t::ExprKind::Ident(n) if self.vars.get(n).is_some_and(|v| v.0.heap.is_some() && v.0.inner_heap.is_none()) => {
                let name = self.name(n, array.loc);
                return self.foreach_heap(&name, vars, body, loc);
            }
            t::ExprKind::Ident(n) if self.vars.get(n).is_some_and(|v| v.0.inner_heap.is_some()) => None,
            // (fewer dimensions than variables: a string, or a packed type; the compiler)
            t::ExprKind::Ident(n) => self.var_dims(n).filter(|d| d.len() >= vars.len()).map(|d| (n.clone(), d)),
            _ => None,
        };
        let Some((name, dims)) = local else {
            let array = self.expr(array)?;
            let vars: Vec<Option<String>> = vars.iter().map(|v| v.as_ref().map(|n| self.name(n, loc))).collect();
            self.wild.locals.extend(vars.iter().flatten().cloned());
            let body = self.stmt(body)?;
            return Ok(Stmt::Foreach { array, vars, body: Box::new(body), line });
        };
        let name = self.name(&name, array.loc);
        let vars: Vec<Option<String>> = vars.iter().map(|v| v.as_ref().map(|n| self.name(n, loc))).collect();
        self.wild.locals.extend(vars.iter().flatten().cloned());
        if vars.len() > dims.len() {
            return self.err(loc, format!("foreach: '{name}' has only {} dimensions", dims.len()));
        }
        let mut body = self.stmt(body)?;
        if vars.iter().all(|v| v.is_none()) {
            // no loop variables: no iterations (as the reference)
            return Ok(Stmt::Null);
        }
        let mut names = Vec::new();
        for (d, v) in vars.iter().enumerate().rev() {
            let Some(v) = v else { continue };
            let (l, r) = dims[d].clone();
            let var = || Box::new(Expr::from(ExprKind::Ident(v.clone())));
            let down = ExprKind::Binary(BinOp::Ge, Box::new(l.clone()), Box::new(r.clone()));
            let cond = ExprKind::Cond(
                Box::new(down.clone().into()),
                Box::new(ExprKind::Binary(BinOp::Ge, var(), Box::new(r.clone())).into()),
                Box::new(ExprKind::Binary(BinOp::Le, var(), Box::new(r)).into()),
            );
            let step = ExprKind::Cond(
                Box::new(down.into()),
                Box::new(ExprKind::Binary(BinOp::Sub, var(), Box::new(ExprKind::Num(dec(1)).into())).into()),
                Box::new(ExprKind::Binary(BinOp::Add, var(), Box::new(ExprKind::Num(dec(1)).into())).into()),
            );
            body = Stmt::For {
                init: Box::new(Stmt::Assign { lhs: ExprKind::Ident(v.clone()).into(), rhs: l, nonblocking: false, timing: None, line }),
                cond: cond.into(),
                step: Box::new(Stmt::Assign { lhs: ExprKind::Ident(v.clone()).into(), rhs: step.into(), nonblocking: false, timing: None, line }),
                body: Box::new(body),
                line,
            };
            names.push(Declarator { name: v.clone(), dims: vec![], heap: None, inner: vec![], init: None, line });
        }
        let d = Decl::var(DataType::int(IntKw::Int, None, vec![], line), names, true, line);
        Ok(Stmt::Block { name: None, decls: vec![d], imports: vec![], params: vec![], typedefs: vec![], stmts: vec![body], fork: None })
    }
}
