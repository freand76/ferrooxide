//! Names of a class's members in its methods, constraints and property initializers
//! (IEEE 1800-2017 8.11): a property or method of the class (or of a base class) named
//! without an object is reached through `this` (`this.p`, `this.m(...)`), a static method
//! is called as one of the class, unless a local declaration (an argument, a variable, a
//! block variable, a loop or pattern variable) hides the name. Done when a class is
//! declared, from its members as the compiler knows them (also those of a base class given
//! by a type parameter). The same rewriting binds the `ref` arguments of an inlined call to
//! the selects they were given (`bind_refs`).

use ferrooxide_front::ast::*;
use std::collections::{HashMap, HashSet};

/// The names of a class's members its methods reach without an object.
#[derive(Default, PartialEq)]
pub(crate) struct ClassNames {
    /// the class (as declared: `C::m` inside a specialization is that specialization)
    pub name: String,
    /// the properties that are not static (also of the base classes)
    pub props: HashSet<String>,
    /// the methods (also of the base classes and of the interface classes)
    pub methods: HashSet<String>,
    /// the static methods (a method of a derived class hides a base class's)
    pub static_methods: HashSet<String>,
}

/// A class declaration with its members' names made explicit (`this.p`).
pub(crate) fn class_decl(c: &ClassDecl, names: &ClassNames) -> ClassDecl {
    let ctx = Ctx { names, obj: ExprKind::Ident("this".into()).into(), only: None, binds: None };
    let names = &ctx;
    let mut c = c.clone();
    for d in c.props.iter_mut().chain(c.static_props.iter_mut().filter_map(|i| if let Item::Decl(d) = i { Some(d) } else { None })) {
        for n in &mut d.names {
            if let Some(e) = &mut n.init {
                this_expr(e, names, &[]);
            }
        }
    }
    for f in &mut c.methods {
        let mut locals: Vec<String> = vec![f.name.clone()];
        for d in &f.decls {
            locals.extend(d.names.iter().map(|n| n.name.clone()));
        }
        for d in &mut f.decls {
            for n in &mut d.names {
                if let Some(e) = &mut n.init {
                    this_expr(e, names, &locals);
                }
            }
        }
        this_stmt(&mut f.body, names, &mut locals);
    }
    for k in &mut c.constraints {
        for it in &mut k.items {
            this_citem(it, names, &mut Vec::new());
        }
    }
    c
}

/// A subroutine with its `ref` arguments named in `binds` replaced by the expressions they
/// stand for, unless a local declaration of its body hides the name (IEEE 1800-2017 13.5.2:
/// the argument is a reference to the actual).
pub(crate) fn bind_refs(f: &SubroutineDecl, binds: &HashMap<String, Expr>) -> SubroutineDecl {
    let names = ClassNames { props: binds.keys().cloned().collect(), ..Default::default() };
    let ctx = Ctx { names: &names, obj: ExprKind::Null.into(), only: None, binds: Some(binds) };
    let mut f = f.clone();
    for d in &mut f.decls {
        for n in &mut d.names {
            if let Some(e) = &mut n.init {
                this_expr(e, &ctx, &[]);
            }
        }
    }
    this_stmt(&mut f.body, &ctx, &mut Vec::new());
    f
}

/// The constraints of `obj.randomize() with [(only)] {items}` with the names of the
/// object's members (`names`, the static properties among `props`) bound to the object
/// (IEEE 1800-2017 18.7); `local::x` names the caller's `x`.
pub(crate) fn bind_with(vars: &mut [Expr], items: &mut [CItem], obj: &Expr, names: &ClassNames, only: Option<&[String]>) {
    let ctx = Ctx { names, obj: obj.clone(), only, binds: None };
    for v in vars.iter_mut() {
        this_expr(v, &ctx, &[]);
        strip_local(v);
    }
    for it in items.iter_mut() {
        this_citem(it, &ctx, &mut Vec::new());
        it.for_each_expr_mut(&mut strip_local);
    }
}

/// `local::x` as `x`.
fn strip_local(e: &mut Expr) {
    let name = match &mut e.kind {
        ExprKind::Ident(n) | ExprKind::Call(n, _) => Some(n),
        ExprKind::Hier(p) => p.first_mut(),
        _ => None,
    };
    if let Some(n) = name {
        if let Some(x) = n.strip_prefix("local::") {
            *n = x.to_string();
        }
    }
    e.for_each_child_mut(&mut strip_local);
}

/// A name of the class reached through `this`, unless a local hides it.
fn this_name(n: &str, c: &Ctx, locals: &[String]) -> bool {
    c.has(&c.names.props, n) && !locals.iter().any(|l| l == n)
}

/// What the names are made explicit with: the class's names and the object (`this`, or
/// the object of `obj.randomize() with`).
struct Ctx<'c> {
    /// the class's names
    names: &'c ClassNames,
    /// the object
    obj: Expr,
    /// `obj.randomize() with (list)`: only these names are the object's
    only: Option<&'c [String]>,
    /// `bind_refs`: what each name stands for (instead of a member of the object)
    binds: Option<&'c HashMap<String, Expr>>,
}

impl Ctx<'_> {
    /// The object, boxed.
    fn obj(&self) -> Box<Expr> {
        Box::new(self.obj.clone())
    }

    /// What name `n` of the object stands for: the object's member, or its binding.
    fn named(&self, n: &str) -> Expr {
        match self.binds.and_then(|b| b.get(n)) {
            Some(x) => x.clone(),
            None => ExprKind::Member(self.obj(), n.to_string()).into(),
        }
    }

    /// `n` is a name the object has.
    fn has(&self, set: &HashSet<String>, n: &str) -> bool {
        set.contains(n) && self.only.is_none_or(|l| l.iter().any(|x| x == n))
    }
}

/// `this` of the caller in `obj.randomize() with`: `local::this`.
const CALLER: &str = "local::this";

/// `this.` before the class's names in an expression.
fn this_expr(e: &mut Expr, c: &Ctx, locals: &[String]) {
    // (`bind_with`: the caller's `this.n` of a name the object has: the object's)
    let caller = |o: &Expr| matches!(&o.kind, ExprKind::Ident(t) if t == CALLER);
    match &mut e.kind {
        ExprKind::Member(o, n) if caller(o) && this_name(n, c, locals) => *o = c.obj(),
        ExprKind::MethodCall(o, n, args) if caller(o) && c.has(&c.names.methods, n) && !locals.iter().any(|l| l == n) => {
            *o = c.obj();
            args.iter_mut().for_each(|a| this_expr(a, c, locals));
        }
        _ => this_expr_here(e, c, locals),
    }
}

/// (`this_expr` of an expression that is not a member chain)
fn this_expr_here(e: &mut Expr, c: &Ctx, locals: &[String]) {
    match &mut e.kind {
        ExprKind::Ident(n) if this_name(n, c, locals) => *e = c.named(n),
        ExprKind::Hier(p) if crate::names::seg_split(&p[0]).is_some_and(|(n, _)| this_name(n, c, locals)) => {
            let head = crate::names::seg_split(&p[0]).map(|(n, i)| match i {
                Some(i) => ExprKind::Index(Box::new(c.named(n)), Box::new(i)).into(),
                None => c.named(n),
            });
            if let Some(x) = head.and_then(|h| crate::names::member_chain(h, &p[1..])) {
                *e = x;
                // (the indexes of the segments)
                fn indexes(e: &mut Expr, c: &Ctx, locals: &[String]) {
                    match &mut e.kind {
                        ExprKind::Index(a, i) => {
                            indexes(a, c, locals);
                            this_expr(i, c, locals);
                        }
                        ExprKind::Member(a, _) => indexes(a, c, locals),
                        _ => {}
                    }
                }
                indexes(e, c, locals);
            }
        }
        ExprKind::Call(n, args) => {
            args.iter_mut().for_each(|a| this_expr(a, c, locals));
            if static_call(n, c, locals) {
                *e = ExprKind::StaticCall(ClassRef::named(c.names.name.clone()), n.clone(), std::mem::take(args)).into();
            } else if let Some(x) = this_call(n, c, locals) {
                *e = ExprKind::MethodCall(Box::new(x.0), x.1, std::mem::take(args)).into();
            }
        }
        ExprKind::Index(a, b) => {
            this_expr(a, c, locals);
            this_expr(b, c, locals);
        }
        ExprKind::Range(a, b, d) | ExprKind::IndexedRange(a, b, d, _) | ExprKind::Cond(a, b, d) => {
            this_expr(a, c, locals);
            this_expr(b, c, locals);
            this_expr(d, c, locals);
        }
        ExprKind::CondMatches(parts, a, b) => {
            let mut l = locals.to_vec();
            this_cond_parts(parts, c, &mut l);
            this_expr(a, c, &l);
            this_expr(b, c, locals);
        }
        ExprKind::Unary(_, a)
        | ExprKind::Cast(_, a)
        | ExprKind::Member(a, _)
        | ExprKind::NewCopy(a)
        | ExprKind::IncDec { e: a, .. }
        | ExprKind::NamedArg(_, a)
        | ExprKind::TagIs(a, _)
        | ExprKind::Unchecked(a)
        | ExprKind::Tagged(_, Some(a)) => this_expr(a, c, locals),
        ExprKind::Stream { slice, items, .. } => {
            if let Some(x) = slice {
                this_expr(x, c, locals);
            }
            items.iter_mut().for_each(|a| this_expr(a, c, locals));
        }
        ExprKind::AssignExpr { lhs, rhs } => {
            this_expr(lhs, c, locals);
            this_expr(rhs, c, locals);
        }
        ExprKind::Binary(_, a, b) => {
            this_expr(a, c, locals);
            this_expr(b, c, locals);
        }
        ExprKind::Concat(v) | ExprKind::SysCall(_, v) | ExprKind::New(v) | ExprKind::NewTyped(_, v) | ExprKind::StaticCall(_, _, v) => {
            v.iter_mut().for_each(|a| this_expr(a, c, locals))
        }
        ExprKind::SizeCast { width, e, .. } => {
            this_expr(width, c, locals);
            this_expr(e, c, locals);
        }
        ExprKind::Repl(n, v) => {
            this_expr(n, c, locals);
            v.iter_mut().for_each(|a| this_expr(a, c, locals));
        }
        ExprKind::MethodCall(o, _, args) => {
            this_expr(o, c, locals);
            args.iter_mut().for_each(|a| this_expr(a, c, locals));
        }
        ExprKind::ArrayWith { arr, with, .. } => {
            this_expr(arr, c, locals);
            this_expr(with, c, locals);
        }
        ExprKind::Randomize { obj, vars, with, .. } => {
            // (of another object: its members come first, `bind_with`; the class's are
            // `local::this.n` until then)
            let other;
            let c = match obj {
                Some(o) => {
                    this_expr(o, c, locals);
                    other = Ctx { names: c.names, obj: ExprKind::Ident(CALLER.into()).into(), only: None, binds: None };
                    &other
                }
                None => c,
            };
            vars.iter_mut().for_each(|a| this_expr(a, c, locals));
            let mut l = locals.to_vec();
            for it in with.iter_mut().flatten() {
                this_citem(it, c, &mut l);
            }
        }
        ExprKind::NewArray(n, init) => {
            this_expr(n, c, locals);
            if let Some(i) = init {
                this_expr(i, c, locals);
            }
        }
        ExprKind::Pattern(_, items) => {
            for it in items {
                match it {
                    PatItem::Pos(x) | PatItem::Key(_, x) | PatItem::Default(x) | PatItem::Type(_, x) => this_expr(x, c, locals),
                    PatItem::Index(k, x) => {
                        this_expr(k, c, locals);
                        this_expr(x, c, locals);
                    }
                    PatItem::Repl(n, v) => {
                        this_expr(n, c, locals);
                        v.iter_mut().for_each(|x| this_expr(x, c, locals));
                    }
                }
            }
        }
        _ => {}
    }
}

/// A call `m(...)` of a static method of the class.
fn static_call(n: &str, c: &Ctx, locals: &[String]) -> bool {
    c.has(&c.names.static_methods, n) && !locals.iter().any(|l| l == n)
}

/// A call `m(...)` / `p.m(...)` of a method through `this`: (object, method).
fn this_call(n: &str, c: &Ctx, locals: &[String]) -> Option<(Expr, String)> {
    match n.rsplit_once('.') {
        // (a local of the same name, e.g. a function's own result variable, is no
        // subroutine: a call names the method)
        None if c.has(&c.names.methods, n) => Some((c.obj.clone(), n.to_string())),
        Some((obj, m)) => {
            let parts: Vec<&str> = obj.split('.').collect();
            if !this_name(seg_name(parts[0]), c, locals) {
                return None;
            }
            let mut x: Option<Expr> = None;
            for p in &parts {
                let mut e: Expr = match x {
                    Some(x) => ExprKind::Member(Box::new(x), seg_name(p).to_string()).into(),
                    None => c.named(seg_name(p)),
                };
                // `q[i].m()`: an element of an array property (`name[@N]` / `name[N]`)
                if let Some(i) = p.strip_suffix(']').and_then(|q| q.split_once('[')).map(|x| x.1) {
                    let mut k = match i.strip_prefix('@') {
                        Some(n) => ferrooxide_front::lower::hier_index_expr(n.parse().ok()?)?,
                        None => ExprKind::Num(Number {
                            size: None,
                            signed: true,
                            base: 10,
                            based: false,
                            digits: i.parse::<u64>().ok()?.to_string(),
                            fill: false,
                        })
                        .into(),
                    };
                    this_expr(&mut k, c, locals);
                    e = ExprKind::Index(Box::new(e), Box::new(k)).into();
                }
                x = Some(e);
            }
            Some((x?, m.to_string()))
        }
        None => None,
    }
}

/// The name of a hierarchical segment without its index (`q[@3]` -> `q`).
fn seg_name(p: &str) -> &str {
    p.split_once('[').map_or(p, |x| x.0)
}

/// `this.` before the class's names in a statement; `locals` grows with block declarations.
/// `this_expr` of a constraint item (the variables of `foreach` are locals).
fn this_citem(it: &mut CItem, c: &Ctx, locals: &mut Vec<String>) {
    match it {
        CItem::Expr { e, .. } | CItem::DisableSoft(e) => this_expr(e, c, locals),
        CItem::Inside { e, set, .. } => {
            this_expr(e, c, locals);
            for (a, b) in set {
                this_expr(a, c, locals);
                if let Some(b) = b {
                    this_expr(b, c, locals);
                }
            }
        }
        CItem::Dist { e, items, .. } => {
            this_expr(e, c, locals);
            for d in items {
                this_expr(&mut d.lo, c, locals);
                if let Some(h) = &mut d.hi {
                    this_expr(h, c, locals);
                }
                this_expr(&mut d.weight, c, locals);
            }
        }
        CItem::Implies(g, v) => {
            this_expr(g, c, locals);
            v.iter_mut().for_each(|x| this_citem(x, c, locals));
        }
        CItem::If(g, a, b) => {
            this_expr(g, c, locals);
            a.iter_mut().chain(b.iter_mut()).for_each(|x| this_citem(x, c, locals));
        }
        CItem::Foreach { arr, vars, items } => {
            this_expr(arr, c, locals);
            let n = locals.len();
            locals.extend(vars.iter().flatten().cloned());
            items.iter_mut().for_each(|x| this_citem(x, c, locals));
            locals.truncate(n);
        }
        CItem::Unique(v) => v.iter_mut().for_each(|x| this_expr(x, c, locals)),
        CItem::SolveBefore => {}
    }
}

/// `this_expr` of the parts of a condition with patterns, each seeing the pattern variables
/// of those before it; `locals` gets all of them.
fn this_cond_parts(parts: &mut [CondPart], c: &Ctx, locals: &mut Vec<String>) {
    for p in parts {
        match p {
            CondPart::Expr(e) => this_expr(e, c, locals),
            CondPart::Matches(e, q) => {
                this_expr(e, c, locals);
                q.for_each_expr_mut(&mut |x| this_expr(x, c, locals));
                q.vars(locals);
            }
        }
    }
}

/// Make the class's names in a statement explicit (`locals`: the names its blocks declare).
fn this_stmt(s: &mut Stmt, c: &Ctx, locals: &mut Vec<String>) {
    let ex = |e: &mut Expr, l: &[String]| this_expr(e, c, l);
    match s {
        Stmt::Block { decls, stmts, .. } => {
            let n = locals.len();
            for d in decls.iter_mut() {
                for dl in &mut d.names {
                    if let Some(e) = &mut dl.init {
                        this_expr(e, c, locals);
                    }
                    locals.push(dl.name.clone());
                }
            }
            stmts.iter_mut().for_each(|x| this_stmt(x, c, locals));
            locals.truncate(n);
        }
        Stmt::Assign { lhs, rhs, timing, .. } => {
            ex(lhs, locals);
            ex(rhs, locals);
            if let Some(t) = timing {
                this_timing(t, c, locals);
            }
        }
        Stmt::If { cond, then_s, else_s, .. } => {
            ex(cond, locals);
            this_stmt(then_s, c, locals);
            if let Some(e) = else_s {
                this_stmt(e, c, locals);
            }
        }
        Stmt::IfMatches { cond, then_s, else_s, .. } => {
            let n = locals.len();
            this_cond_parts(cond, c, locals);
            this_stmt(then_s, c, locals);
            locals.truncate(n);
            if let Some(e) = else_s {
                this_stmt(e, c, locals);
            }
        }
        Stmt::CaseMatches { expr, items, default, .. } => {
            ex(expr, locals);
            for it in items {
                it.pattern.for_each_expr_mut(&mut |e| this_expr(e, c, locals));
                let n = locals.len();
                it.pattern.vars(locals);
                if let Some(g) = &mut it.guard {
                    this_expr(g, c, locals);
                }
                this_stmt(&mut it.body, c, locals);
                locals.truncate(n);
            }
            if let Some(d) = default {
                this_stmt(d, c, locals);
            }
        }
        Stmt::Case { expr, arms, default, .. } => {
            ex(expr, locals);
            for (labels, body) in arms {
                labels.iter_mut().for_each(|l| ex(l, locals));
                this_stmt(body, c, locals);
            }
            if let Some(d) = default {
                this_stmt(d, c, locals);
            }
        }
        Stmt::For { init, cond, step, body, .. } => {
            this_stmt(init, c, locals);
            ex(cond, locals);
            this_stmt(step, c, locals);
            this_stmt(body, c, locals);
        }
        Stmt::While { cond, body, .. } | Stmt::DoWhile { cond, body, .. } | Stmt::Wait { cond, body, .. } => {
            ex(cond, locals);
            this_stmt(body, c, locals);
        }
        Stmt::Repeat { count, body, .. } => {
            ex(count, locals);
            this_stmt(body, c, locals);
        }
        Stmt::Forever { body, .. } => this_stmt(body, c, locals),
        Stmt::Foreach { array, vars, body, .. } => {
            ex(array, locals);
            let n = locals.len();
            locals.extend(vars.iter().flatten().cloned());
            this_stmt(body, c, locals);
            locals.truncate(n);
        }
        Stmt::Timed { timing, body, .. } => {
            this_timing(timing, c, locals);
            this_stmt(body, c, locals);
        }
        Stmt::SysTask { args, .. } => args.iter_mut().flatten().for_each(|a| ex(a, locals)),
        Stmt::TaskCall { name, args, line } => {
            args.iter_mut().for_each(|a| ex(a, locals));
            if static_call(name, c, locals) {
                *s = Stmt::StaticCall { class: ClassRef::named(c.names.name.clone()), name: name.clone(), args: std::mem::take(args), line: *line };
            } else if let Some((obj, m)) = this_call(name, c, locals) {
                *s = Stmt::MethodCall { obj, name: m, args: std::mem::take(args), line: *line };
            }
        }
        Stmt::MethodCall { obj, args, .. } => {
            ex(obj, locals);
            args.iter_mut().for_each(|a| ex(a, locals));
        }
        Stmt::StaticCall { args, .. } => args.iter_mut().for_each(|a| ex(a, locals)),
        Stmt::Force { lhs, rhs, .. } => {
            ex(lhs, locals);
            if let Some(r) = rhs {
                ex(r, locals);
            }
        }
        Stmt::Return { value: Some(v), .. } | Stmt::Discard { e: v, .. } | Stmt::Trigger { target: v, .. } => ex(v, locals),
        Stmt::Deferred { cond, pass, fail, .. } => {
            ex(cond, locals);
            this_stmt(pass, c, locals);
            this_stmt(fail, c, locals);
        }
        _ => {}
    }
}

/// Make the class's names in a delay or event control explicit.
fn this_timing(t: &mut Timing, c: &Ctx, locals: &[String]) {
    let ctl = |ec: &mut EventCtl| {
        if let EventCtl::List(v) = ec {
            v.iter_mut().for_each(|(_, e)| this_expr(e, c, locals));
        }
    };
    match t {
        Timing::Delay(e) | Timing::Cycle(e) => this_expr(e, c, locals),
        Timing::Event(ec) => ctl(ec),
        Timing::Repeat(e, ec) => {
            this_expr(e, c, locals);
            ctl(ec);
        }
    }
}
