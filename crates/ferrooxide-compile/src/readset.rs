//! Read sets: the signals (and array elements) an expression, a target's selects or a
//! statement reads, which continuous assignments and combinational processes wait on.

use crate::*;

impl<'a> Compiler<'a> {
    /// Add the signals (and elements: (signal, element or NONE)) `e` reads to `out`.
    pub(crate) fn reads_expr(&self, e: &Expr, sid: usize, out: &mut Vec<(u32, u32)>) {
        if let Some(n) = self.md_norm(e, sid) {
            return self.reads_expr(&n, sid, out);
        }
        if let Ok(Some((n, s))) = self.class_member_ro(e, sid) {
            return self.reads_expr(&n, s, out);
        }
        match &e.kind {
            ExprKind::Type(_) | ExprKind::Last | ExprKind::Null | ExprKind::EmptyArg | ExprKind::ClassMember { .. } | ExprKind::Matched(_) => {}
            ExprKind::CondMatches(c, a, b) => {
                let mut v = Vec::new();
                c.iter().for_each(|p| p.exprs(&mut v));
                for x in v.into_iter().chain([&**a, &**b]) {
                    self.reads_expr(x, sid, out);
                }
            }
            ExprKind::IncDec { e, .. } | ExprKind::NamedArg(_, e) => self.reads_expr(e, sid, out),
            ExprKind::AssignExpr { lhs, rhs } => {
                self.reads_expr(lhs, sid, out);
                self.reads_expr(rhs, sid, out);
            }
            ExprKind::New(v) | ExprKind::NewTyped(_, v) | ExprKind::StaticCall(_, _, v) => v.iter().for_each(|x| self.reads_expr(x, sid, out)),
            ExprKind::NewCopy(x) => self.reads_expr(x, sid, out),
            ExprKind::Stream { items, .. } => items.iter().for_each(|x| self.reads_expr(x, sid, out)),
            ExprKind::ArrayWith { arr, .. } => self.reads_expr(arr, sid, out),
            ExprKind::Randomize { obj, .. } => {
                if let Some(o) = obj {
                    self.reads_expr(o, sid, out);
                }
            }
            ExprKind::MethodCall(o, _, args) => {
                self.reads_expr(o, sid, out);
                args.iter().for_each(|x| self.reads_expr(x, sid, out));
            }
            ExprKind::NewArray(n, init) => {
                self.reads_expr(n, sid, out);
                if let Some(i) = init {
                    self.reads_expr(i, sid, out);
                }
            }
            ExprKind::Member(a, _) | ExprKind::TagIs(a, _) | ExprKind::Tagged(_, Some(a)) | ExprKind::Unchecked(a) => self.reads_expr(a, sid, out),
            ExprKind::Tagged(_, None) => {}
            ExprKind::Pattern(_, items) => {
                for it in items {
                    if let PatItem::Index(k, _) = it {
                        self.reads_expr(k, sid, out);
                    }
                    match it {
                        PatItem::Pos(v) | PatItem::Key(_, v) | PatItem::Default(v) | PatItem::Index(_, v) | PatItem::Type(_, v) => self.reads_expr(v, sid, out),
                        PatItem::Repl(_, v) => v.iter().for_each(|x| self.reads_expr(x, sid, out)),
                    }
                }
            }
            ExprKind::Ident(n) => {
                if let Some(Sym::Sig(s)) = self.lookup(n, sid) {
                    out.push((s, NONE));
                    // (a reference held by a shared subroutine: what it refers to is not
                    // known here)
                    if self.subr.unit_ref_vars.contains(&s) {
                        self.subr.unit_ref_bad.set(true);
                    }
                    // (a reference to an element: also the array, whose writes change it)
                    if let Some(&h) = self.sigs.ref_homes.get(&s) {
                        out.push((h, NONE));
                    }
                }
            }
            ExprKind::Hier(p) => {
                if let Some(Sym::Sig(s)) = self.lookup_hier(p, sid) {
                    out.push((s, NONE))
                }
            }
            ExprKind::Index(a, b) => {
                // a constant-index array element is its own node for sensitivity
                if let Some(arr) = self.array_of(a, sid) {
                    if self.is_const(b, sid) {
                        let info = self.sig(arr);
                        if let Some(e) = self.const_value(b, sid) {
                            let e = e - info.arr_lo;
                            if e >= 0 && e < info.depth as i64 {
                                out.push((arr, e as u32));
                                return;
                            }
                        }
                    }
                }
                self.reads_expr(a, sid, out);
                self.reads_expr(b, sid, out);
            }
            ExprKind::Range(a, b, c) | ExprKind::Cond(a, b, c) | ExprKind::IndexedRange(a, b, c, _) => {
                self.reads_expr(a, sid, out);
                self.reads_expr(b, sid, out);
                self.reads_expr(c, sid, out);
            }
            ExprKind::Unary(_, a) | ExprKind::Cast(_, a) | ExprKind::SizeCast { e: a, .. } => self.reads_expr(a, sid, out),
            ExprKind::DelayList { delays, .. } => delays.iter().for_each(|x| self.reads_expr(x, sid, out)),
            ExprKind::Binary(_, a, b) => {
                self.reads_expr(a, sid, out);
                self.reads_expr(b, sid, out);
            }
            // (`$sampled(x)`: the sampled copies, once compiled, whose readers wake when they
            // change, at the start of a time step)
            ExprKind::SysCall(f, v) if f == "$sampled" && v.len() == 1 => {
                let mut r = Vec::new();
                self.reads_expr(&v[0], sid, &mut r);
                out.extend(r.into_iter().map(|(s, e)| self.sigs.sampled.get(&s).map_or((s, e), |&c| (c, e))));
            }
            ExprKind::Concat(v) | ExprKind::Call(_, v) | ExprKind::SysCall(_, v) => {
                for x in v {
                    self.reads_expr(x, sid, out);
                }
                // a method of a queue reads the queue
                if let ExprKind::Call(name, _) = &e.kind {
                    if let Some((_, s, _, _)) = self.dyn_method(name, sid) {
                        out.push((s, NONE));
                    }
                }
                // default values of missing arguments are evaluated at the call
                if let ExprKind::Call(name, args) = &e.kind {
                    if let Some((f, _)) = self.lookup_func(name, sid) {
                        let defaults: Vec<&Expr> = f
                            .decls
                            .iter()
                            .filter(|d| d.dir.is_some())
                            .flat_map(|d| d.names.iter())
                            .skip(args.len())
                            .filter_map(|n| n.init.as_ref())
                            .collect();
                        for d in defaults {
                            self.reads_expr(d, sid, out);
                        }
                    }
                }
                // signals a function reads besides its arguments: they do not count for
                // sensitivity (IEEE 1800-2017 9.4.2.2: `@*` takes the identifiers of the
                // statement, so a call's arguments; a continuous assignment its operands), but
                // the lint check (synthesis view) includes them
                if let (ExprKind::Call(name, _), true) = (&e.kind, self.subr.func_reads.get()) {
                    if let Some((f, fs)) = self.lookup_func(name, sid) {
                        // (functions calling each other: each is followed once)
                        let key = (fs, f.name.clone());
                        if !self.subr.func_reads_seen.borrow().contains(&key) {
                            self.subr.func_reads_seen.borrow_mut().push(key.clone());
                            let mut inner = Vec::new();
                            if let Some(fi) = self.subr.func_inst.get(&key) {
                                self.reads_stmt(&f.body, fi.scope, &mut inner);
                                let own: Vec<u32> = fi.ports.iter().map(|p| p.1).chain(fi.ret).collect();
                                out.extend(inner.into_iter().filter(|s| !own.contains(&s.0)));
                            } else {
                                // an automatic function: its own variables do not resolve in its
                                // module, the module's signals it reads do
                                self.reads_stmt(&f.body, fs, &mut inner);
                                out.extend(inner);
                            }
                            self.subr.func_reads_seen.borrow_mut().pop();
                        }
                    }
                }
            }
            ExprKind::Repl(n, v) => {
                self.reads_expr(n, sid, out);
                for x in v {
                    self.reads_expr(x, sid, out);
                }
            }
            ExprKind::Num(_) | ExprKind::Str(_) | ExprKind::Real(_) => {}
        }
    }

    /// Signals read by an lvalue's index expressions.
    pub(crate) fn reads_lvalue(&self, e: &Expr, sid: usize, out: &mut Vec<(u32, u32)>) {
        if let Some(n) = self.lv_norm(e, sid) {
            return self.reads_lvalue(&n, sid, out);
        }
        match &e.kind {
            ExprKind::Index(a, b) => {
                if !matches!(&a.kind, ExprKind::Ident(_) | ExprKind::Hier(_)) {
                    self.reads_lvalue(a, sid, out);
                }
                self.reads_expr(b, sid, out);
            }
            ExprKind::Range(a, _, _) => self.reads_lvalue(a, sid, out),
            ExprKind::IndexedRange(a, b, _, _) => {
                self.reads_lvalue(a, sid, out);
                self.reads_expr(b, sid, out);
            }
            ExprKind::Concat(v) => {
                for x in v {
                    self.reads_lvalue(x, sid, out);
                }
            }
            _ => {}
        }
    }

    /// The signals (and elements) statement `st` reads, without its own local variables (the
    /// sensitivity of `@*`).
    pub(crate) fn reads_stmt(&self, st: &Stmt, sid: usize, out: &mut Vec<(u32, u32)>) {
        let mut locals: Vec<u32> = Vec::new();
        self.reads_stmt_inner(st, sid, out, &mut locals);
        out.retain(|s| !locals.contains(&s.0));
        out.sort_unstable();
        out.dedup();
    }

    /// (`reads_stmt`; `locals`: the variables of the blocks inside)
    fn reads_stmt_inner(&self, st: &Stmt, sid: usize, out: &mut Vec<(u32, u32)>, locals: &mut Vec<u32>) {
        match st {
            Stmt::Null | Stmt::ProcAssert(_) | Stmt::AssertFlush | Stmt::Foreign(_) | Stmt::Exported { .. } | Stmt::Disable { .. } | Stmt::Trigger { .. } | Stmt::Break { .. } | Stmt::Continue { .. } | Stmt::WaitFork { .. } | Stmt::NoMatch { .. } => {}
            Stmt::Discard { e, .. } => self.reads_expr(e, sid, out),
            // (the action runs in a process of its own)
            Stmt::Deferred { cond, .. } => self.reads_expr(cond, sid, out),
            Stmt::Force { lhs, rhs, .. } => {
                if let Some(r) = rhs {
                    self.reads_expr(r, sid, out);
                }
                self.reads_lvalue(lhs, sid, out);
            }
            Stmt::Block { stmts, .. } => {
                // block-local variables live in a child scope created at codegen time
                let bsid = self.code.block_scopes.get(&(sid, st as *const Stmt)).copied().unwrap_or(sid);
                if bsid != sid {
                    for s in self.scopes[bsid].syms.values() {
                        if let Sym::Sig(x) = s {
                            locals.push(*x);
                        }
                    }
                }
                for s in stmts {
                    self.reads_stmt_inner(s, bsid, out, locals);
                }
            }
            Stmt::Assign { lhs, rhs, .. } => {
                self.reads_expr(rhs, sid, out);
                self.reads_lvalue(lhs, sid, out);
            }
            Stmt::If { cond, then_s, else_s, .. } => {
                self.reads_expr(cond, sid, out);
                self.reads_stmt_inner(then_s, sid, out, locals);
                if let Some(e) = else_s {
                    self.reads_stmt_inner(e, sid, out, locals);
                }
            }
            Stmt::IfMatches { .. } | Stmt::CaseMatches { .. } => {
                for e in st.match_exprs() {
                    self.reads_expr(e, sid, out);
                }
                for b in st.match_bodies() {
                    self.reads_stmt_inner(b, sid, out, locals);
                }
            }
            Stmt::Case { expr, arms, default, .. } => {
                self.reads_expr(expr, sid, out);
                for (labels, b) in arms {
                    for l in labels {
                        self.reads_expr(l, sid, out);
                    }
                    self.reads_stmt_inner(b, sid, out, locals);
                }
                if let Some(d) = default {
                    self.reads_stmt_inner(d, sid, out, locals);
                }
            }
            Stmt::For { init, cond, step, body, .. } => {
                // the loop variable is written before it is read
                if let Stmt::Assign { lhs: Expr { kind: ExprKind::Ident(n), .. }, .. } = &**init {
                    if let Some(Sym::Sig(s)) = self.lookup(n, sid) {
                        locals.push(s);
                    }
                }
                self.reads_stmt_inner(init, sid, out, locals);
                self.reads_expr(cond, sid, out);
                self.reads_stmt_inner(step, sid, out, locals);
                self.reads_stmt_inner(body, sid, out, locals);
            }
            Stmt::While { cond, body, .. } | Stmt::DoWhile { cond, body, .. } | Stmt::Wait { cond, body, .. } => {
                self.reads_expr(cond, sid, out);
                self.reads_stmt_inner(body, sid, out, locals);
            }
            Stmt::Repeat { count, body, .. } => {
                self.reads_expr(count, sid, out);
                self.reads_stmt_inner(body, sid, out, locals);
            }
            Stmt::Forever { body, .. } | Stmt::Timed { body, .. } => self.reads_stmt_inner(body, sid, out, locals),
            Stmt::Foreach { array, body, .. } => {
                self.reads_expr(array, sid, out);
                self.reads_stmt_inner(body, sid, out, locals);
            }
            Stmt::SysTask { args, .. } => {
                for a in args.iter().flatten() {
                    self.reads_expr(a, sid, out);
                }
            }
            Stmt::MethodCall { obj, args, .. } => {
                self.reads_expr(obj, sid, out);
                for a in args {
                    self.reads_expr(a, sid, out);
                }
            }
            Stmt::StaticCall { args, .. } => {
                for a in args {
                    self.reads_expr(a, sid, out);
                }
            }
            Stmt::TaskCall { name, args, .. } => {
                // a void function called as a statement: like a call in an expression
                if self.subr.func_reads.get() && self.lookup_func(name, sid).is_some_and(|(f, _)| !f.is_task) {
                    self.reads_expr(&Expr::from(ExprKind::Call(name.clone(), args.clone())), sid, out);
                    return;
                }
                for a in args {
                    self.reads_expr(a, sid, out);
                }
            }
            Stmt::Return { value, .. } => {
                if let Some(v) = value {
                    self.reads_expr(v, sid, out);
                }
            }
        }
    }
}
