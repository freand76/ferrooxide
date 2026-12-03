//! The meaning of names the lowering leaves as written: a dotted name `a.b.c` is a
//! hierarchical name, or members of a variable (a class handle, a struct, an element of an
//! array of them) from the longest prefix that is one; `a.b.f(..)` a task or function of a
//! scope, or a method of such a variable; `C::x` of a static property its variable. Each
//! statement's own expressions are given their meaning before it is compiled
//! (`names_stmt`), as the virtual interface accesses are (`vif.rs`).

use crate::types::Type;
use crate::{Compiler, Sym, NONE};
use ferrooxide_front::ast::*;

impl<'a> Compiler<'a> {
    /// Statement `st` with its names given their meaning (see the module doc); None when
    /// none needs it.
    pub(crate) fn names_stmt(&mut self, st: &Stmt, sid: usize) -> Option<Stmt> {
        let task = match st {
            Stmt::TaskCall { name, .. } => self.var_call(name, sid).is_some(),
            _ => false,
        };
        let mut exprs = Self::own_exprs(st);
        // (the values pattern matching tests)
        match st {
            Stmt::CaseMatches { expr, .. } => exprs.push(expr),
            Stmt::IfMatches { cond, .. } => exprs.extend(cond.iter().map(|p| match p {
                CondPart::Expr(e) | CondPart::Matches(e, _) => e,
            })),
            _ => {}
        }
        if !task && !exprs.iter().any(|e| e.any(&|x| self.needs_meaning(x, sid))) {
            return None;
        }
        let mut x = st.clone();
        let mut changed = false;
        // `h.m(args);`: a method of a variable
        if let Stmt::TaskCall { name, args, line } = &x {
            if let Some((obj, m)) = self.var_call(name, sid) {
                x = Stmt::MethodCall { obj, name: m, args: args.clone(), line: *line };
                changed = true;
            }
        }
        Self::stmt_exprs(&mut x, &mut |e| self.give_meaning(e, sid, &mut changed));
        match &mut x {
            Stmt::CaseMatches { expr, .. } => self.give_meaning(expr, sid, &mut changed),
            Stmt::IfMatches { cond, .. } => {
                for p in cond {
                    let (CondPart::Expr(e) | CondPart::Matches(e, _)) = p;
                    self.give_meaning(e, sid, &mut changed);
                }
            }
            _ => {}
        }
        changed.then_some(x)
    }

    /// Whether expression `e` (not those in it) is a name `give_meaning` changes.
    fn needs_meaning(&self, e: &Expr, sid: usize) -> bool {
        match &e.kind {
            ExprKind::ClassMember { .. } => !self.classes.list.is_empty(),
            ExprKind::Hier(p) => self.lookup_hier(p, sid).is_none(),
            ExprKind::Call(n, _) => self.var_call(n, sid).is_some(),
            ExprKind::Member(b, m) => self.enum_member(b, m, sid),
            ExprKind::Type(dt) => self.spec_member_value(dt, sid).is_some(),
            ExprKind::Ident(n) => self.pkg_func_name(n, sid).is_some(),
            _ => false,
        }
    }

    /// `P::f` naming a function of package P (called without parentheses): its call name.
    fn pkg_func_name(&self, n: &str, sid: usize) -> Option<String> {
        let (p, f) = n.split_once("::")?;
        if p.starts_with('$') || self.lookup(n, sid).is_some() {
            return None;
        }
        self.lookup_func(n, sid)?;
        Some(format!("{p}.{f}"))
    }

    /// `C #(..)::T` / `C::T` the parser took for an expression (`$bits(C #(4)::T)`): the type
    /// when the class declares a type of that name.
    fn class_type_member(&self, e: &Expr, sid: usize) -> Option<Expr> {
        let ExprKind::ClassMember { class, name } = &e.kind else { return None };
        if !class.path.is_empty() || !self.class_declares_type(&class.name, name, sid, 0) {
            return None;
        }
        let kind = match class.args {
            Some(_) => TypeKind::SpecMember { class: class.clone(), name: name.clone() },
            None => TypeKind::Named { scope: Some(class.name.clone()), name: name.clone() },
        };
        Some(ExprKind::Type(std::rc::Rc::new(DataType::of(kind, e.line))).into())
    }

    /// `C #(..)::P` the parser took for a type (an argument): a constant or static property
    /// of the class unless the class declares a type of that name.
    fn spec_member_value(&self, dt: &DataType, sid: usize) -> Option<Expr> {
        let TypeKind::SpecMember { class, name } = &dt.kind else { return None };
        if !dt.packed.is_empty() || dt.signed.is_some() || self.class_declares_type(&class.name, name, sid, 0) {
            return None;
        }
        Some(ExprKind::ClassMember { class: class.clone(), name: name.clone() }.into())
    }

    /// Class `class` (as named from scope `sid`), a base class or an interface class of it
    /// declares type `name` (a typedef, type parameter or class).
    fn class_declares_type(&self, class: &str, name: &str, sid: usize, depth: u32) -> bool {
        if depth > 32 {
            return false;
        }
        let quiet = self.classes.quiet.replace(true);
        let c = self.find_class(class, sid);
        self.classes.quiet.set(quiet);
        let Some(c) = c else { return false };
        let d = self.classes.list[c as usize].decl;
        if d.typedefs.iter().any(|t| t.name == name)
            || d.params.iter().any(|p| matches!(p, Item::TypeParam { name: n, .. } if n == name))
            || d.classes.iter().any(|x| matches!(x, Item::Class(k) if k.name == name))
        {
            return true;
        }
        let ds = self.classes.decl_scope.get(&c).copied().unwrap_or(sid);
        d.base.iter().chain(d.interfaces.iter().map(|i| &i.0)).any(|b| self.class_declares_type(b, name, ds, depth + 1))
    }

    /// Expression `e` with its names given their meaning, in place (a continuous
    /// assignment's, a port connection's).
    pub(crate) fn names_expr(&mut self, e: &mut Expr, sid: usize) {
        if e.any(&|x| self.needs_meaning(x, sid)) {
            self.give_meaning(e, sid, &mut false);
        }
    }

    /// `names_expr` of a copy of `e` (a variable's initializer), or `e` itself.
    pub(crate) fn named<'e>(&mut self, e: &'e Expr, sid: usize) -> std::borrow::Cow<'e, Expr> {
        if !e.any(&|x| self.needs_meaning(x, sid)) {
            return std::borrow::Cow::Borrowed(e);
        }
        let mut x = e.clone();
        self.give_meaning(&mut x, sid, &mut false);
        std::borrow::Cow::Owned(x)
    }

    /// `e` and the expressions in it with their names given their meaning.
    fn give_meaning(&mut self, e: &mut Expr, sid: usize, changed: &mut bool) {
        let line = e.line;
        let new = match &e.kind {
            ExprKind::ClassMember { .. } if !self.classes.list.is_empty() => self.class_type_member(e, sid).or_else(|| self.static_lhs(e, sid).ok().flatten()),
            ExprKind::Hier(p) => self.hier_member(e, sid).or_else(|| self.enum_method_call(p, &[], sid)),
            ExprKind::Call(n, args) => self.var_call(n, sid).map(|(obj, m)| ExprKind::MethodCall(Box::new(obj), m, args.clone()).into()),
            // `v.next` of an enum variable named by a path (`P::e.next`): a method call
            ExprKind::Member(b, m) if self.enum_member(b, m, sid) => Some(ExprKind::MethodCall(b.clone(), m.clone(), vec![]).into()),
            ExprKind::Type(dt) => self.spec_member_value(dt, sid),
            ExprKind::Ident(n) => self.pkg_func_name(n, sid).map(|f| ExprKind::Call(f, vec![]).into()),
            _ => None,
        };
        if let Some(mut n) = new {
            n.line = line;
            *e = n;
            *changed = true;
        }
        e.for_each_child_mut(&mut |x| self.give_meaning(x, sid, changed));
    }

    /// `a.b.m` called (`a.b.m(args)`) where `a.b` is a variable or a member of one, and no
    /// task or function of that name exists: (the variable expression, `m`).
    fn var_call(&self, name: &str, sid: usize) -> Option<(Expr, String)> {
        let (base, m) = name.rsplit_once('.')?;
        if self.lookup_func(name, sid).is_some() {
            return None;
        }
        let parts: Vec<String> = base.split('.').map(String::from).collect();
        if let Some(v) = self.var_path(&parts, sid) {
            return Some((v, m.to_string()));
        }
        // (a method of an enum variable)
        let all: Vec<String> = name.split('.').map(String::from).collect();
        match self.enum_method_call(&all, &[], sid)?.kind {
            ExprKind::MethodCall(v, m, _) => Some((*v, m)),
            _ => None,
        }
    }

    /// Variable `s` (or its elements) has members or methods reached by a dotted name: a
    /// class handle, a struct, an array of them, an array of queues (not a string or an
    /// event, whose methods are names of their own).
    pub(crate) fn has_members(&self, s: u32) -> bool {
        match self.sig_type(s) {
            Type::Class(_) => true,
            Type::Dyn { elem, .. } => elem.class != NONE || elem.nested != NONE || self.sigs.elem_layout.contains_key(&s),
            Type::Vec { .. } => self.layout(s).is_some_and(|l| l.fields.is_some()),
            _ => false,
        }
    }

    /// `a.m` (`ExprKind::Hier`) where `a` is a variable with members (`hier_member`), or is
    /// declared after the parameter whose value asks (no name of it is known yet): members
    /// of `a`, read from its declaration (`query.rs`).
    pub(crate) fn later_members(&self, e: &Expr, sid: usize) -> Option<Expr> {
        let ExprKind::Hier(p) = &e.kind else { return None };
        // (of a variable declared before)
        if let Some(m) = self.hier_member(e, sid) {
            return Some(m);
        }
        let (n, index) = seg_split(&p[0])?;
        if self.lookup(n, sid).is_some() || self.scopes[sid].children.contains_key(n) || self.lookup_hier(p, sid).is_some() {
            return None;
        }
        let mut x: Expr = ExprKind::Ident(n.to_string()).into();
        if let Some(i) = index {
            x = ExprKind::Index(Box::new(x), Box::new(i)).into();
        }
        member_chain(x, &p[1..])
    }

    /// The name `path` (one part, or a hierarchical name), which resolves to `sym`, has
    /// members: a variable (`has_members`) or a parameter of a struct type.
    pub(crate) fn sym_has_members(&self, sym: &Sym, path: &[String], sid: usize) -> bool {
        match sym {
            Sym::Sig(s) => self.has_members(*s),
            Sym::Const(_) => {
                let mut q = path.to_vec();
                let l = q.last_mut().unwrap();
                *l = format!("$type:{l}");
                let t = if q.len() == 1 { self.lookup(&q[0], sid) } else { self.lookup_hier(&q, sid) };
                matches!(t, Some(Sym::Type(t)) if t.packed.fields.is_some())
            }
            _ => false,
        }
    }

    /// The dotted name `parts` (segments may carry an index, `a[2]`) as an expression when
    /// it is a name `ok` accepts (with its symbol and the name without the index) or a
    /// member of a variable.
    fn path_expr(&self, parts: &[String], sid: usize, ok: &dyn Fn(&Self, &Sym, &[String]) -> bool) -> Option<Expr> {
        let sym = if parts.len() == 1 { self.lookup(&parts[0], sid) } else { self.lookup_hier(parts, sid) };
        match sym {
            Some(s) if ok(self, &s, parts) => return Some(if parts.len() == 1 { ExprKind::Ident(parts[0].clone()) } else { ExprKind::Hier(parts.to_vec()) }.into()),
            Some(_) => return None,
            None => {}
        }
        // `a[i]`, `x.a[i]`: an element of an array
        let p = parts.last().unwrap();
        if let Some(i) = p.find('[').filter(|_| p.ends_with(']')) {
            let ix = &p[i + 1..p.len() - 1];
            let index = match ix.strip_prefix('@') {
                Some(n) => ferrooxide_front::lower::hier_index_expr(n.parse().ok()?)?,
                None => ExprKind::Num(dec(ix.parse().ok()?)).into(),
            };
            let mut q = parts.to_vec();
            q.last_mut().unwrap().truncate(i);
            if let Some(a) = self.path_expr(&q, sid, ok) {
                return Some(ExprKind::Index(Box::new(a), Box::new(index)).into());
            }
        }
        if parts.len() > 1 {
            return self.hier_member(&ExprKind::Hier(parts.to_vec()).into(), sid);
        }
        None
    }

    /// `path_expr` of a variable or parameter with members.
    fn var_path(&self, parts: &[String], sid: usize) -> Option<Expr> {
        self.path_expr(parts, sid, &|c, s, p| c.sym_has_members(s, p, sid))
    }

    /// `a.b.m` where `a.b` is an enum variable (or an element of an array of one) and `m` an
    /// enum method (IEEE 1800-2017 6.19.5): the call, without parentheses too.
    fn enum_method_call(&self, name: &[String], args: &[Expr], sid: usize) -> Option<Expr> {
        let (m, base) = name.split_last()?;
        if base.is_empty() || !ENUM_METHODS.contains(&m.as_str()) {
            return None;
        }
        let v = self.path_expr(base, sid, &|c, s, _| matches!(s, Sym::Sig(x) if c.enums.sigs.contains_key(x) || c.enums.dyn_sigs.contains_key(x)))?;
        Some(ExprKind::MethodCall(Box::new(v), m.clone(), args.to_vec()).into())
    }
}

impl Compiler<'_> {
    /// `b.m` is an enum method `m` without parentheses of enum variable `b` (a name).
    fn enum_member(&self, b: &Expr, m: &str, sid: usize) -> bool {
        if !ENUM_METHODS.contains(&m) {
            return false;
        }
        let sym = match &b.kind {
            ExprKind::Ident(n) => self.lookup(n, sid),
            ExprKind::Hier(p) => self.lookup_hier(p, sid),
            _ => None,
        };
        matches!(sym, Some(Sym::Sig(s)) if self.enums.sigs.contains_key(&s))
    }
}

/// The methods of enum values (IEEE 1800-2017 6.19.5).
const ENUM_METHODS: [&str; 6] = ["first", "last", "num", "next", "prev", "name"];

/// A segment of a hierarchical name as the lowering writes it: the name and its index
/// (`a[2]`, `a[@k]` for an index that is not a literal).
pub(crate) fn seg_split(seg: &str) -> Option<(&str, Option<Expr>)> {
    let Some(i) = seg.find('[').filter(|_| seg.ends_with(']')) else { return Some((seg, None)) };
    let ix = &seg[i + 1..seg.len() - 1];
    let index = match ix.strip_prefix('@') {
        Some(n) => ferrooxide_front::lower::hier_index_expr(n.parse().ok()?)?,
        None => ExprKind::Num(dec(ix.parse().ok()?)).into(),
    };
    Some((&seg[..i], Some(index)))
}

/// `x` followed by the members `segs` (each with its index, `seg_split`).
pub(crate) fn member_chain(mut x: Expr, segs: &[String]) -> Option<Expr> {
    for m in segs {
        let (n, index) = seg_split(m)?;
        x = ExprKind::Member(Box::new(x), n.to_string()).into();
        if let Some(i) = index {
            x = ExprKind::Index(Box::new(x), Box::new(i)).into();
        }
    }
    Some(x)
}
