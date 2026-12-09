//! Covergroups (IEEE 1800-2017 clause 19), expanded into a class and a sampling function.
//!
//! A covergroup `cg` becomes a class (named `cg`; an embedded covergroup's class is `cg#cg`
//! with a property `cg` of that type in its class) holding the options, the hit counts of
//! each coverpoint and cross (per instance and per type), and the built-in methods
//! (`sample`, `get_coverage`, `get_inst_coverage`, `set_inst_name`, `start`, `stop`). The
//! coverpoint expressions are evaluated by a function `cg#sample` declared beside the
//! covergroup (a method of the enclosing class for an embedded one), where their names mean
//! what they mean in the covergroup; `cg#run` waits for the sampling event. Names with `#`
//! cannot be written in source text.

use super::Lower;
use crate::syntax::kw::Kw;
use crate::syntax::tree::*;
use crate::Result;

/// The bins of one coverpoint, as `cg#sample` finds them.
struct Point {
    /// its label (or the variable it covers), for crosses and messages
    name: String,
    /// the expression sampled
    expr: Expr,
    /// its `iff` condition
    iff: Option<Expr>,
    /// the bins declarations (no `bins`: automatic bins)
    bins: Vec<BinsItem>,
    /// where it is declared
    loc: Loc,
}

/// A small builder of syntax trees at one location.
#[derive(Clone, Copy)]
struct B {
    /// the location of all nodes made
    loc: Loc,
}

impl B {
    /// An expression of kind `k`.
    fn e(self, k: ExprKind) -> Expr {
        Expr::new(k, self.loc)
    }
    /// The name `n`.
    fn id(self, n: &str) -> Expr {
        self.e(ExprKind::Ident(n.into()))
    }
    /// The number `v`.
    fn num(self, v: u64) -> Expr {
        self.e(ExprKind::Num(Number { size: None, signed: true, base: 10, based: false, digits: v.to_string(), fill: false }))
    }
    /// The real number `v`.
    fn real(self, v: f64) -> Expr {
        self.e(ExprKind::Real(v))
    }
    /// The string `s`.
    fn str(self, s: &str) -> Expr {
        self.e(ExprKind::Str(s.into()))
    }
    /// `a.n`
    fn mem(self, a: Expr, n: &str) -> Expr {
        self.e(ExprKind::Member(Box::new(a), n.into()))
    }
    /// `a[i]`
    fn idx(self, a: Expr, i: Expr) -> Expr {
        self.e(ExprKind::Index(Box::new(a), Box::new(i)))
    }
    /// `f(args)`
    fn call(self, f: Expr, args: Vec<Expr>) -> Expr {
        self.e(ExprKind::Call { func: Box::new(f), args: args.into_iter().map(|a| Arg::Pos(Some(a))).collect(), parens: true, with_: None })
    }
    /// `a.n(args)`
    fn meth(self, a: Expr, n: &str, args: Vec<Expr>) -> Expr {
        self.call(self.mem(a, n), args)
    }
    /// The system function call `n(args)`.
    fn sys(self, n: &str, args: Vec<Expr>) -> Expr {
        self.e(ExprKind::SysCall { name: n.into(), args: args.into_iter().map(|a| Arg::Pos(Some(a))).collect(), parens: true })
    }
    /// `a op b`
    fn bin(self, op: BinOp, a: Expr, b: Expr) -> Expr {
        self.e(ExprKind::Binary(op, Box::new(a), Box::new(b)))
    }
    /// `!a`
    fn not(self, a: Expr) -> Expr {
        self.e(ExprKind::Unary(UnOp::LNot, Box::new(a)))
    }
    /// `c ? a : b`
    fn cond(self, c: Expr, a: Expr, b: Expr) -> Expr {
        self.e(ExprKind::Cond(Box::new(c), Box::new(a), Box::new(b)))
    }
    /// `a inside {v}`
    fn inside(self, a: Expr, v: Vec<ValueRange>) -> Expr {
        self.e(ExprKind::Inside(Box::new(a), v))
    }
    /// `ty'(a)`
    fn cast(self, ty: DataType, a: Expr) -> Expr {
        self.e(ExprKind::Cast(CastTarget::Type(Box::new(ty)), Box::new(a)))
    }
    /// `longint'(a)`
    fn long(self, a: Expr) -> Expr {
        self.cast(self.ty(IntKw::Longint), a)
    }
    /// The integer type `k`.
    fn ty(self, k: IntKw) -> DataType {
        DataType { kind: TypeKind::Int(k), signed: None, packed: vec![], loc: self.loc }
    }
    /// The type of kind `k`.
    fn ty_of(self, k: TypeKind) -> DataType {
        DataType { kind: k, signed: None, packed: vec![], loc: self.loc }
    }
    /// The type named `n`.
    fn named(self, n: &str) -> DataType {
        self.ty_of(TypeKind::Named(Box::new(self.name(n))))
    }
    /// The name `n`.
    fn name(self, n: &str) -> Name {
        Name { scopes: vec![], name: n.into(), params: None, loc: self.loc }
    }
    /// A statement of kind `k`.
    fn st(self, k: StmtKind) -> Stmt {
        Stmt { kind: k, label: None, loc: self.loc }
    }
    /// The expression statement `e;`.
    fn ex(self, e: Expr) -> Stmt {
        self.st(StmtKind::Expr(e))
    }
    /// `lhs = rhs;`
    fn set(self, lhs: Expr, rhs: Expr) -> Stmt {
        self.st(StmtKind::Assign { lhs, op: AssignOp::Eq, timing: None, rhs })
    }
    /// `lhs += rhs;`
    fn add(self, lhs: Expr, rhs: Expr) -> Stmt {
        self.st(StmtKind::Assign { lhs, op: AssignOp::Add, timing: None, rhs })
    }
    /// `if (c) t else e`
    fn if_(self, c: Expr, t: Stmt, e: Option<Stmt>) -> Stmt {
        self.st(StmtKind::If { qual: None, cond: c, then_: Box::new(t), else_: e.map(Box::new) })
    }
    /// `begin decls stmts end`
    fn block(self, decls: Vec<Item>, stmts: Vec<Stmt>) -> Stmt {
        self.st(StmtKind::Block { fork: None, name: None, decls, stmts })
    }
    /// `return e;`
    fn ret(self, e: Expr) -> Stmt {
        self.st(StmtKind::Return(Some(e)))
    }
    /// `foreach (a[v]) body`
    fn foreach(self, a: Expr, v: &str, body: Stmt) -> Stmt {
        self.st(StmtKind::Foreach { array: a, vars: vec![Some(v.into())], body: Box::new(body) })
    }
    /// A variable `ty name dims = init;`.
    fn var(self, ty: DataType, n: &str, dims: Vec<Dim>, init: Option<Expr>) -> Item {
        Item::Var(VarDecl { const_: false, var: false, lifetime: None, ty, decls: vec![Declarator { name: n.into(), dims, init, loc: self.loc }], loc: self.loc })
    }
    /// A property (`static`: of the class).
    fn prop(self, is_static: bool, ty: DataType, n: &str, dims: Vec<Dim>, init: Option<Expr>) -> ClassItem {
        ClassItem::Property { quals: if is_static { vec![Kw::Static] } else { vec![] }, decl: self.var(ty, n, dims, init) }
    }
    /// An input port `ty n = default`.
    fn port(self, ty: DataType, n: &str, default: Option<Expr>) -> TfPort {
        TfPort { local: false, dir: Some(Dir::Input), var: false, ty: Some(ty), name: n.into(), dims: vec![], default, loc: self.loc }
    }
    /// A function or task (`ret` None: a task).
    fn sub(self, quals: Vec<Kw>, ret: Option<DataType>, n: &str, ports: Vec<TfPort>, decls: Vec<Item>, stmts: Vec<Stmt>) -> Subroutine {
        Subroutine {
            is_task: ret.is_none(),
            quals,
            lifetime: Some(Lifetime::Automatic),
            ret,
            name: self.name(n),
            iface: None,
            ports: Some(ports),
            body: Some((decls, stmts)),
            loc: self.loc,
        }
    }
    /// `if (h.exists(k)) h[k]++; else h[k] = 1;`
    fn bump(self, h: Expr, k: Expr) -> Stmt {
        let inc = self.ex(self.e(ExprKind::IncDec { prefix: false, inc: true, e: Box::new(self.idx(h.clone(), k.clone())) }));
        self.if_(self.meth(h.clone(), "exists", vec![k.clone()]), inc, Some(self.set(self.idx(h, k), self.num(1))))
    }
    /// The number of values of a value range (a `longint`).
    fn size(self, r: &ValueRange) -> Expr {
        match r {
            ValueRange::Value(_) => self.num(1),
            ValueRange::Range(lo, hi) => self.bin(BinOp::Add, self.long(self.bin(BinOp::Sub, hi.clone(), lo.clone())), self.num(1)),
        }
    }
    /// The sum of expressions (0 for none).
    fn sum(self, v: Vec<Expr>) -> Expr {
        v.into_iter().reduce(|a, b| self.bin(BinOp::Add, a, b)).unwrap_or_else(|| self.num(0))
    }
}

/// The `option` members (IEEE 1800-2017 19.7, table 19-2) with their defaults.
const OPTIONS: &[(&str, Option<u64>)] = &[
    ("name", None),
    ("weight", Some(1)),
    ("goal", Some(100)),
    ("comment", None),
    ("at_least", Some(1)),
    ("auto_bin_max", Some(64)),
    ("cross_num_print_missing", Some(0)),
    ("detect_overlap", Some(0)),
    ("per_instance", Some(0)),
    ("get_inst_coverage", Some(0)),
];

/// The `type_option` members (19.7, table 19-3) with their defaults.
const TYPE_OPTIONS: &[(&str, Option<u64>)] = &[("weight", Some(1)), ("goal", Some(100)), ("comment", None), ("strobe", Some(0)), ("merge_instances", Some(0)), ("distribute_first", Some(0))];

impl Lower {
    /// The items a covergroup outside a class declares (see `cover_expand`).
    pub(crate) fn cover_items(&mut self, cg: &Covergroup) -> Result<Vec<Item>> {
        Ok(self
            .cover_expand(cg, None)?
            .into_iter()
            .map(|x| match x {
                ClassItem::Item(i) => i,
                ClassItem::Method(s) => Item::Subroutine(s),
                ClassItem::Property { decl, .. } => decl,
                ClassItem::Constraint(_) => unreachable!(),
            })
            .collect())
    }

    /// A class with its embedded covergroups expanded (IEEE 1800-2017 19.4).
    pub(crate) fn cover_in_class(&mut self, c: &ClassDecl) -> Result<ClassDecl> {
        let mut items = Vec::new();
        for it in &c.items {
            match it {
                ClassItem::Item(Item::Covergroup(cg)) => items.extend(self.cover_expand(cg, Some(&c.name))?),
                _ => items.push(it.clone()),
            }
        }
        Ok(ClassDecl { items, ..c.clone() })
    }

    /// The items a covergroup declares: its class (first) and its sampling function and
    /// task; an embedded one (in class `owner`) also the property holding it.
    pub(crate) fn cover_expand(&mut self, cg: &Covergroup, owner: Option<&str>) -> Result<Vec<ClassItem>> {
        let b = B { loc: cg.loc };
        if cg.extends.is_some() {
            return self.unsupported(cg.loc, "a covergroup that extends another (IEEE 1800-2023)");
        }
        let cls = if owner.is_some() { format!("{}#cg", cg.name) } else { cg.name.clone() };
        if owner.is_some() {
            self.cover_embedded.insert(cls.clone());
        }
        // the ports: properties of the object, arguments of the sampling function
        let mut ports: Vec<(String, DataType, Option<Expr>)> = Vec::new();
        let mut prev: Option<DataType> = None;
        for p in &cg.ports {
            match p.dir {
                None | Some(Dir::Input) => {}
                Some(Dir::Ref) | Some(Dir::ConstRef) => return self.unsupported(p.loc, "a `ref` argument of a covergroup"),
                Some(_) => return self.err(p.loc, "a covergroup argument is `input` or `ref` (IEEE 1800-2017 19.3)"),
            }
            if !p.dims.is_empty() {
                return self.unsupported(p.loc, "an unpacked array argument of a covergroup");
            }
            let ty = match (&p.ty, &prev) {
                (Some(t), _) => t.clone(),
                (None, Some(t)) => t.clone(),
                (None, None) => b.ty(IntKw::Logic),
            };
            prev = Some(ty.clone());
            ports.push((p.name.clone(), ty, p.default.clone()));
        }
        let sargs: Vec<TfPort> = match &cg.event {
            Some(CoverEvent::Sample(v)) => v.clone(),
            _ => vec![],
        };
        if let Some(p) = sargs.iter().find(|p| matches!(p.dir, Some(Dir::Output | Dir::Inout | Dir::Ref | Dir::ConstRef))) {
            return self.err(p.loc, "an argument of a covergroup's `sample` is an input (IEEE 1800-2017 19.8.1)");
        }
        let event = match &cg.event {
            Some(CoverEvent::Event(ev)) => Some(ev.clone()),
            Some(CoverEvent::Block(e)) => return self.unsupported(e.loc, "a block event `@@(...)` of a covergroup"),
            _ => None,
        };

        // the coverpoints and crosses, in order; (item index, coverpoint index) of each
        let mut points: Vec<Point> = Vec::new();
        let mut crosses: Vec<(String, Vec<usize>, Option<Expr>, Loc)> = Vec::new();
        // the items in order: Ok(coverpoint) / Err(cross)
        let mut order: Vec<std::result::Result<usize, usize>> = Vec::new();
        // the options in the order written: (type_option, name, value); item options
        let mut group_opts: Vec<(bool, String, Expr)> = Vec::new();
        let mut item_opts: Vec<(usize, String, Expr, Loc)> = Vec::new();
        for it in &cg.items {
            match it {
                CoverItem::Option { type_option, name, value } => group_opts.push((*type_option, name.clone(), value.clone())),
                CoverItem::Coverpoint(cp) => {
                    if let Some(t) = &cp.ty {
                        return self.unsupported(t.loc, "a coverpoint with a data type");
                    }
                    let name = match (&cp.label, &cp.expr.kind) {
                        (Some(l), _) => l.clone(),
                        (None, ExprKind::Ident(n)) => n.clone(),
                        (None, _) => format!("#{}", points.len()),
                    };
                    let mut bins = Vec::new();
                    for bi in &cp.bins {
                        if let Some((n, v)) = &bi.option {
                            item_opts.push((order.len(), n.clone(), v.clone(), bi.loc));
                        } else {
                            bins.push(bi.clone());
                        }
                    }
                    order.push(Ok(points.len()));
                    points.push(Point { name, expr: cp.expr.clone(), iff: cp.iff.clone(), bins, loc: cp.loc });
                }
                CoverItem::Cross(x) => {
                    let mut ids = Vec::new();
                    for e in &x.items {
                        let ExprKind::Ident(n) = &e.kind else { return self.unsupported(e.loc, "a cross of this item") };
                        let i = match points.iter().position(|p| &p.name == n) {
                            Some(i) => i,
                            // a variable crossed: an implicit coverpoint (IEEE 1800-2017 19.6)
                            None => {
                                points.push(Point { name: n.clone(), expr: e.clone(), iff: None, bins: vec![], loc: e.loc });
                                points.len() - 1
                            }
                        };
                        ids.push(i);
                    }
                    for bi in &x.bins {
                        match &bi.option {
                            Some((n, v)) => item_opts.push((order.len(), n.clone(), v.clone(), bi.loc)),
                            None => return self.unsupported(bi.loc, "bins of a cross"),
                        }
                    }
                    let name = x.label.clone().unwrap_or_else(|| format!("#x{}", crosses.len()));
                    order.push(Err(crosses.len()));
                    crosses.push((name, ids, x.iff.clone(), x.loc));
                }
            }
        }

        // per item k: `#n<k>` bins, `#hit<k>`/`#thit<k>` counts, `#w<k>` weight, `#al<k>`
        // at_least, `#abm<k>` auto_bin_max (-1: the group's), `#tw<k>` type weight; the
        // per-item data of coverpoints not listed as items is kept too (for crosses)
        let pkey = |p: usize| format!("p{p}");
        let xkey = |x: usize| format!("x{x}");
        let key_of = |o: &std::result::Result<usize, usize>| match o {
            Ok(p) => pkey(*p),
            Err(x) => xkey(*x),
        };
        let mut items: Vec<ClassItem> = Vec::new();
        let mut opt_members: Vec<StructMember> = Vec::new();
        for (n, d) in OPTIONS {
            let ty = if d.is_none() { b.ty_of(TypeKind::String) } else { b.ty(IntKw::Int) };
            opt_members.push(StructMember { rand: None, ty, decls: vec![Declarator { name: (*n).into(), dims: vec![], init: None, loc: b.loc }], loc: b.loc });
        }
        let opt_ty = b.ty_of(TypeKind::Struct(Box::new(StructType { union: false, tagged: false, soft: false, packed: false, members: opt_members })));
        let mut topt_members: Vec<StructMember> = Vec::new();
        for (n, d) in TYPE_OPTIONS {
            let ty = if d.is_none() { b.ty_of(TypeKind::String) } else { b.ty(IntKw::Int) };
            topt_members.push(StructMember { rand: None, ty, decls: vec![Declarator { name: (*n).into(), dims: vec![], init: None, loc: b.loc }], loc: b.loc });
        }
        let topt_ty = b.ty_of(TypeKind::Struct(Box::new(StructType { union: false, tagged: false, soft: false, packed: false, members: topt_members })));
        items.push(b.prop(false, opt_ty, "option", vec![], None));
        items.push(b.prop(true, topt_ty, "type_option", vec![], None));
        items.push(b.prop(true, b.ty(IntKw::Bit), "#tinit", vec![], None));
        if let Some(o) = owner {
            items.push(b.prop(false, b.named(o), "#owner", vec![], None));
        }
        for (n, ty, _) in &ports {
            items.push(b.prop(false, ty.clone(), n, vec![], None));
        }
        items.push(b.prop(false, b.ty(IntKw::Bit), "#on", vec![], Some(b.num(1))));
        items.push(b.prop(true, b.named(&cls), "#all", vec![Dim::Queue(None)], None));
        let long = b.ty(IntKw::Longint);
        let assoc = || vec![Dim::Assoc(Some(b.ty(IntKw::Longint)))];
        let mut keys: Vec<String> = (0..points.len()).map(pkey).collect();
        keys.extend((0..crosses.len()).map(xkey));
        for k in &keys {
            items.push(b.prop(false, long.clone(), &format!("#n{k}"), vec![], None));
            items.push(b.prop(true, long.clone(), &format!("#tn{k}"), vec![], None));
            items.push(b.prop(false, b.ty(IntKw::Int), &format!("#hit{k}"), assoc(), None));
            items.push(b.prop(true, b.ty(IntKw::Int), &format!("#thit{k}"), assoc(), None));
            items.push(b.prop(false, b.ty(IntKw::Int), &format!("#w{k}"), vec![], Some(b.num(1))));
            items.push(b.prop(true, b.ty(IntKw::Int), &format!("#tw{k}"), vec![], Some(b.num(1))));
            items.push(b.prop(false, b.ty(IntKw::Int), &format!("#al{k}"), vec![], Some(b.e(ExprKind::Unary(UnOp::Neg, Box::new(b.num(1)))))));
            items.push(b.prop(false, b.ty(IntKw::Int), &format!("#abm{k}"), vec![], Some(b.e(ExprKind::Unary(UnOp::Neg, Box::new(b.num(1)))))));
        }
        let this = || b.e(ExprKind::This);
        let me = |n: &str| b.mem(this(), n);

        // new([owner,] ports)
        let mut nports = Vec::new();
        let mut nst = Vec::new();
        if let Some(o) = owner {
            nports.push(b.port(b.named(o), "#o", None));
            nst.push(b.set(me("#owner"), b.id("#o")));
        }
        for (n, ty, d) in &ports {
            nports.push(b.port(ty.clone(), n, d.clone()));
            nst.push(b.set(me(n), b.id(n)));
        }
        for (n, d) in OPTIONS {
            let v = match d {
                Some(v) => b.num(*v),
                None => b.str(""),
            };
            nst.push(b.set(b.mem(me("option"), n), v));
        }
        let mut tinit = Vec::new();
        for (n, d) in TYPE_OPTIONS {
            let v = match d {
                Some(v) => b.num(*v),
                None => b.str(""),
            };
            tinit.push(b.set(b.mem(b.id("type_option"), n), v));
        }
        tinit.push(b.set(b.id("#tinit"), b.num(1)));
        nst.push(b.if_(b.not(b.id("#tinit")), b.block(vec![], tinit), None));
        for (ty_opt, n, v) in &group_opts {
            let base = if *ty_opt { b.id("type_option") } else { me("option") };
            nst.push(b.set(b.mem(base, n), v.clone()));
        }
        for (k, n, v, loc) in &item_opts {
            let key = key_of(&order[*k]);
            let m = match n.as_str() {
                "weight" => format!("#w{key}"),
                "at_least" => format!("#al{key}"),
                "auto_bin_max" if order[*k].is_ok() => format!("#abm{key}"),
                // (no effect on the numbers ferrooxide reports)
                "goal" | "comment" | "detect_overlap" | "cross_num_print_missing" => continue,
                _ => return self.unsupported(*loc, &format!("option '{n}' of a coverpoint or cross")),
            };
            nst.push(b.set(me(&m), v.clone()));
        }
        nst.push(b.ex(b.meth(b.id("#all"), "push_back", vec![this()])));
        let owner_pre = |e: Expr| if owner.is_some() { b.mem(me("#owner"), match &e.kind { ExprKind::Ident(n) => n, _ => unreachable!() }) } else { e };
        let port_args = || ports.iter().map(|(n, ..)| me(n)).collect::<Vec<_>>();
        if event.is_some() {
            let mut a = vec![this()];
            a.extend(port_args());
            let run = b.call(owner_pre(b.id(&format!("{}#run", cg.name))), a);
            nst.push(b.st(StmtKind::Block { fork: Some(Join::None), name: None, decls: vec![], stmts: vec![b.ex(run)] }));
        }
        items.push(ClassItem::Method(Box::new(b.sub(vec![], Some(b.ty_of(TypeKind::Void)), "new", nports, vec![], nst))));

        // sample(args): the sampling function of the enclosing scope
        let mut sa = vec![this()];
        sa.extend(port_args());
        sa.extend(sargs.iter().map(|p| b.id(&p.name)));
        let samp = b.call(owner_pre(b.id(&format!("{}#sample", cg.name))), sa);
        items.push(ClassItem::Method(Box::new(b.sub(vec![], Some(b.ty_of(TypeKind::Void)), "sample", sargs.clone(), vec![], vec![b.ex(samp)]))));

        // the coverage of the items: sum of weight * coverage over the sum of weights
        // (IEEE 1800-2017 19.11); `inst`: of this instance, else merged for the type
        let cov_body = |inst: bool| -> Vec<Stmt> {
            let mut st = vec![b.set(b.id("#s"), b.real(0.0)), b.set(b.id("#ws"), b.real(0.0))];
            for o in &order {
                let k = key_of(o);
                let (n, h, w) = if inst { (me(&format!("#n{k}")), me(&format!("#hit{k}")), me(&format!("#w{k}"))) } else { (b.id(&format!("#tn{k}")), b.id(&format!("#thit{k}")), b.id(&format!("#tw{k}"))) };
                let al = if inst {
                    let a = me(&format!("#al{k}"));
                    b.cond(b.bin(BinOp::Ge, a.clone(), b.num(0)), a, b.mem(me("option"), "at_least"))
                } else {
                    b.num(1)
                };
                let count = b.if_(b.bin(BinOp::Ge, b.idx(h.clone(), b.id("#k")), al), b.ex(b.e(ExprKind::IncDec { prefix: false, inc: true, e: Box::new(b.id("#c")) })), None);
                let mut s = vec![b.set(b.id("#c"), b.num(0)), b.foreach(h, "#k", count)];
                s.push(b.if_(
                    b.bin(BinOp::Gt, n.clone(), b.num(0)),
                    b.add(b.id("#s"), b.bin(BinOp::Div, b.bin(BinOp::Mul, b.bin(BinOp::Mul, w.clone(), b.real(100.0)), b.id("#c")), n)),
                    None,
                ));
                s.push(b.add(b.id("#ws"), w));
                st.push(b.block(vec![], s));
            }
            st.push(b.ret(b.cond(b.bin(BinOp::Gt, b.id("#ws"), b.real(0.0)), b.bin(BinOp::Div, b.id("#s"), b.id("#ws")), b.real(0.0))));
            st
        };
        let cov_decls = || vec![b.var(b.ty_of(TypeKind::Real(RealKw::Real)), "#s", vec![], None), b.var(b.ty_of(TypeKind::Real(RealKw::Real)), "#ws", vec![], None), b.var(b.ty(IntKw::Int), "#c", vec![], None)];
        let real = b.ty_of(TypeKind::Real(RealKw::Real));
        items.push(ClassItem::Method(Box::new(b.sub(vec![], Some(real.clone()), "#icov", vec![], cov_decls(), cov_body(true)))));
        // type coverage: merged bins, or the weighted average of the instances (19.11.3)
        let mut tst = vec![b.if_(b.mem(b.id("type_option"), "merge_instances"), b.block(vec![], cov_body(false)), None)];
        let inst = b.idx(b.id("#all"), b.id("#i"));
        let ow = b.mem(b.mem(inst.clone(), "option"), "weight");
        tst.push(b.set(b.id("#s"), b.real(0.0)));
        tst.push(b.set(b.id("#ws"), b.real(0.0)));
        tst.push(b.foreach(b.id("#all"), "#i", b.block(vec![], vec![b.add(b.id("#s"), b.bin(BinOp::Mul, ow.clone(), b.meth(inst.clone(), "#icov", vec![]))), b.add(b.id("#ws"), ow)])));
        tst.push(b.ret(b.cond(b.bin(BinOp::Gt, b.id("#ws"), b.real(0.0)), b.bin(BinOp::Div, b.id("#s"), b.id("#ws")), b.real(0.0))));
        items.push(ClassItem::Method(Box::new(b.sub(vec![Kw::Static], Some(real.clone()), "get_coverage", vec![], cov_decls(), tst))));
        // (19.7: without get_inst_coverage, a merged type's instances report its coverage)
        let gic = b.if_(
            b.bin(BinOp::LAnd, b.mem(b.id("type_option"), "merge_instances"), b.not(b.mem(me("option"), "get_inst_coverage"))),
            b.ret(b.call(b.id("get_coverage"), vec![])),
            Some(b.ret(b.call(b.id("#icov"), vec![]))),
        );
        items.push(ClassItem::Method(Box::new(b.sub(vec![], Some(real), "get_inst_coverage", vec![], vec![], vec![gic]))));
        items.push(ClassItem::Method(Box::new(b.sub(vec![], Some(b.ty_of(TypeKind::Void)), "set_inst_name", vec![b.port(b.ty_of(TypeKind::String), "#name", None)], vec![], vec![b.set(b.mem(me("option"), "name"), b.id("#name"))]))));
        items.push(ClassItem::Method(Box::new(b.sub(vec![], Some(b.ty_of(TypeKind::Void)), "start", vec![], vec![], vec![b.set(me("#on"), b.num(1))]))));
        items.push(ClassItem::Method(Box::new(b.sub(vec![], Some(b.ty_of(TypeKind::Void)), "stop", vec![], vec![], vec![b.set(me("#on"), b.num(0))]))));

        // the sampling function: `cg#sample(cg, ports, sample args)`
        let cgv = || b.id("#cg");
        let mut fports = vec![b.port(b.named(&cls), "#cg", None)];
        fports.extend(ports.iter().map(|(n, ty, _)| b.port(ty.clone(), n, None)));
        fports.extend(sargs.iter().cloned());
        let mut fdecls = Vec::new();
        let mut fst = Vec::new();
        for (p, pt) in points.iter().enumerate() {
            let k = pkey(p);
            let h = format!("#h{k}");
            fdecls.push(b.var(long.clone(), &h, vec![Dim::Queue(None)], None));
            let (st, n) = self.point_code(b, pt, &h, &k)?;
            fst.push(b.set(b.mem(cgv(), &format!("#n{k}")), n));
            fst.push(b.set(b.mem(cgv(), &format!("#tn{k}")), b.mem(cgv(), &format!("#n{k}"))));
            fst.push(st);
            let hk = b.idx(b.id(&h), b.id("#j"));
            fst.push(b.foreach(b.id(&h), "#j", b.block(vec![], vec![b.bump(b.mem(cgv(), &format!("#hit{k}")), hk.clone()), b.bump(b.mem(cgv(), &format!("#thit{k}")), hk)])));
        }
        for (x, (_, ids, iff, _)) in crosses.iter().enumerate() {
            let k = xkey(x);
            let nprod = ids.iter().map(|i| b.mem(cgv(), &format!("#n{}", pkey(*i)))).reduce(|a, c| b.bin(BinOp::Mul, a, c)).unwrap();
            fst.push(b.set(b.mem(cgv(), &format!("#n{k}")), nprod));
            fst.push(b.set(b.mem(cgv(), &format!("#tn{k}")), b.mem(cgv(), &format!("#n{k}"))));
            // the combined index of one bin of each coverpoint
            let mut key = None;
            for (j, i) in ids.iter().enumerate() {
                let hv = b.idx(b.id(&format!("#h{}", pkey(*i))), b.id(&format!("#a{j}")));
                key = Some(match key {
                    None => hv,
                    Some(kk) => b.bin(BinOp::Add, b.bin(BinOp::Mul, kk, b.mem(cgv(), &format!("#n{}", pkey(*i)))), hv),
                });
            }
            let key = key.unwrap();
            let mut body = b.block(vec![], vec![b.bump(b.mem(cgv(), &format!("#hit{k}")), key.clone()), b.bump(b.mem(cgv(), &format!("#thit{k}")), key)]);
            for (j, i) in ids.iter().enumerate().rev() {
                body = b.foreach(b.id(&format!("#h{}", pkey(*i))), &format!("#a{j}"), body);
            }
            fst.push(match iff {
                Some(c) => b.if_(c.clone(), body, None),
                None => body,
            });
        }
        let fbody = vec![b.if_(b.mem(cgv(), "#on"), b.block(vec![], fst), None)];
        let samplef = b.sub(vec![], Some(b.ty_of(TypeKind::Void)), &format!("{}#sample", cg.name), fports.clone(), fdecls, fbody);

        let class = ClassDecl { virtual_: false, interface: false, lifetime: None, name: cls.clone(), params: None, extends: None, implements: vec![], items, loc: cg.loc };
        let mut out = vec![ClassItem::Item(Item::Class(Box::new(class)))];
        if owner.is_some() {
            out.push(b.prop(false, b.named(&cls), &cg.name, vec![], None));
        }
        out.push(ClassItem::Method(Box::new(samplef)));
        if let Some(ev) = event {
            // `cg#run(cg, ports)`: sample at each event
            let mut rports = vec![b.port(b.named(&cls), "#cg", None)];
            rports.extend(ports.iter().map(|(n, ty, _)| b.port(ty.clone(), n, None)));
            let body = b.st(StmtKind::Timed { timing: Timing::Event(ev), body: Box::new(b.ex(b.meth(cgv(), "sample", vec![]))) });
            let run = b.sub(vec![], None, &format!("{}#run", cg.name), rports, vec![], vec![b.st(StmtKind::Forever(Box::new(body)))]);
            out.push(ClassItem::Method(Box::new(run)));
        }
        Ok(out)
    }

    /// The statements of `cg#sample` that find the bins coverpoint `p` hits (pushed to
    /// queue `h`), and its number of bins.
    fn point_code(&mut self, b: B, p: &Point, h: &str, k: &str) -> Result<(Stmt, Expr)> {
        let push = |i: Expr| b.ex(b.meth(b.id(h), "push_back", vec![i]));
        let e = || p.expr.clone();
        let cg = || b.id("#cg");
        let abm = || {
            let a = b.mem(cg(), &format!("#abm{k}"));
            b.cond(b.bin(BinOp::Ge, a.clone(), b.num(0)), a, b.mem(b.mem(cg(), "option"), "auto_bin_max"))
        };
        let mut ignore = Vec::new();
        let mut illegal = Vec::new();
        let mut counted = Vec::new();
        let mut sizes = Vec::new();
        let mut explicit = false;
        for bi in &p.bins {
            if bi.with_.is_some() {
                return self.unsupported(bi.loc, "a `with` filter of bins");
            }
            if bi.kind == Some(Kw::Bins) {
                explicit = true;
            }
            let vals = match &bi.values {
                BinsValues::Ranges(v) => v.clone(),
                // values no other bin has: not part of the coverage (19.5.1)
                BinsValues::Default if bi.kind == Some(Kw::Bins) && bi.array.is_none() => continue,
                BinsValues::Default => return self.unsupported(bi.loc, "these `default` bins"),
                BinsValues::Trans(_) | BinsValues::DefaultSequence => return self.unsupported(bi.loc, "transition bins"),
                BinsValues::Expr(x) => return self.unsupported(x.loc, "bins given by a set expression"),
                BinsValues::Select(x) => return self.err(x.loc, "`binsof` selects bins of a cross only"),
            };
            match bi.kind {
                Some(Kw::IgnoreBins) => {
                    ignore.extend(vals);
                    continue;
                }
                Some(Kw::IllegalBins) => {
                    illegal.extend(vals);
                    continue;
                }
                _ => {}
            }
            if bi.wildcard && bi.array.is_some() {
                return self.unsupported(bi.loc, "an array of wildcard bins");
            }
            let off = b.sum(sizes.clone());
            let hit = |c: Expr| match &bi.iff {
                Some(f) => b.bin(BinOp::LAnd, c, f.clone()),
                None => c,
            };
            match &bi.array {
                None => {
                    counted.push(b.if_(hit(b.inside(e(), vals.clone())), push(off), None));
                    sizes.push(b.num(1));
                }
                // one bin per value (in the order written)
                Some(None) => {
                    let mut acc = Vec::new();
                    for r in &vals {
                        if matches!(r, ValueRange::Range(lo, hi) if matches!(lo.kind, ExprKind::Dollar) || matches!(hi.kind, ExprKind::Dollar)) {
                            return self.unsupported(bi.loc, "a `$` bound in an array of bins");
                        }
                        let base = b.bin(BinOp::Add, off.clone(), b.sum(acc.clone()));
                        let at = match r {
                            ValueRange::Value(_) => base,
                            ValueRange::Range(lo, _) => b.bin(BinOp::Add, base, b.long(b.bin(BinOp::Sub, e(), lo.clone()))),
                        };
                        counted.push(b.if_(hit(b.inside(e(), vec![r.clone()])), push(at), None));
                        acc.push(b.size(r));
                    }
                    sizes.push(b.sum(acc));
                }
                // n bins over the values: each floor(T/n) values, the last the rest
                Some(Some(nb)) => {
                    let total = b.sum(vals.iter().map(|r| b.size(r)).collect());
                    let per = b.bin(BinOp::Div, total, nb.clone());
                    let mut acc = Vec::new();
                    for r in &vals {
                        let pos = b.bin(
                            BinOp::Add,
                            b.sum(acc.clone()),
                            match r {
                                ValueRange::Value(_) => b.num(0),
                                ValueRange::Range(lo, _) => b.long(b.bin(BinOp::Sub, e(), lo.clone())),
                            },
                        );
                        let q = b.cond(b.bin(BinOp::Gt, per.clone(), b.num(0)), b.bin(BinOp::Div, pos, per.clone()), b.num(0));
                        let last = b.bin(BinOp::Sub, nb.clone(), b.num(1));
                        let at = b.bin(BinOp::Add, off.clone(), b.cond(b.bin(BinOp::Gt, q.clone(), last.clone()), last, q));
                        counted.push(b.if_(hit(b.inside(e(), vec![r.clone()])), push(at), None));
                        acc.push(b.size(r));
                    }
                    sizes.push(b.long(nb.clone()));
                }
            }
        }
        let n = if explicit {
            b.sum(sizes)
        } else {
            // automatic bins (IEEE 1800-2017 19.5.3): one per value when there are at most
            // auto_bin_max, else auto_bin_max bins of equal size (the last takes the rest);
            // values above 62 bits are binned by their top 62 bits. Ignored and illegal
            // values have no bins (19.5.5, 19.5.6): with a bin per value, those listed
            // (taken as distinct) are not counted; a wider bin they fill alone still is.
            let wb = b.cond(b.bin(BinOp::Gt, b.sys("$bits", vec![e()]), b.num(62)), b.num(62), b.sys("$bits", vec![e()]));
            let v = b.cond(
                b.bin(BinOp::Gt, b.sys("$bits", vec![e()]), b.num(62)),
                b.long(b.bin(BinOp::Shr, b.e(ExprKind::Concat(vec![e()])), b.bin(BinOp::Sub, b.sys("$bits", vec![e()]), b.num(62)))),
                b.long(b.e(ExprKind::Concat(vec![e()]))),
            );
            let all = b.bin(BinOp::Shl, b.long(b.num(1)), wb);
            let size = b.bin(BinOp::Div, all.clone(), abm());
            let i = b.cond(b.bin(BinOp::Le, all.clone(), abm()), v.clone(), b.cond(b.bin(BinOp::Ge, b.bin(BinOp::Div, v.clone(), size.clone()), abm()), b.bin(BinOp::Sub, abm(), b.num(1)), b.bin(BinOp::Div, v, size)));
            counted.push(b.if_(b.not(b.sys("$isunknown", vec![e()])), push(i), None));
            let dollar = |r: &&ValueRange| matches!(r, ValueRange::Range(lo, hi) if matches!(lo.kind, ExprKind::Dollar) || matches!(hi.kind, ExprKind::Dollar));
            let excluded = b.sum(ignore.iter().chain(&illegal).filter(|r| !dollar(r)).map(|r| b.size(r)).collect());
            b.cond(b.bin(BinOp::Le, all.clone(), abm()), b.bin(BinOp::Sub, all, excluded), abm())
        };
        let mut body = b.block(vec![], counted);
        if !illegal.is_empty() {
            let msg = format!("a value of coverpoint {} is in its illegal_bins", p.name);
            let at = B { loc: p.loc };
            body = b.if_(b.inside(e(), illegal), at.ex(at.sys("$error", vec![b.str(&msg)])), Some(body));
        }
        if !ignore.is_empty() {
            body = b.if_(b.not(b.inside(e(), ignore)), body, None);
        }
        let st = vec![body];
        let body = b.block(vec![], st);
        Ok((
            match &p.iff {
                Some(c) => b.if_(c.clone(), body, None),
                None => body,
            },
            n,
        ))
    }
}
