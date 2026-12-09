//! `randomize()` (IEEE 1800-2017 18): code at the call that gives the random variables
//! values satisfying the constraints.
//!
//! An attempt gives the random variables values one after the other, each from what simple
//! constraints on it say: `v op e` (`<`, `<=`, `>`, `>=`, `==`) narrows its range,
//! `v inside {...}` and `v dist {...}` pick from the set (a dist by its weights); a
//! constraint under an implication or `if` counts when its condition holds. Such a rule is
//! used when the random variables in `e` and in the conditions have their values already;
//! the variables are ordered so that this holds as far as it can. Then all constraints are
//! checked; an attempt that fails is repeated, first with the soft constraints, then without
//! them. Without a solution the variables keep their values, `randomize()` gives 0 and a
//! warning is printed. The values are valid solutions, not uniformly distributed among
//! them.

use crate::*;
use crate::types::{DynKind, Type};
use ferrooxide_front::ast::{BinOp, CItem, UnOp};
use rt::{ObjOp, SysFn, Target};

/// The name of the function of a class that `randomize()` calls (`rand_method`).
const RAND_FN: &str = "$randomize";

/// The prefix of the name of a rand property's mode (`rand_mode()`, IEEE 1800-2017 18.8):
/// a hidden 1-bit property (of a static one, a variable of the class's scope).
pub(crate) const RAND_MODE: &str = "$rand_mode:";

/// The prefix of the name of a constraint's mode (`constraint_mode()`, 18.9), as
/// `RAND_MODE`.
pub(crate) const CONSTRAINT_MODE: &str = "$constraint_mode:";

/// Attempts per phase (with soft constraints, without them).
const TRIES: i64 = 1000;

/// Rounds of new values for the objects of rand handles that the constraints name, while
/// the rest has no solution.
const EARLY_ROUNDS: i64 = 20;

/// The most objects of rand handles solved with the object randomized (`Flat`).
const FLAT_MAX: usize = 64;

/// The objects of rand handles the constraints name, solved together with the object
/// randomized (IEEE 1800-2017 18.5.9): their random variables and constraints.
struct Flat {
    /// the objects, parents first
    objs: Vec<FlatObj>,
    /// their random variables
    rv: Vec<RVar>,
    /// their constraints
    items: Vec<Item>,
    /// which of the object's rand handles (by index of `subs`) lead to them
    top: Vec<bool>,
}

/// An object of `Flat`.
struct FlatObj {
    /// its handle, from the randomized object's `this` (`this.a.b`)
    path: Expr,
    /// its class
    class: u32,
    /// whether it is randomized: the rand_mode bits of the handles to it (None: always)
    on: Option<Expr>,
    /// its rand handles the constraints do not name, randomized on their own after a
    /// success: (name, scope of the declaring class, rand_mode bit)
    rest: Vec<(String, usize, Option<Home>)>,
}

/// A random variable: how constraints name it (`this.p`, `obj.p`, `this.a[2]`, `x`) and where
/// its value lives.
#[derive(Clone)]
struct RVar {
    /// the names constraints use for it
    names: Vec<String>,
    /// its width
    w: u32,
    /// signed
    signed: bool,
    /// where its value lives
    home: Home,
    /// a `randc` variable (IEEE 1800-2017 18.4.2): the key of its cycle's state
    cyc: Option<u32>,
    /// where its `rand_mode()` bit lives (None: always random)
    mode: Option<Home>,
}

/// Where a random variable's value lives.
#[derive(Clone)]
enum Home {
    /// bits at `off` of the object
    Prop {
        /// its bit offset
        off: u32,
    },
    /// a variable (`std::randomize(x)`) in scope `sid`
    Var {
        /// the variable
        e: Expr,
        /// the scope of the call
        sid: usize,
    },
}

/// A rand dynamic array or queue property.
struct RDyn {
    /// its name
    name: String,
    /// the scope of the class that declares it
    sid: usize,
    /// a queue (else a dynamic array)
    queue: bool,
    /// a bounded queue: its most elements
    max: Option<u32>,
    /// of handles: their objects are randomized
    objs: bool,
    /// the width of an element (not of handles)
    w: u32,
    /// signed elements
    signed: bool,
    /// the signal holding its new size (a constraint names its size)
    size: Option<u32>,
    /// constraints name its elements: the solving sizes it and gives them values
    solved: bool,
    /// where its `rand_mode()` bit lives
    mode: Option<Home>,
}

/// The elements of a rand dynamic array or queue that constraints name: one random
/// variable, the element at an index that a loop over the array moves, given its values
/// after the other variables.
#[derive(Clone)]
struct Elems {
    /// the array (`this.a`, in scope `sid`)
    arr: Expr,
    /// the scope of the class that declares it
    sid: usize,
    /// the signal of its new size (None: it keeps its size)
    size: Option<u32>,
    /// a queue (else a dynamic array)
    queue: bool,
    /// the loop's index (a variable of the compiler's own)
    iv: Expr,
    /// the element at the index
    var: RVar,
    /// the items on the element at the index
    items: Vec<Item>,
}

/// A soft constraint, made a hard one under a bit of its own.
struct SoftBit {
    /// the signal of its bit (1: it counts)
    sig: u32,
    /// whether it holds, as an expression in a scope (None: not followed)
    holds: Option<(Expr, usize)>,
    /// a slot (1 bit): it was on and did not hold in an attempt of this round
    viol: u32,
}

/// A constraint item with the scope its expressions are compiled in.
#[derive(Clone)]
struct Item {
    /// the constraint item
    it: CItem,
    /// the scope its expressions are compiled in
    sid: usize,
}

/// What a constraint says about one variable, under conditions (expression, value).
struct Rule<'r> {
    /// the conditions it holds under: (condition, value it must have, scope)
    guards: Vec<(&'r Expr, bool, usize)>,
    /// what it says
    kind: RuleKind<'r>,
    /// the scope its expressions are compiled in
    sid: usize,
    /// the other random variables it reads (indexes into the variables)
    deps: Vec<usize>,
}

impl<'r> Rule<'r> {
    /// Its constant bound on the low side (`lo`) or the high side of its variable, and
    /// whether that is strict.
    fn kind_bound(&self, lo: bool) -> Option<(&'r Expr, bool)> {
        match (&self.kind, lo) {
            (RuleKind::Lo(e, s), true) | (RuleKind::Hi(e, s), false) => Some((e, *s)),
            (RuleKind::Eq(e), _) => Some((e, false)),
            _ => None,
        }
    }
}

/// What a rule says about its variable.
enum RuleKind<'r> {
    /// `v > e` (strict) / `v >= e`
    Lo(&'r Expr, bool),
    /// `v < e` / `v <= e`
    Hi(&'r Expr, bool),
    /// `v == e`
    Eq(&'r Expr),
    /// `v inside {...}`
    Inside(&'r [(Expr, Option<Expr>)]),
    /// `v dist {...}`
    Dist(&'r [ferrooxide_front::ast::DistItem]),
}

/// A key for comparing expressions.
fn key(e: &Expr) -> String {
    format!("{e:?}")
}

use crate::types::num;

/// `a op b`
fn bin(op: BinOp, a: Expr, b: Expr) -> Expr {
    ExprKind::Binary(op, Box::new(a), Box::new(b)).into()
}

/// `e` with identifier `name` replaced by `v` (a `foreach` variable by its index).
fn subst_to(e: &Expr, name: &str, v: &Expr) -> Expr {
    let s = |x: &Expr| Box::new(subst_to(x, name, v));
    let k = match &e.kind {
        ExprKind::Ident(n) if n == name => return v.clone(),
        ExprKind::Index(a, b) => ExprKind::Index(s(a), s(b)),
        ExprKind::Range(a, b, c) => ExprKind::Range(s(a), s(b), s(c)),
        ExprKind::IndexedRange(a, b, c, up) => ExprKind::IndexedRange(s(a), s(b), s(c), *up),
        ExprKind::Cond(a, b, c) => ExprKind::Cond(s(a), s(b), s(c)),
        ExprKind::Binary(op, a, b) => ExprKind::Binary(*op, s(a), s(b)),
        ExprKind::Unary(op, a) => ExprKind::Unary(*op, s(a)),
        ExprKind::SizeCast { width, sign, e } => ExprKind::SizeCast { width: s(width), sign: *sign, e: s(e) },
        ExprKind::Member(a, m) => ExprKind::Member(s(a), m.clone()),
        ExprKind::Concat(v2) => ExprKind::Concat(v2.iter().map(|x| subst_to(x, name, v)).collect()),
        ExprKind::Call(f, v2) => ExprKind::Call(f.clone(), v2.iter().map(|x| subst_to(x, name, v)).collect()),
        ExprKind::SysCall(f, v2) => ExprKind::SysCall(f.clone(), v2.iter().map(|x| subst_to(x, name, v)).collect()),
        ExprKind::MethodCall(o, m, v2) => ExprKind::MethodCall(s(o), m.clone(), v2.iter().map(|x| subst_to(x, name, v)).collect()),
        ExprKind::Repl(n, v2) => ExprKind::Repl(s(n), v2.iter().map(|x| subst_to(x, name, v)).collect()),
        _ => return e.clone(),
    };
    Expr::new(k, e.line)
}

/// A constraint item with `name` replaced by `v` (see `subst`).
fn subst_item(it: &CItem, name: &str, v: i64) -> CItem {
    subst_item_to(it, name, &num(v))
}

/// A constraint item with identifier `name` replaced by `v`.
fn subst_item_to(it: &CItem, name: &str, v: &Expr) -> CItem {
    let e = |x: &Expr| subst_to(x, name, v);
    let items = |x: &[CItem]| x.iter().map(|i| subst_item_to(i, name, v)).collect::<Vec<_>>();
    match it {
        CItem::Expr { soft, e: x } => CItem::Expr { soft: *soft, e: e(x) },
        CItem::Inside { soft, e: x, set } => CItem::Inside { soft: *soft, e: e(x), set: set.iter().map(|(a, b)| (e(a), b.as_ref().map(e))).collect() },
        CItem::Dist { soft, e: x, items: d } => CItem::Dist {
            soft: *soft,
            e: e(x),
            items: d.iter().map(|i| ferrooxide_front::ast::DistItem { lo: e(&i.lo), hi: i.hi.as_ref().map(e), per_value: i.per_value, weight: e(&i.weight) }).collect(),
        },
        CItem::Implies(g, v2) => CItem::Implies(e(g), items(v2)),
        CItem::If(g, a, b) => CItem::If(e(g), items(a), items(b)),
        CItem::Foreach { arr, vars, items: v2 } => {
            // (an inner loop's own variable of that name hides it)
            if vars.iter().flatten().any(|x| x == name) {
                return it.clone();
            }
            CItem::Foreach { arr: e(arr), vars: vars.clone(), items: items(v2) }
        }
        CItem::Unique(v2) => CItem::Unique(v2.iter().map(e).collect()),
        CItem::SolveBefore => CItem::SolveBefore,
        CItem::DisableSoft(x) => CItem::DisableSoft(e(x)),
    }
}

/// Items equivalent to the comparisons in `it` (under its conditions, in its conjunctions)
/// that have a sum or difference on one side, with one term moved to the other side:
/// `a + b op c` gives `a op c - b` and `b op c - a`, `a - b op c` gives `a op c + b` and
/// `b op' a - c` (`op'` the mirrored operator).
fn moved_terms(it: &CItem) -> Vec<CItem> {
    let flip = |op: BinOp| match op {
        BinOp::Lt => BinOp::Gt,
        BinOp::Le => BinOp::Ge,
        BinOp::Gt => BinOp::Lt,
        BinOp::Ge => BinOp::Le,
        o => o,
    };
    match it {
        CItem::Expr { soft, e } => {
            let mut out = Vec::new();
            let mut parts = vec![e];
            while let Some(x) = parts.pop() {
                let ExprKind::Binary(op, l, r) = &x.kind else { continue };
                if *op == BinOp::LAnd {
                    parts.push(l);
                    parts.push(r);
                    continue;
                }
                if !matches!(op, BinOp::Eq | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge) {
                    continue;
                }
                for (op, l, r) in [(*op, l, r), (flip(*op), r, l)] {
                    let new = |e: Expr| CItem::Expr { soft: *soft, e };
                    match &l.kind {
                        ExprKind::Binary(BinOp::Add, a, b) => {
                            out.push(new(bin(op, (**a).clone(), bin(BinOp::Sub, (**r).clone(), (**b).clone()))));
                            out.push(new(bin(op, (**b).clone(), bin(BinOp::Sub, (**r).clone(), (**a).clone()))));
                        }
                        ExprKind::Binary(BinOp::Sub, a, b) => {
                            out.push(new(bin(op, (**a).clone(), bin(BinOp::Add, (**r).clone(), (**b).clone()))));
                            out.push(new(bin(flip(op), (**b).clone(), bin(BinOp::Sub, (**a).clone(), (**r).clone()))));
                        }
                        _ => {}
                    }
                }
            }
            out
        }
        CItem::Implies(g, v) => {
            let m: Vec<CItem> = v.iter().flat_map(moved_terms).collect();
            if m.is_empty() { vec![] } else { vec![CItem::Implies(g.clone(), m)] }
        }
        CItem::If(g, a, b) => {
            let (ma, mb): (Vec<CItem>, Vec<CItem>) = (a.iter().flat_map(moved_terms).collect(), b.iter().flat_map(moved_terms).collect());
            if ma.is_empty() && mb.is_empty() { vec![] } else { vec![CItem::If(g.clone(), ma, mb)] }
        }
        _ => vec![],
    }
}

/// `e` with each subexpression whose key is one of `keys` replaced by `to`.
fn replace(e: &Expr, keys: &[String], to: &Expr) -> Expr {
    if keys.contains(&key(e)) {
        return to.clone();
    }
    let mut e = e.clone();
    e.for_each_child_mut(&mut |c| *c = replace(c, keys, to));
    e
}

/// The item with `f` applied to each of its expressions.
fn map_item(it: &CItem, f: &dyn Fn(&Expr) -> Expr) -> CItem {
    let items = |x: &[CItem]| x.iter().map(|i| map_item(i, f)).collect::<Vec<_>>();
    match it {
        CItem::Expr { soft, e } => CItem::Expr { soft: *soft, e: f(e) },
        CItem::Inside { soft, e, set } => CItem::Inside { soft: *soft, e: f(e), set: set.iter().map(|(a, b)| (f(a), b.as_ref().map(f))).collect() },
        CItem::Dist { soft, e, items: d } => CItem::Dist {
            soft: *soft,
            e: f(e),
            items: d.iter().map(|i| ferrooxide_front::ast::DistItem { lo: f(&i.lo), hi: i.hi.as_ref().map(f), per_value: i.per_value, weight: f(&i.weight) }).collect(),
        },
        CItem::Implies(g, v) => CItem::Implies(f(g), items(v)),
        CItem::If(g, a, b) => CItem::If(f(g), items(a), items(b)),
        CItem::Foreach { arr, vars, items: v } => CItem::Foreach { arr: f(arr), vars: vars.clone(), items: items(v) },
        CItem::Unique(v) => CItem::Unique(v.iter().map(f).collect()),
        CItem::SolveBefore => CItem::SolveBefore,
        CItem::DisableSoft(x) => CItem::DisableSoft(f(x)),
    }
}

impl<'a> Compiler<'a> {
    /// `randomize()` (`ExprKind::Randomize`): the slot of its 32-bit result.
    pub(crate) fn randomize(&mut self, e: &Expr, sid: usize) -> R<u32> {
        let ExprKind::Randomize { obj, vars, with, std, only } = &e.kind else { unreachable!() };
        let res = self.tmp(32);
        // (a bare `randomize()` outside a class randomizes variables)
        if *std || (obj.is_none() && self.class_of_scope(sid).is_none()) {
            let items: Vec<Item> = with.iter().flatten().map(|it| Item { it: it.clone(), sid }).collect();
            let mut rv = Vec::new();
            for v in vars {
                let (w, signed) = match self.type_of(v, sid)? {
                    Type::Vec { w, signed } => (w, signed),
                    _ => return self.err("std::randomize() of a variable that is not integral is not supported"),
                };
                rv.push(RVar { names: vec![key(v)], w, signed, home: Home::Var { e: v.clone(), sid }, cyc: None, mode: None });
            }
            let at = self.loc();
            self.solve(&rv, &items, (&[], &[]), None, res, &at)?;
            return Ok(res);
        }
        // the object and the class of the handle
        let (h, c) = match obj {
            Some(o) => {
                let Type::Class(c) = self.type_of(o, sid)? else { return self.err("randomize() of something that is not an object") };
                (self.handle_value(o, sid)?, c)
            }
            None => {
                let Some(c) = self.class_of_scope(sid) else { return self.err("randomize() outside a class needs variables to randomize") };
                (self.handle_value(&Expr::from(ExprKind::Ident("this".into())), sid)?, c)
            }
        };
        // (IEEE 1800-2017 18.7: names in the arguments and constraints are the object's
        // members first)
        let (bound_vars, bound_with);
        let (vars, with) = match obj {
            Some(o) => {
                let mut names = crate::this::ClassNames::default();
                if let Some(n) = self.classes.names.get(&c) {
                    names.props = n.props.clone();
                    names.methods = n.methods.clone();
                }
                names.props.extend(self.base_static_props(c).into_iter().map(String::from));
                if let Some(l) = only {
                    if let Some(n) = l.iter().find(|n| !names.props.contains(*n) && !names.methods.contains(*n)) {
                        return self.err(format!("'{n}' in the identifier list of randomize() is not a member of class '{}'", self.classes.list[c as usize].name));
                    }
                }
                let mut v = vars.clone();
                let mut w = with.clone().unwrap_or_default();
                crate::this::bind_with(&mut v, &mut w, o, &names, only.as_deref());
                bound_vars = v;
                bound_with = with.as_ref().map(|_| w);
                (&bound_vars, &bound_with)
            }
            None => (vars, with),
        };
        let plain = vars.is_empty() && with.is_none();
        // the body of class c's randomize function: its own variables and constraints
        if plain && obj.is_none() && self.subr.inline_stack.last().is_some_and(|x| x.1 == RAND_FN) {
            let zero = self.const_slot(&Const::zero(32));
            self.emit(Instr::Copy { d: res, s: zero, w: 32 });
            self.randomize_class(c, h, None, &[], None, sid, res)?;
            return Ok(res);
        }
        // the object's own class decides (randomize() is virtual): its variables and
        // constraints
        let classes: Vec<u32> = (0..self.classes.list.len() as u32).filter(|&d| d == c || self.derives(d, c)).collect();
        let cls = self.tmp(32);
        self.emit(Instr::Obj { op: ObjOp::Class, d: cls, a: h, b: NONE, off: 0, w: 0 });
        let zero = self.const_slot(&Const::zero(32));
        self.emit(Instr::Copy { d: res, s: zero, w: 32 });
        let mut ends = Vec::new();
        for d in classes {
            if self.classes.list[d as usize].decl.abstract_ {
                continue;
            }
            let k = self.const_slot(&Const::from_i64(d as i64, 32, false));
            let is = self.tmp(1);
            self.emit(Instr::Cmp { op: rt::CmpOp::Eq, d: is, a: cls, b: k, w: 32 });
            let skip = self.emit(Instr::Jz { c: is, w: 1, to: 0 });
            if plain {
                // (a call of the class's randomize function: one that reaches the same class
                // again, through a rand handle, is a recursive call)
                let f = self.rand_method(d);
                let scope = self.class_scope(d);
                let (r, _, _) = self.call_resolved(f, scope, RAND_FN, Some(h), &[], sid)?;
                self.emit(Instr::Copy { d: res, s: r.unwrap(), w: 32 });
            } else {
                self.randomize_class(d, h, obj.as_deref(), vars, with.as_deref(), sid, res)?;
            }
            ends.push(self.emit(Instr::Jmp { to: 0 }));
            let here = self.here();
            self.patch(skip, here);
        }
        let end = self.here();
        for j in ends {
            self.patch(j, end);
        }
        Ok(res)
    }

    /// The function `randomize()` of an object of class `d` calls: `int $randomize()`, whose
    /// body randomizes the object as one of class `d`.
    fn rand_method(&mut self, d: u32) -> &'a SubroutineDecl {
        if let Some(f) = self.subr.rand_methods.get(&d) {
            return f;
        }
        let line = self.line;
        let call = Expr::from(ExprKind::Randomize { obj: None, vars: vec![], with: None, std: false, only: None });
        let f: &'a SubroutineDecl = Box::leak(Box::new(SubroutineDecl {
            name: RAND_FN.into(),
            is_task: false,
            automatic: true,
            ret: Some(DataType::int(IntKw::Integer, None, vec![], Loc::NONE)),
            decls: vec![],
            refs: vec![],
            scalar_vec_ports: vec![],
            decls_written: vec![],
            params: vec![],
            typedefs: vec![],
            body: Stmt::Return { value: Some(call), line },
            line,
        }));
        self.subr.rand_methods.insert(d, f);
        f
    }

    /// The classes of `d` from its first base class to itself.
    fn class_chain(&self, d: u32) -> Vec<u32> {
        let mut v = vec![d];
        let mut c = d;
        while let Some(b) = self.classes.list[c as usize].base {
            v.push(b);
            c = b;
        }
        v.reverse();
        v
    }

    /// `randomize()` of an object of class `d` (handle in slot `h`).
    #[allow(clippy::too_many_arguments)]
    fn randomize_class(&mut self, d: u32, h: u32, obj: Option<&Expr>, vars: &[Expr], with: Option<&[CItem]>, sid: usize, res: u32) -> R<()> {
        let chain = self.class_chain(d);
        // `this` of each class's constraints
        for &c in &chain {
            let t = self.classes.list[c as usize].init_this;
            let ts = self.sig(t).slot;
            self.emit(Instr::Copy { d: ts, s: h, w: 64 });
        }
        // the random variables: the rand properties, or those `randomize(v)` names
        // (with the scope of the class that declares each, for a static one)
        let mut names: Vec<(String, bool)> = Vec::new();
        let mut owner_scope: Vec<usize> = Vec::new();
        if vars.is_empty() {
            for &c in &chain {
                let ci = &self.classes.list[c as usize];
                names.extend(ci.decl.rand.iter().cloned());
                owner_scope.resize(names.len(), ci.init_scope);
            }
        } else {
            for v in vars {
                match &v.kind {
                    // (`randomize(null)`: none, the constraints are checked)
                    ExprKind::Null => {}
                    ExprKind::Member(_, p) => {
                        let cyclic = chain.iter().any(|&c| self.classes.list[c as usize].decl.rand.iter().any(|(n, cy)| *cy && n == p));
                        names.push((p.clone(), cyclic))
                    }
                    _ => return self.err("randomize() of something that is not a property of the object is not supported"),
                }
            }
        }
        let props = self.classes.list[d as usize].props.clone();
        let statics: HashSet<&str> = self.base_static_props(d);
        let this_k = |p: &str| key(&Expr::from(ExprKind::Member(Box::new(ExprKind::Ident("this".into()).into()), p.into())));
        let obj_k = |p: &str| obj.map(|o| key(&Expr::from(ExprKind::Member(Box::new(o.clone()), p.into()))));
        let mut rv = Vec::new();
        // rand class handle properties (18.4): their objects are randomized too
        let mut subs: Vec<(String, usize, Option<Home>)> = Vec::new();
        let mut dyns: Vec<RDyn> = Vec::new();
        for (k, (n, cyclic)) in names.iter().enumerate() {
            // a static rand property (IEEE 1800-2017 18.4): a variable of the class's scope,
            // shared by the objects of the class
            if let Some(&psid) = owner_scope.get(k).filter(|_| statics.contains(n.as_str())) {
                let p = n.as_str();
                let e = Expr::from(ExprKind::Ident(n.clone()));
                let (w, signed) = match self.type_of(&e, psid)? {
                    Type::Vec { w, signed } => (w, signed),
                    _ => return self.err(format!("rand property '{p}': only integral properties can be random (others are not supported)")),
                };
                let mut k = vec![key(&e), this_k(p)];
                k.extend(obj_k(p));
                let cyc = match (cyclic, self.lookup(n, psid)) {
                    (false, _) => None,
                    (true, Some(Sym::Sig(id))) => Some(1 << 31 | id),
                    (true, _) => return self.err(format!("randc property '{p}': not a variable")),
                };
                if cyc.is_some() && w > 64 {
                    return self.err(format!("randc property '{p}': a randc variable of more than 64 bits is not supported"));
                }
                let mode = vars.is_empty().then(|| Home::Var { e: ExprKind::Ident(format!("{RAND_MODE}{n}")).into(), sid: psid });
                rv.push(RVar { names: k, w, signed, home: Home::Var { e, sid: psid }, cyc, mode });
                continue;
            }
            let Some(p) = props.iter().rev().find(|p| &p.name == n) else {
                return self.err(format!("'{n}' is not a property of the object"));
            };
            // (the variables `randomize(v)` names are random whatever their modes)
            let mode_name = format!("{RAND_MODE}{n}");
            let mode = props.iter().rev().find(|p| p.name == mode_name).filter(|_| vars.is_empty()).map(|p| Home::Prop { off: p.off });
            if let (Type::Class(_), []) = (&p.ty, p.dims.as_slice()) {
                let owner = chain.iter().rev().find(|&&c| self.classes.list[c as usize].props.iter().any(|q| q.name == *n && q.off == p.off)).copied().unwrap_or(d);
                subs.push((n.clone(), self.classes.list[owner as usize].init_scope, mode));
                continue;
            }
            // a rand dynamic array or queue (18.4): its elements are random, its size when
            // a constraint names `size()`; one of handles: the objects are randomized
            if let (Type::Dyn { kind: kind @ (DynKind::Darray | DynKind::Queue(_)), elem }, []) = (&p.ty, p.dims.as_slice()) {
                let owner = chain.iter().rev().find(|&&c| self.classes.list[c as usize].props.iter().any(|q| q.name == *n && q.off == p.off)).copied().unwrap_or(d);
                let osid = self.classes.list[owner as usize].init_scope;
                if *cyclic {
                    return self.err(format!("randc property '{n}': a randc array of variable size is not supported"));
                }
                if elem.nested != NONE || (elem.class == NONE && elem.leaf != crate::types::Leaf::Bits) {
                    return self.err(format!("rand property '{n}': an array of this element type is not supported as random"));
                }
                let (queue, max) = match kind {
                    DynKind::Queue(m) => (true, (*m > 0).then_some(*m)),
                    _ => (false, None),
                };
                dyns.push(RDyn { name: n.clone(), sid: osid, queue, max, objs: elem.class != NONE, size: None, solved: false, w: elem.w, signed: elem.signed, mode });
                continue;
            }
            let (w, signed) = match p.ty {
                Type::Vec { w, signed } => (w, signed),
                _ => return self.err(format!("rand property '{n}': only integral properties can be random (others are not supported)")),
            };
            // an unpacked struct (IEEE 1800-2017 18.4): its rand and randc members are random
            if let Some(layout) = p.layout.as_ref().filter(|l| l.fields.as_ref().is_some_and(|f| !f.packed)) {
                let mut bases = vec![ExprKind::Member(Box::new(ExprKind::Ident("this".into()).into()), n.clone()).into()];
                if let Some(o) = obj {
                    bases.push(ExprKind::Member(Box::new(o.clone()), n.clone()).into());
                }
                match p.dims.as_slice() {
                    [] => self.rand_members(layout, p.off as i64, &bases, &mode, &mut rv)?,
                    // (an array of them: the members of each element)
                    [(lo, cnt)] => {
                        for e in 0..*cnt {
                            let at: Vec<Expr> = bases.iter().map(|b| ExprKind::Index(Box::new(b.clone()), Box::new(num(*lo + e as i64))).into()).collect();
                            self.rand_members(layout, p.off as i64 + (e * w) as i64, &at, &mode, &mut rv)?;
                        }
                    }
                    _ => return self.err(format!("rand property '{n}': a multi-dimensional rand array of unpacked structs is not supported")),
                }
                continue;
            }
            if *cyclic && w > 64 {
                return self.err(format!("randc property '{n}': a randc variable of more than 64 bits is not supported"));
            }
            let cyc = |off: u32| cyclic.then_some(off);
            match p.dims.as_slice() {
                [] => {
                    let mut k = vec![this_k(n)];
                    k.extend(obj_k(n));
                    rv.push(RVar { names: k, w, signed, home: Home::Prop { off: p.off }, cyc: cyc(p.off), mode });
                }
                [(lo, cnt)] => {
                    for e in 0..*cnt {
                        let ix = |b: Expr| key(&Expr::from(ExprKind::Index(Box::new(b), Box::new(num(*lo + e as i64)))));
                        let mut k = vec![ix(ExprKind::Member(Box::new(ExprKind::Ident("this".into()).into()), n.clone()).into())];
                        if let Some(o) = obj {
                            k.push(ix(ExprKind::Member(Box::new(o.clone()), n.clone()).into()));
                        }
                        rv.push(RVar { names: k, w, signed, home: Home::Prop { off: p.off + e * w }, cyc: cyc(p.off + e * w), mode: mode.clone() });
                    }
                }
                _ => return self.err(format!("rand property '{n}': a multi-dimensional rand array is not supported")),
            }
        }
        // the constraints: of the class and its bases (one of a base class is replaced by
        // the derived class's of the same name), and those of `with`
        let mut items = Vec::new();
        let mut seen: Vec<&str> = Vec::new();
        let mut own: Vec<(u32, &Constraint)> = Vec::new();
        for &c in chain.iter().rev() {
            for k in &self.classes.list[c as usize].decl.constraints {
                if !seen.contains(&k.name.as_str()) {
                    seen.push(&k.name);
                    own.push((c, k));
                }
            }
        }
        // (by priority, IEEE 1800-2017 18.5.14.1: a base class's before a derived class's,
        // each class's in their order, `with` last)
        let rank = |c: u32| chain.iter().position(|&x| x == c).unwrap_or(0);
        own.sort_by_key(|(c, k)| (rank(*c), self.classes.list[*c as usize].decl.constraints.iter().position(|x| std::ptr::eq(x, *k)).unwrap_or(0)));
        for (c, k) in own {
            // (under its constraint_mode() bit)
            let mode = format!("{CONSTRAINT_MODE}{}", k.name);
            let on = if k.static_ { ExprKind::Ident(mode) } else { ExprKind::Member(Box::new(ExprKind::Ident("this".into()).into()), mode) };
            items.push(Item { it: CItem::If(on.into(), k.items.clone(), vec![]), sid: self.classes.list[c as usize].init_scope });
        }
        let with_at = items.len();
        items.extend(with.iter().flat_map(|w| w.iter()).map(|it| Item { it: it.clone(), sid }));
        // (the objects of rand handles are randomized on their own; those whose members the
        // constraints name first, these members being state variables then: IEEE 1800-2017
        // 18.5.9 solves them together, this gives one of those solutions where it can)
        let mut early: Vec<bool> = Vec::new();
        for (n, _, _) in &subs {
            let is_sub = |x: &Expr| -> bool {
                let ExprKind::Member(o, _) = &x.kind else { return false };
                match &o.kind {
                    ExprKind::Ident(i) => i == n,
                    ExprKind::Member(t, i) => i == n && (matches!(&t.kind, ExprKind::Ident(th) if th == "this") || obj.is_some_and(|ob| key(ob) == key(t))),
                    _ => false,
                }
            };
            let names_sub = |e: &Expr| Self::any_expr(e, &is_sub);
            early.push(items.iter().any(|i| names_sub(&Self::item_expr(&i.it))));
        }
        let flat = self.flatten(d, obj, &subs, &early, &items);
        // the random arrays: a size the constraints name is one more variable, at least 0;
        // elements they name are variables given values in a loop over the array, after the
        // other variables (18.5.8.1: sizes first); the items naming an element outside a
        // `foreach` are only checked at the end
        let mut stages: Vec<Elems> = Vec::new();
        let mut only_check: Vec<Item> = Vec::new();
        let this_e = |n: &str| Expr::from(ExprKind::Member(Box::new(ExprKind::Ident("this".into()).into()), n.into()));
        let size_e = |a: Expr| Expr::from(ExprKind::MethodCall(Box::new(a), "size".into(), vec![]));
        for dy in dyns.iter_mut() {
            let mut arr = vec![key(&this_e(&dy.name))];
            let mut sizes = vec![key(&size_e(this_e(&dy.name)))];
            if let Some(o) = obj {
                let m = Expr::from(ExprKind::Member(Box::new(o.clone()), dy.name.clone()));
                arr.push(key(&m));
                sizes.push(key(&size_e(m)));
            }
            let (mut sized, mut elems) = (false, false);
            for i in &items {
                Self::size_uses(&Self::item_expr(&i.it), &arr, &sizes, &mut sized, &mut elems);
                Self::visit(&i.it, &mut |it| {
                    if let CItem::Foreach { arr: a, .. } = it {
                        elems |= arr.contains(&key(a));
                    }
                });
            }
            if sized {
                self.rand_size(dy, sid, &sizes, &mut items, &mut rv)?;
            }
            if elems {
                if dy.objs {
                    return self.err(format!("a constraint on the elements of the rand array of handles '{}' is not supported", dy.name));
                }
                let el = self.rand_elems(dy, obj, &arr, &mut items, &mut only_check)?;
                dy.solved = true;
                stages.push(el);
            }
        }
        // (`a.sum()` and the other reductions of fixed-size arrays: their elements)
        let base_items = flat.as_ref().map(|_| items.clone());
        let items = self.expand_reductions(items, &rv)?;
        // pre_randomize(), then the values, then post_randomize() after a success
        let at = if matches!(vars, [Expr { kind: ExprKind::Null, .. }]) { String::new() } else { self.loc() };
        if let Some((f, owner)) = self.find_method(d, "pre_randomize") {
            let scope = self.class_scope(owner);
            self.call_resolved(f, scope, "pre_randomize", Some(h), &[], sid)?;
        }
        // the objects of rand handles the constraints name, solved with this one
        let flat_end = match (&flat, base_items) {
            (Some(fl), Some(mut fi)) => {
                let at_k = with_at.min(fi.len());
                fi.splice(at_k..at_k, fl.items.iter().cloned());
                Some(self.solve_flat(d, h, fl, &rv, fi, (&only_check, &stages), &dyns, &subs, res, &at, sid)?)
            }
            _ => None,
        };
        // (otherwise, or with a null handle among them: the objects of rand handles the
        // constraints name, first (`res` = 0 if one fails)
        // (again with new values of theirs while there is no solution: a few rounds)
        let early_ok = self.ptmp(32);
        let one32 = self.const_slot(&Const::from_i64(1, 32, true));
        self.emit(Instr::Copy { d: early_ok, s: one32, w: 32 });
        let rounds = self.ptmp(32);
        let zero32 = self.const_slot(&Const::zero(32));
        self.emit(Instr::Copy { d: rounds, s: zero32, w: 32 });
        let round = self.here();
        if early.contains(&true) {
            for ((n, psid, mode), _) in subs.iter().zip(&early).filter(|x| *x.1) {
                self.rand_sub(n, *psid, mode.as_ref(), h, early_ok, None)?;
            }
            // (`this` of each class's constraints again)
            for &c in &chain {
                let t = self.classes.list[c as usize].init_this;
                let ts = self.sig(t).slot;
                self.emit(Instr::Copy { d: ts, s: h, w: 64 });
            }
        }
        let outer = self.code.rand_obj.replace(h);
        let quiet = early.contains(&true);
        let r = self.solve(&rv, &items, (&only_check, &stages), Some(h), res, if quiet { "" } else { &at });
        let r = r.and_then(|_| self.rand_arrays(&dyns, h, res));
        self.code.rand_obj = outer;
        r?;
        if quiet {
            self.emit(Instr::Bin { op: rt::BinOp::And, d: res, a: res, b: early_ok, w: 32 });
            let done = self.emit(Instr::Jz { c: res, w: 32, to: 0 });
            let to_end = self.emit(Instr::Jmp { to: 0 });
            self.patch_all(vec![done]);
            self.emit(Instr::Bin { op: rt::BinOp::Add, d: rounds, a: rounds, b: one32, w: 32 });
            let limit = self.const_slot(&Const::from_i64(EARLY_ROUNDS, 32, true));
            let more = self.tmp(1);
            self.emit(Instr::Cmp { op: rt::CmpOp::LtS, d: more, a: rounds, b: limit, w: 32 });
            let stop = self.emit(Instr::Jz { c: more, w: 1, to: 0 });
            self.emit(Instr::Jmp { to: round });
            self.patch_all(vec![stop]);
            if !at.is_empty() {
                let msg = format!("{at}: warning: randomize() found no values that satisfy the constraints");
                self.emit(Instr::Sys(Box::new(rt::SysTask::Display { nl: true, args: vec![rt::FmtArg::Lit(msg)], scope: String::new(), fd: None, texp: 0, radix: 'd' })));
            }
            self.patch_all(vec![to_end]);
        }
        // the objects of the other rand handles that are not null, after a success
        for ((n, psid, mode), _) in subs.iter().zip(&early).filter(|x| !*x.1) {
            self.rand_sub(n, *psid, mode.as_ref(), h, res, Some(res))?;
        }
        if let Some(j) = flat_end {
            self.patch_all(vec![j]);
        }
        if let Some((f, owner)) = self.find_method(d, "post_randomize") {
            let skip = self.emit(Instr::Jz { c: res, w: 32, to: 0 });
            let scope = self.class_scope(owner);
            self.call_resolved(f, scope, "post_randomize", Some(h), &[], sid)?;
            let here = self.here();
            self.patch(skip, here);
        }
        Ok(())
    }

    /// The objects of the rand handles of class `d`'s object (`subs`; `early`: those the
    /// `items` name) that are solved with it: those the constraints name, and theirs again.
    /// None: none, or one cannot be (its class has derived classes, static, randc, array or
    /// struct rand properties, static constraints, or constraints naming what the object's
    /// scope names otherwise).
    fn flatten(&self, d: u32, obj: Option<&Expr>, subs: &[(String, usize, Option<Home>)], early: &[bool], items: &[Item]) -> Option<Flat> {
        if !early.contains(&true) {
            return None;
        }
        let osid = self.classes.list[d as usize].init_scope;
        let this = Expr::from(ExprKind::Ident("this".into()));
        let mem = |o: &Expr, n: &str| Expr::from(ExprKind::Member(Box::new(o.clone()), n.into()));
        let all = |v: &[Expr]| v.iter().cloned().reduce(|a, b| bin(BinOp::LAnd, a, b));
        let mut f = Flat { objs: Vec::new(), rv: Vec::new(), items: Vec::new(), top: vec![false; subs.len()] };
        // (handle, the same through `obj`, its class, the rand_mode bits leading to it)
        let mut todo: std::collections::VecDeque<(Expr, Option<Expr>, u32, Vec<Expr>)> = Default::default();
        let props = &self.classes.list[d as usize].props;
        for (k, (n, _, mode)) in subs.iter().enumerate().filter(|(k, _)| early[*k]) {
            let p = props.iter().rev().find(|p| &p.name == n)?;
            let Type::Class(c) = p.ty else { return None };
            let on: Vec<Expr> = mode.iter().map(|_| mem(&this, &format!("{RAND_MODE}{n}"))).collect();
            f.top[k] = true;
            todo.push_back((mem(&this, n), obj.map(|o| mem(o, n)), c, on));
        }
        while let Some((path, opath, c, on)) = todo.pop_front() {
            // (a class no other class extends: the object is of the handle's class)
            if f.objs.len() >= FLAT_MAX || (0..self.classes.list.len() as u32).any(|x| x != c && self.derives(x, c)) {
                return None;
            }
            let chain = self.class_chain(c);
            let cprops = &self.classes.list[c as usize].props;
            let statics = self.base_static_props(c);
            let on_e = all(&on);
            let mut handles = Vec::new();
            for &cc in &chain {
                for (n, cyclic) in &self.classes.list[cc as usize].decl.rand {
                    if *cyclic || statics.contains(n.as_str()) {
                        return None;
                    }
                    let p = cprops.iter().rev().find(|p| &p.name == n)?;
                    if !p.dims.is_empty() || p.layout.as_ref().is_some_and(|l| l.fields.as_ref().is_some_and(|x| !x.packed)) {
                        return None;
                    }
                    let mode_name = format!("{RAND_MODE}{n}");
                    let own = cprops.iter().rev().find(|q| q.name == mode_name).map(|q| (q.off, mem(&path, &mode_name)));
                    match p.ty {
                        Type::Class(sc) => {
                            let mut on2 = on.clone();
                            on2.extend(own.as_ref().map(|m| m.1.clone()));
                            handles.push((n.clone(), self.classes.list[cc as usize].init_scope, own.map(|m| Home::Prop { off: m.0 }), sc, on2));
                        }
                        Type::Vec { w, signed } => {
                            let e = mem(&path, n);
                            let mut names = vec![key(&e)];
                            names.extend(opath.as_ref().map(|o| key(&mem(o, n))));
                            let mut bits = on.clone();
                            bits.extend(own.map(|m| m.1));
                            let mode = all(&bits).map(|e| Home::Var { e, sid: osid });
                            f.rv.push(RVar { names, w, signed, home: Home::Var { e, sid: osid }, cyc: None, mode });
                        }
                        _ => return None,
                    }
                }
            }
            // its constraints (one of a base class replaced by the derived class's of the
            // same name), under their constraint_mode() bits and the rand_mode bits
            let mut seen: Vec<&str> = Vec::new();
            for &cc in chain.iter().rev() {
                let sc = self.classes.list[cc as usize].init_scope;
                for k in &self.classes.list[cc as usize].decl.constraints {
                    if seen.contains(&k.name.as_str()) {
                        continue;
                    }
                    seen.push(&k.name);
                    // (a name other than a member means the same in the object's scope)
                    let other = |x: &Expr| match &x.kind {
                        ExprKind::Ident(n) => n != "this" && format!("{:?}", self.lookup(n, sc)) != format!("{:?}", self.lookup(n, osid)),
                        ExprKind::Hier(_) => true,
                        _ => false,
                    };
                    if k.static_ || k.items.iter().any(|it| Self::any_expr(&Self::item_expr(it), &other)) {
                        return None;
                    }
                    let its: Vec<CItem> = k.items.iter().map(|it| subst_item_to(it, "this", &path)).collect();
                    let mode = mem(&path, &format!("{CONSTRAINT_MODE}{}", k.name));
                    let cond = on_e.clone().map_or(mode.clone(), |o| bin(BinOp::LAnd, o, mode));
                    f.items.push(Item { it: CItem::If(cond, its, vec![]), sid: osid });
                }
            }
            // its rand handles: those the constraints name solved too, the rest after
            let mut rest = Vec::new();
            for (n, hs, mode, sc, on2) in handles {
                let q = mem(&path, &n);
                let oq = opath.as_ref().map(|o| mem(o, &n));
                let ks: Vec<String> = std::iter::once(key(&q)).chain(oq.as_ref().map(key)).collect();
                let names = |x: &Expr| ks.contains(&key(x));
                if items.iter().chain(&f.items).any(|i| Self::any_expr(&Self::item_expr(&i.it), &names)) {
                    todo.push_back((q, oq, sc, on2));
                } else {
                    rest.push((n, hs, mode));
                }
            }
            f.objs.push(FlatObj { path, class: c, on: on_e, rest });
        }
        Some(f)
    }

    /// Randomize class `d`'s object (handle in slot `h`) with the objects of `fl` solved
    /// with it, unless a handle to one of them is null: then a jump (to patch, past the
    /// randomization the other way) is not taken. `items`: the constraints with theirs;
    /// `subs`: the object's rand handles. The result into `res`.
    #[allow(clippy::too_many_arguments)]
    fn solve_flat(
        &mut self,
        d: u32,
        h: u32,
        fl: &Flat,
        rv: &[RVar],
        items: Vec<Item>,
        checks: (&[Item], &[Elems]),
        dyns: &[RDyn],
        subs: &[(String, usize, Option<Home>)],
        res: u32,
        at: &str,
        sid: usize,
    ) -> R<usize> {
        let osid = self.classes.list[d as usize].init_scope;
        let chain = self.class_chain(d);
        let set_this = |cc: &mut Self| {
            for &c in &chain {
                let ts = cc.sig(cc.classes.list[c as usize].init_this).slot;
                cc.emit(Instr::Copy { d: ts, s: h, w: 64 });
            }
        };
        // (a null handle: the other way)
        let mut nulls = Vec::new();
        for o in &fl.objs {
            let s = self.flat_handle(&o.path, osid)?;
            let nn = self.tmp(1);
            self.emit(Instr::Red { op: rt::RedOp::Bool, d: nn, s, w: 64 });
            nulls.push(self.emit(Instr::Jz { c: nn, w: 1, to: 0 }));
        }
        // pre_randomize() of each of them that is randomized
        for o in &fl.objs {
            if let Some((f, owner)) = self.find_method(o.class, "pre_randomize") {
                let off = self.mode_skip(o.on.as_ref().map(|e| Home::Var { e: e.clone(), sid: osid }).as_ref(), None)?;
                let s = self.flat_handle(&o.path, osid)?;
                let scope = self.class_scope(owner);
                self.call_resolved(f, scope, "pre_randomize", Some(s), &[], sid)?;
                set_this(self);
                self.patch_all(off.into_iter().collect());
            }
        }
        let mut all = rv.to_vec();
        all.extend(fl.rv.iter().cloned());
        let items = self.expand_reductions(items, &all)?;
        let outer = self.code.rand_obj.replace(h);
        let access = std::mem::replace(&mut self.subr.any_access, true);
        let r = self.solve(&all, &items, checks, Some(h), res, at);
        self.subr.any_access = access;
        let r = r.and_then(|_| self.rand_arrays(dyns, h, res));
        self.code.rand_obj = outer;
        r?;
        // after a success: the objects of the other rand handles, those of theirs, and
        // their post_randomize()
        for ((n, psid, mode), _) in subs.iter().zip(&fl.top).filter(|x| !*x.1) {
            self.rand_sub(n, *psid, mode.as_ref(), h, res, Some(res))?;
        }
        for o in &fl.objs {
            let post = self.find_method(o.class, "post_randomize");
            if o.rest.is_empty() && post.is_none() {
                continue;
            }
            let fail = self.emit(Instr::Jz { c: res, w: 32, to: 0 });
            let off = self.mode_skip(o.on.as_ref().map(|e| Home::Var { e: e.clone(), sid: osid }).as_ref(), None)?;
            let s = self.flat_handle(&o.path, osid)?;
            for (n, psid, mode) in &o.rest {
                self.rand_sub(n, *psid, mode.as_ref(), s, res, Some(res))?;
            }
            if let Some((f, owner)) = post {
                let fail2 = self.emit(Instr::Jz { c: res, w: 32, to: 0 });
                let s = self.flat_handle(&o.path, osid)?;
                let scope = self.class_scope(owner);
                self.call_resolved(f, scope, "post_randomize", Some(s), &[], sid)?;
                self.patch_all(vec![fail2]);
            }
            set_this(self);
            self.patch_all(off.into_iter().chain([fail]).collect());
        }
        let end = self.emit(Instr::Jmp { to: 0 });
        self.patch_all(nulls);
        Ok(end)
    }

    /// The handle at `path` (`FlatObj::path`) in scope `sid`, whatever the access of its
    /// parts.
    fn flat_handle(&mut self, path: &Expr, sid: usize) -> R<u32> {
        let access = std::mem::replace(&mut self.subr.any_access, true);
        let r = self.handle_value(path, sid);
        self.subr.any_access = access;
        r
    }

    /// The random variables of the rand and randc members of an unpacked struct of type `t`
    /// at bit `off` of the object, which constraints name as members of one of `bases`
    /// (nested unpacked structs declared rand: their members in turn).
    fn rand_members(&self, t: &crate::types::Packed, off: i64, bases: &[Expr], mode: &Option<Home>, rv: &mut Vec<RVar>) -> R<()> {
        let Some(f) = &t.fields else { return Ok(()) };
        let mut o = off;
        for ((name, ft), rand) in f.fields.iter().zip(&f.rand).rev() {
            let at = o;
            o += ft.width();
            let Some(cyclic) = *rand else { continue };
            let sub: Vec<Expr> = bases.iter().map(|b| ExprKind::Member(Box::new(b.clone()), name.clone()).into()).collect();
            if ft.fields.as_ref().is_some_and(|x| !x.packed) && ft.dims.is_empty() {
                if cyclic {
                    return self.err(format!("randc member '{name}': a randc unpacked struct is not supported"));
                }
                self.rand_members(ft, at, &sub, mode, rv)?;
                continue;
            }
            let plain = ft.leaf == crate::types::Leaf::Bits && ft.class.is_none() && ft.dyn_arr.is_none() && ft.fields.as_ref().is_none_or(|x| x.packed);
            if !plain {
                return self.err(format!("rand member '{name}': only integral struct members can be random (others are not supported)"));
            }
            let w = ft.width() as u32;
            if cyclic && w > 64 {
                return self.err(format!("randc member '{name}': a randc variable of more than 64 bits is not supported"));
            }
            let at = at as u32;
            rv.push(RVar { names: sub.iter().map(key).collect(), w, signed: ft.signed, home: Home::Prop { off: at }, cyc: cyclic.then_some(at), mode: mode.clone() });
        }
        Ok(())
    }

    /// The new size of rand array `dy` as one more random variable (its signal in
    /// `dy.size`), which the items name in place of its `size()` (keys `sizes`).
    fn rand_size(&mut self, dy: &mut RDyn, sid: usize, sizes: &[String], items: &mut Vec<Item>, rv: &mut Vec<RVar>) -> R<()> {
        let this_e = |n: &str| Expr::from(ExprKind::Member(Box::new(ExprKind::Ident("this".into()).into()), n.into()));
        let size_e = |a: Expr| Expr::from(ExprKind::MethodCall(Box::new(a), "size".into(), vec![]));
        let (hn, hs) = self.rand_hidden(dy.sid, 32);
        // (the constraints of `with` name it in the caller's scope)
        self.scopes[sid].syms.insert(hn.clone(), Sym::Sig(hs));
        // (it starts at the array's size: kept when there is no solution)
        let st = Stmt::Assign { lhs: ExprKind::Ident(hn.clone()).into(), rhs: size_e(this_e(&dy.name)), nonblocking: false, timing: None, line: self.line };
        self.stmt(&st, dy.sid)?;
        let he = Expr::from(ExprKind::Ident(hn.clone()));
        // (the constraints name the new size: the variable)
        for i in items.iter_mut() {
            i.it = map_item(&i.it, &|e| replace(e, sizes, &he));
        }
        rv.push(RVar { names: vec![key(&he)], w: 32, signed: true, home: Home::Var { e: he.clone(), sid: dy.sid }, cyc: None, mode: dy.mode.clone() });
        items.push(Item { it: CItem::Expr { soft: false, e: bin(BinOp::Ge, he.clone(), num(0)) }, sid: dy.sid });
        // (a bounded queue holds at most its bound's elements)
        if let Some(max) = dy.max {
            items.push(Item { it: CItem::Expr { soft: false, e: bin(BinOp::Le, he, num(max as i64)) }, sid: dy.sid });
        }
        dy.size = Some(hs);
        Ok(())
    }

    /// The elements of rand array `dy` that the items name (keys of the array: `arr`): the
    /// items on them move to the returned stage (a `foreach` over the array with its
    /// variable as the stage's index); those naming an element at a constant index outside
    /// one stay for the end's check (`only_check`) and count for that element in the stage.
    fn rand_elems(&mut self, dy: &RDyn, obj: Option<&Expr>, arr: &[String], items: &mut Vec<Item>, only_check: &mut Vec<Item>) -> R<Elems> {
        let (ivn, ivs) = self.rand_hidden(dy.sid, 32);
        let iv = Expr::from(ExprKind::Ident(ivn.clone()));
        let mut sids: Vec<usize> = items.iter().map(|i| i.sid).collect();
        sids.dedup();
        for s in sids {
            self.scopes[s].syms.insert(ivn.clone(), Sym::Sig(ivs));
        }
        let this_a = Expr::from(ExprKind::Member(Box::new(ExprKind::Ident("this".into()).into()), dy.name.clone()));
        let at = |a: &Expr| Expr::from(ExprKind::Index(Box::new(a.clone()), Box::new(iv.clone())));
        let mut names = vec![key(&at(&this_a))];
        if let Some(o) = obj {
            names.push(key(&at(&ExprKind::Member(Box::new(o.clone()), dy.name.clone()).into())));
        }
        let mut rest = Vec::new();
        let mut el = Vec::new();
        for i in items.drain(..) {
            let mut out: [Vec<CItem>; 3] = Default::default();
            self.split_elems(&i.it, i.sid, arr, &iv, &dy.name, &mut out)?;
            let [r, c, e] = out;
            rest.extend(r.into_iter().map(|it| Item { it, sid: i.sid }));
            only_check.extend(c.into_iter().map(|it| Item { it, sid: i.sid }));
            el.extend(e.into_iter().map(|it| Item { it, sid: i.sid }));
        }
        *items = rest;
        let var = RVar { names, w: dy.w, signed: dy.signed, home: Home::Var { e: at(&this_a), sid: dy.sid }, cyc: None, mode: dy.mode.clone() };
        Ok(Elems { arr: this_a, sid: dy.sid, size: dy.size, queue: dy.queue, iv, var, items: el })
    }

    /// Item `it` (in scope `sid`) split for the elements of a rand array (keys `arr`, named
    /// `name`, stage index `iv`) into `out`: [0] the items without them, [1] those naming
    /// elements at constant indexes (checked only), [2] the items on the element at `iv`.
    fn split_elems(&self, it: &CItem, sid: usize, arr: &[String], iv: &Expr, name: &str, out: &mut [Vec<CItem>; 3]) -> R<()> {
        let unsupported = || self.err(format!("this constraint on the elements of the rand array '{name}' is not supported (only at constant indexes and in foreach)"));
        match it {
            CItem::Foreach { arr: a, vars, items } if arr.contains(&key(a)) => {
                let [Some(v)] = vars.as_slice() else { return unsupported() };
                out[2].extend(items.iter().map(|x| subst_item_to(x, v, iv)));
            }
            CItem::If(g, a, b) => {
                if Self::names_elem(g, arr) {
                    return unsupported();
                }
                let (mut oa, mut ob): ([Vec<CItem>; 3], [Vec<CItem>; 3]) = Default::default();
                a.iter().try_for_each(|x| self.split_elems(x, sid, arr, iv, name, &mut oa))?;
                b.iter().try_for_each(|x| self.split_elems(x, sid, arr, iv, name, &mut ob))?;
                for (k, (xa, xb)) in oa.into_iter().zip(ob).enumerate() {
                    if !xa.is_empty() || !xb.is_empty() {
                        out[k].push(CItem::If(g.clone(), xa, xb));
                    }
                }
            }
            CItem::Implies(g, a) => {
                if Self::names_elem(g, arr) {
                    return unsupported();
                }
                let mut oa: [Vec<CItem>; 3] = Default::default();
                a.iter().try_for_each(|x| self.split_elems(x, sid, arr, iv, name, &mut oa))?;
                for (k, xa) in oa.into_iter().enumerate() {
                    if !xa.is_empty() {
                        out[k].push(CItem::Implies(g.clone(), xa));
                    }
                }
            }
            _ => {
                let e = Self::item_expr(it);
                if !Self::names_elem(&e, arr) {
                    out[0].push(it.clone());
                    return Ok(());
                }
                // the elements it names, at constant indexes (the array itself otherwise)
                let mut idx: Vec<(String, i64)> = Vec::new();
                let mut bad = false;
                Self::walk_expr(&e, &mut |x| {
                    if let ExprKind::Index(a, i) = &x.kind {
                        if arr.contains(&key(a)) {
                            match self.const_value(i, sid) {
                                Some(k) => idx.push((key(x), k)),
                                None => bad = true,
                            }
                        }
                    }
                });
                let all: Vec<String> = idx.iter().map(|x| x.0.clone()).collect();
                if bad || Self::names_elem(&replace(&e, &all, &num(0)), arr) {
                    return unsupported();
                }
                out[1].push(it.clone());
                // (for the element at each of them: that element at `iv`)
                let mut done: Vec<i64> = Vec::new();
                for &(_, k) in &idx {
                    if done.contains(&k) {
                        continue;
                    }
                    done.push(k);
                    let keys: Vec<String> = idx.iter().filter(|x| x.1 == k).map(|x| x.0.clone()).collect();
                    let at = |a: &Expr| -> Expr {
                        match &a.kind {
                            ExprKind::Index(b, _) if keys.contains(&key(a)) => ExprKind::Index(b.clone(), Box::new(iv.clone())).into(),
                            _ => a.clone(),
                        }
                    };
                    let moved = map_item(it, &|x| Self::map_expr(x, &at));
                    out[2].push(CItem::If(bin(BinOp::Eq, iv.clone(), num(k)), vec![moved], vec![]));
                }
            }
        }
        Ok(())
    }

    /// Whether `e` names the array with one of the keys `arr`.
    fn names_elem(e: &Expr, arr: &[String]) -> bool {
        Self::any_expr(e, &|x| arr.contains(&key(x)))
    }

    /// `e` with `f` applied to each subexpression, outermost first (a replaced one is not
    /// entered).
    fn map_expr(e: &Expr, f: &dyn Fn(&Expr) -> Expr) -> Expr {
        let r = f(e);
        if key(&r) != key(e) {
            return r;
        }
        let mut e = e.clone();
        e.for_each_child_mut(&mut |c| *c = Self::map_expr(c, f));
        e
    }

    /// Whether `e` names the size of an array (one of the keys `sizes`) or the array (`arr`)
    /// otherwise.
    fn size_uses(e: &Expr, arr: &[String], sizes: &[String], sized: &mut bool, elems: &mut bool) {
        let k = key(e);
        if sizes.contains(&k) {
            *sized = true;
            return;
        }
        if arr.contains(&k) {
            *elems = true;
            return;
        }
        let mut e2 = e.clone();
        e2.for_each_child_mut(&mut |c| Self::size_uses(c, arr, sizes, sized, elems));
    }

    /// A variable of the compiler's own (`$randN`, `w` bits, signed) in scope `sid`: its name
    /// and signal.
    fn rand_hidden(&mut self, sid: usize, w: u32) -> (String, u32) {
        self.subr.auto_count += 1;
        let n = format!("$rand{}", self.subr.auto_count);
        let path = format!("{}.{n}", self.scopes[sid].name);
        let s = self.new_var(path, w, true);
        self.scopes[sid].syms.insert(n.clone(), Sym::Sig(s));
        (n, s)
    }

    /// After a successful attempt (`res` 1) of class `d`: the random arrays get their new
    /// sizes and random elements; the objects of arrays of handles that are not null are
    /// randomized (`res` 0 when one fails).
    fn rand_arrays(&mut self, dyns: &[RDyn], h: u32, res: u32) -> R<()> {
        if dyns.is_empty() {
            return Ok(());
        }
        let skip = self.emit(Instr::Jz { c: res, w: 32, to: 0 });
        let line = self.line;
        for dy in dyns.iter().filter(|d| !d.solved) {
            let off = self.mode_skip(dy.mode.as_ref(), Some(h))?;
            // (the object through a handle of its own: a randomize() of another object of a
            // class with the same base, called in the loop, sets that class's `this`)
            let (on, os) = self.rand_hidden(dy.sid, 64);
            let owner = self.class_of_scope(dy.sid).unwrap();
            self.sigs.types[os as usize] = Type::Class(owner);
            self.emit(Instr::Store { t: Target::Whole { sig: os }, s: h, mode: rt::StoreMode::Blocking });
            let a = Expr::from(ExprKind::Member(Box::new(ExprKind::Ident(on).into()), dy.name.clone()));
            if let Some(hs) = dy.size {
                let hn = self.sig(hs).name.rsplit('.').next().unwrap().to_string();
                let n = Expr::from(ExprKind::Ident(hn));
                self.resize_rand(&a, n, dy.queue, dy.sid)?;
            }
            self.subr.auto_count += 1;
            let iv = format!("$ri{}", self.subr.auto_count);
            let el = Expr::from(ExprKind::Index(Box::new(a.clone()), Box::new(ExprKind::Ident(iv.clone()).into())));
            let body = if dy.objs {
                // if (a[i] != null && !a[i].randomize()) fail = 1
                let (fname, fs) = self.rand_hidden(dy.sid, 32);
                let zero = self.const_slot(&Const::zero(32));
                let fslot = self.sig(fs).slot;
                self.emit(Instr::Store { t: Target::Whole { sig: fs }, s: zero, mode: rt::StoreMode::Blocking });
                let call = Expr::from(ExprKind::Randomize { obj: Some(Box::new(el.clone())), vars: vec![], with: None, std: false, only: None });
                let bad = bin(BinOp::LAnd, bin(BinOp::Ne, el.clone(), ExprKind::Null.into()), ExprKind::Unary(UnOp::LNot, Box::new(call)).into());
                let set = Stmt::Assign { lhs: ExprKind::Ident(fname).into(), rhs: num(1), nonblocking: false, timing: None, line };
                let st = Stmt::If { cond: bad, then_s: Box::new(set), else_s: None, line };
                self.stmt(&Stmt::Foreach { array: a, vars: vec![Some(iv)], body: Box::new(st), line }, dy.sid)?;
                let fv = self.tmp(32);
                self.emit(Instr::Copy { d: fv, s: fslot, w: 32 });
                let ok = self.tmp(1);
                self.emit(Instr::Cmp { op: rt::CmpOp::Eq, d: ok, a: fv, b: zero, w: 32 });
                let okw = self.tmp(32);
                self.emit(Instr::Copy { d: okw, s: zero, w: 32 });
                self.emit(Instr::Copy { d: okw, s: ok, w: 1 });
                self.emit(Instr::Copy { d: res, s: okw, w: 32 });
                self.patch_all(off.into_iter().collect());
                continue;
            } else {
                // (from the object's random generator)
                Stmt::Discard { e: ExprKind::Randomize { obj: None, vars: vec![el], with: None, std: true, only: None }.into(), line }
            };
            self.stmt(&Stmt::Foreach { array: a, vars: vec![Some(iv)], body: Box::new(body), line }, dy.sid)?;
            self.patch_all(off.into_iter().collect());
        }
        let here = self.here();
        self.patch(skip, here);
        Ok(())
    }

    /// The items with `foreach` unrolled over the fixed-size arrays it names.
    fn unroll(&mut self, items: &[Item]) -> R<Vec<Item>> {
        let mut out = Vec::new();
        for i in items {
            match &i.it {
                CItem::Foreach { arr, vars, items: body } => {
                    let Some(var) = vars.first().cloned().flatten() else {
                        return self.err("foreach without a loop variable in a constraint");
                    };
                    if vars.len() > 1 {
                        return self.err("foreach over several dimensions in a constraint is not supported");
                    }
                    let (lo, n) = self.array_bounds(arr, i.sid)?;
                    for k in 0..n as i64 {
                        let b: Vec<Item> = body.iter().map(|x| Item { it: subst_item(x, &var, lo + k), sid: i.sid }).collect();
                        out.extend(self.unroll(&b)?);
                    }
                }
                CItem::Implies(g, v) => {
                    let v = self.unroll(&v.iter().map(|x| Item { it: x.clone(), sid: i.sid }).collect::<Vec<_>>())?;
                    out.push(Item { it: CItem::Implies(g.clone(), v.into_iter().map(|x| x.it).collect()), sid: i.sid });
                }
                CItem::If(g, a, b) => {
                    let a = self.unroll(&a.iter().map(|x| Item { it: x.clone(), sid: i.sid }).collect::<Vec<_>>())?;
                    let b = self.unroll(&b.iter().map(|x| Item { it: x.clone(), sid: i.sid }).collect::<Vec<_>>())?;
                    out.push(Item { it: CItem::If(g.clone(), a.into_iter().map(|x| x.it).collect(), b.into_iter().map(|x| x.it).collect()), sid: i.sid });
                }
                _ => out.push(i.clone()),
            }
        }
        Ok(out)
    }

    /// The lowest index and the number of elements of the one-dimensional fixed-size array
    /// `arr` (a property through a handle, a variable) names.
    fn array_bounds(&mut self, arr: &Expr, sid: usize) -> R<(i64, u32)> {
        if let ExprKind::Member(o, p) = &arr.kind {
            if let Type::Class(c) = self.type_of(o, sid)? {
                if let Some(pr) = self.classes.list[c as usize].props.iter().rev().find(|x| &x.name == p) {
                    if let [(lo, n)] = pr.dims.as_slice() {
                        return Ok((*lo, *n));
                    }
                }
            }
        }
        if let Some(f) = self.fixed_arr(arr, sid)? {
            return Ok((f.lo, f.n));
        }
        self.err("foreach in a constraint over something that is not a one-dimensional fixed-size array is not supported")
    }

    /// Whether `e` reads one of the random variables.
    fn reads_rand(e: &Expr, rv: &[RVar]) -> bool {
        let k = key(e);
        if rv.iter().any(|v| v.names.contains(&k)) {
            return true;
        }
        match &e.kind {
            ExprKind::Member(a, _) => {
                // (a whole rand array: its elements' names start with it)
                let m = format!("Index({k}");
                rv.iter().any(|v| v.names.iter().any(|n| n.starts_with(&m))) || Self::reads_rand(a, rv)
            }
            // (an element of a rand array at a constant index: that element, matched above)
            ExprKind::Index(a, b) if matches!((&a.kind, &b.kind), (ExprKind::Member(..), ExprKind::Num(_))) => false,
            ExprKind::Index(a, b) | ExprKind::Binary(_, a, b) => Self::reads_rand(a, rv) || Self::reads_rand(b, rv),
            ExprKind::Range(a, b, c) | ExprKind::IndexedRange(a, b, c, _) | ExprKind::Cond(a, b, c) => Self::reads_rand(a, rv) || Self::reads_rand(b, rv) || Self::reads_rand(c, rv),
            ExprKind::Unary(_, a) | ExprKind::Cast(_, a) | ExprKind::SizeCast { e: a, .. } => Self::reads_rand(a, rv),
            ExprKind::Concat(v) | ExprKind::Call(_, v) | ExprKind::SysCall(_, v) | ExprKind::StaticCall(_, _, v) => v.iter().any(|x| Self::reads_rand(x, rv)),
            ExprKind::MethodCall(o, _, v) => Self::reads_rand(o, rv) || v.iter().any(|x| Self::reads_rand(x, rv)),
            ExprKind::Repl(n, v) => Self::reads_rand(n, rv) || v.iter().any(|x| Self::reads_rand(x, rv)),
            _ => false,
        }
    }

    /// Whether `f` holds for `e` or an expression in it.
    fn any_expr(e: &Expr, f: &dyn Fn(&Expr) -> bool) -> bool {
        if f(e) {
            return true;
        }
        let a = |x: &Expr| Self::any_expr(x, f);
        match &e.kind {
            ExprKind::Member(x, _) | ExprKind::Unary(_, x) | ExprKind::Cast(_, x) | ExprKind::SizeCast { e: x, .. } => a(x),
            ExprKind::Index(x, y) | ExprKind::Binary(_, x, y) => a(x) || a(y),
            ExprKind::Range(x, y, z) | ExprKind::IndexedRange(x, y, z, _) | ExprKind::Cond(x, y, z) => a(x) || a(y) || a(z),
            ExprKind::Concat(v) | ExprKind::Call(_, v) | ExprKind::SysCall(_, v) | ExprKind::StaticCall(_, _, v) => v.iter().any(a),
            ExprKind::MethodCall(o, _, v) | ExprKind::Repl(o, v) => a(o) || v.iter().any(a),
            _ => false,
        }
    }

    /// The random variables (indexes into `rv`) `e` reads.
    fn deps_of(e: &Expr, rv: &[RVar]) -> Vec<usize> {
        (0..rv.len()).filter(|&k| Self::reads_rand(e, std::slice::from_ref(&rv[k]))).collect()
    }

    /// The rules of the items for variable `v` (index into `rv`).
    fn rules<'r>(items: &'r [Item], rv: &[RVar], v: usize, out: &mut Vec<Rule<'r>>) {
        type Guards<'r> = Vec<(&'r Expr, bool, usize)>;
        fn walk<'r>(it: &'r CItem, sid: usize, guards: &mut Guards<'r>, gdeps: &mut Vec<usize>, rv: &[RVar], v: usize, out: &mut Vec<Rule<'r>>) {
            let is_v = |e: &Expr| rv[v].names.contains(&key(e));
            // the variables an expression reads (None: v itself)
            let deps = |es: &[&Expr]| -> Option<Vec<usize>> {
                let mut d = gdeps.clone();
                for e in es {
                    for k in Compiler::deps_of(e, rv) {
                        if k == v {
                            return None;
                        }
                        if !d.contains(&k) {
                            d.push(k);
                        }
                    }
                }
                Some(d)
            };
            let rule = |kind: RuleKind<'r>, guards: &Guards<'r>, deps: Vec<usize>| Rule { guards: guards.clone(), kind, sid, deps };
            match it {
                CItem::Expr { e, .. } => {
                    // (a conjunction: each part)
                    let mut parts = vec![e];
                    while let Some(x) = parts.pop() {
                        let ExprKind::Binary(op, a, b) = &x.kind else { continue };
                        if *op == BinOp::LAnd {
                            parts.push(a);
                            parts.push(b);
                            continue;
                        }
                        // `v op e` or `e op v`
                        let (op, other) = if is_v(a) {
                            (*op, &**b)
                        } else if is_v(b) {
                            let flip = match op {
                                BinOp::Lt => BinOp::Gt,
                                BinOp::Le => BinOp::Ge,
                                BinOp::Gt => BinOp::Lt,
                                BinOp::Ge => BinOp::Le,
                                o => *o,
                            };
                            (flip, &**a)
                        } else {
                            continue;
                        };
                        let kind = match op {
                            BinOp::Lt => RuleKind::Hi(other, true),
                            BinOp::Le => RuleKind::Hi(other, false),
                            BinOp::Gt => RuleKind::Lo(other, true),
                            BinOp::Ge => RuleKind::Lo(other, false),
                            BinOp::Eq => RuleKind::Eq(other),
                            _ => continue,
                        };
                        if let Some(d) = deps(&[other]) {
                            out.push(rule(kind, guards, d));
                        }
                    }
                }
                CItem::Inside { soft, e, set } if is_v(e) => {
                    let es: Vec<&Expr> = set.iter().flat_map(|(a, b)| std::iter::once(a).chain(b.iter())).collect();
                    if let Some(d) = deps(&es) {
                        out.push(rule(RuleKind::Inside(set), guards, d));
                    }
                }
                CItem::Dist { soft, e, items } if is_v(e) => {
                    let es: Vec<&Expr> = items.iter().flat_map(|x| std::iter::once(&x.lo).chain(x.hi.iter()).chain(std::iter::once(&x.weight))).collect();
                    if let Some(d) = deps(&es) {
                        out.push(rule(RuleKind::Dist(items), guards, d));
                    }
                }
                CItem::Implies(g, items) => {
                    let Some(d) = deps(&[g]) else { return };
                    let saved = std::mem::replace(gdeps, d);
                    guards.push((g, true, sid));
                    items.iter().for_each(|x| walk(x, sid, guards, gdeps, rv, v, out));
                    guards.pop();
                    *gdeps = saved;
                }
                CItem::If(g, a, b) => {
                    let Some(d) = deps(&[g]) else { return };
                    let saved = std::mem::replace(gdeps, d);
                    for (pol, branch) in [(true, a), (false, b)] {
                        guards.push((g, pol, sid));
                        branch.iter().for_each(|x| walk(x, sid, guards, gdeps, rv, v, out));
                        guards.pop();
                    }
                    *gdeps = saved;
                }
                _ => {}
            }
        }
        for i in items {
            walk(&i.it, i.sid, &mut Vec::new(), &mut Vec::new(), rv, v, out);
        }
    }

    /// The order in which the variables get values: each after those its rules read where
    /// possible (declaration order otherwise).
    fn rand_order(rules_of: &[Vec<Rule>]) -> Vec<usize> {
        let n = rules_of.len();
        let mut placed: Vec<usize> = Vec::new();
        while placed.len() < n {
            let unmet = |v: usize, placed: &[usize]| rules_of[v].iter().flat_map(|r| r.deps.iter()).filter(|d| !placed.contains(d)).count();
            let next = (0..n).filter(|v| !placed.contains(v)).min_by_key(|&v| unmet(v, &placed)).unwrap();
            placed.push(next);
        }
        placed
    }

    /// The truth (1 bit) of a rule's conditions (a soft constraint's: its bit among them):
    /// a jump over the rule's code when it is off. Returns the patch list.
    fn rule_guard(&mut self, r: &Rule) -> R<Vec<usize>> {
        let mut skips = Vec::new();
        for &(g, pol, gs) in &r.guards {
            let e = if pol { g.clone() } else { ExprKind::Unary(UnOp::LNot, Box::new(g.clone())).into() };
            let (c, cw) = self.truth(&e, gs)?;
            skips.push(self.emit(Instr::Jz { c, w: cw, to: 0 }));
        }
        Ok(skips)
    }

    /// A jump (to patch) taken when the 1-bit value in slot `c` is 1.
    fn jump_if(&mut self, c: u32) -> usize {
        let n = self.tmp(1);
        self.emit(Instr::Un { op: rt::UnOp::Not, d: n, s: c, w: 1 });
        self.emit(Instr::Jz { c: n, w: 1, to: 0 })
    }

    /// Point the jumps `v` at the next instruction.
    fn patch_all(&mut self, v: Vec<usize>) {
        let h = self.here();
        for j in v {
            self.patch(j, h);
        }
    }

    /// Store the `v.w`-bit value in slot `s` into variable `v`.
    fn rvar_store(&mut self, v: &RVar, s: u32, h: Option<u32>) -> R<()> {
        match &v.home {
            Home::Prop { off } => {
                self.emit(Instr::Obj { op: ObjOp::Set, d: NONE, a: h.unwrap(), b: s, off: *off, w: v.w });
            }
            Home::Var { e, sid } => self.store_value(&crate::stmt::Lhs::Expr(e, *sid), s, v.w, rt::StoreMode::Blocking)?,
        }
        Ok(())
    }

    /// Load the value of variable `v` (`h`: the slot of the object's handle).
    fn rvar_load(&mut self, v: &RVar, h: Option<u32>) -> R<u32> {
        Ok(match &v.home {
            Home::Prop { off } => {
                let d = self.tmp(v.w);
                self.emit(Instr::Obj { op: ObjOp::Get, d, a: h.unwrap(), b: NONE, off: *off, w: v.w });
                d
            }
            Home::Var { e, sid } => {
                let s = self.expr(e, *sid, v.w, v.signed)?;
                let d = self.tmp(v.w);
                self.emit(Instr::Copy { d, s, w: v.w });
                d
            }
        })
    }

    /// `this.n.randomize()` of rand handle property `n` (declared in the class of scope
    /// `psid`) of the object in slot `h`, unless the handle is null or its rand_mode is off:
    /// its result into `out`. `only_if`: nothing unless this slot (32 bits) is not 0.
    fn rand_sub(&mut self, n: &str, psid: usize, mode: Option<&Home>, h: u32, out: u32, only_if: Option<u32>) -> R<()> {
        let skip = only_if.map(|c| self.emit(Instr::Jz { c, w: 32, to: 0 }));
        let off = self.mode_skip(mode, Some(h))?;
        let m = Expr::from(ExprKind::Member(Box::new(ExprKind::Ident("this".into()).into()), n.to_string()));
        // (`this` of the class's constraints is the object here)
        let ps = self.sig(self.classes.list[self.class_of_scope(psid).unwrap() as usize].init_this).slot;
        self.emit(Instr::Copy { d: ps, s: h, w: 64 });
        let sh = self.handle_value(&m, psid)?;
        let nn = self.tmp(1);
        self.emit(Instr::Red { op: rt::RedOp::Bool, d: nn, s: sh, w: 64 });
        let null = self.emit(Instr::Jz { c: nn, w: 1, to: 0 });
        let call = Expr::from(ExprKind::Randomize { obj: Some(Box::new(m)), vars: vec![], with: None, std: false, only: None });
        let r2 = self.randomize(&call, psid)?;
        self.emit(Instr::Copy { d: out, s: r2, w: 32 });
        self.patch_all(skip.into_iter().chain([null]).chain(off).collect());
        Ok(())
    }

    /// A jump (to patch) taken when the `rand_mode()` or `constraint_mode()` bit at `mode`
    /// is 0 (None: no bit, no jump).
    fn mode_skip(&mut self, mode: Option<&Home>, h: Option<u32>) -> R<Option<usize>> {
        let Some(m) = mode else { return Ok(None) };
        let on = self.rvar_load(&RVar { names: vec![], w: 1, signed: false, home: m.clone(), cyc: None, mode: None }, h)?;
        let c = self.tmp(1);
        self.emit(Instr::Un { op: rt::UnOp::To2, d: c, s: on, w: 1 });
        Ok(Some(self.emit(Instr::Jz { c, w: 1, to: 0 })))
    }

    /// A 64-bit value of `e` as a bound of variable `v` (sign-extended for a signed one):
    /// computed as wide as `v` when `e` is no wider, as the comparison with `v` does (a sum
    /// wraps around there).
    fn bound64(&mut self, e: &Expr, sid: usize, v: &RVar) -> R<u32> {
        if v.w < 64 && self.type_of(e, sid).is_ok_and(|t| t.width() <= v.w) {
            let s = self.expr(e, sid, v.w, v.signed)?;
            return Ok(self.resize(s, v.w, 64, v.signed));
        }
        self.expr(e, sid, 64, v.signed)
    }

    /// The solving loop: values for `rv`, `res` = 1 on success, else the old values stay
    /// and `res` = 0 (a warning is printed at `at`, unless it is empty). The elements of rand
    /// arrays: the items naming some only to check, the stages giving them values.
    fn solve(&mut self, rv: &[RVar], items: &[Item], (only_check, stages): (&[Item], &[Elems]), h: Option<u32>, res: u32, at: &str) -> R<()> {
        let items = self.unroll(items)?;
        let only_check = self.unroll(only_check)?;
        let items = self.disable_soft(items, rv)?;
        // no random variables (`randomize(null)`): whether the constraints hold, the soft
        // ones aside
        if rv.is_empty() && stages.is_empty() {
            let mut checks = Vec::new();
            for i in &items {
                Self::checks(&i.it, None, i.sid, &mut checks);
            }
            let ok = self.tmp(1);
            let one = self.const_slot(&Const::from_i64(1, 1, false));
            self.emit(Instr::Copy { d: ok, s: one, w: 1 });
            for (e, soft, sid) in checks {
                if soft {
                    continue;
                }
                let (c, cw) = self.truth(&e, sid)?;
                let c1 = self.tmp(1);
                self.emit(Instr::Red { op: rt::RedOp::Bool, d: c1, s: c, w: cw });
                self.emit(Instr::Un { op: rt::UnOp::To2, d: c1, s: c1, w: 1 });
                self.emit(Instr::Bin { op: rt::BinOp::And, d: ok, a: ok, b: c1, w: 1 });
            }
            let z = self.const_slot(&Const::zero(32));
            self.emit(Instr::Copy { d: res, s: z, w: 32 });
            self.emit(Instr::Copy { d: res, s: ok, w: 1 });
            // (a warning, unless the call only checks: `at` empty)
            if !at.is_empty() {
                let skip = self.jump_if(ok);
                let msg = format!("{at}: warning: randomize() found no values that satisfy the constraints");
                self.emit(Instr::Sys(Box::new(rt::SysTask::Display { nl: true, args: vec![rt::FmtArg::Lit(msg)], scope: String::new(), fd: None, texp: 0, radix: 'd' })));
                self.patch_all(vec![skip]);
            }
            return Ok(());
        }
        // the old values (restored when there is no solution)
        let old: Vec<u32> = rv.iter().map(|v| self.rvar_load(v, h)).collect::<R<_>>()?;
        let old: Vec<u32> = old
            .into_iter()
            .zip(rv)
            .map(|(s, v)| {
                let p = self.ptmp(v.w);
                self.emit(Instr::Copy { d: p, s, w: v.w });
                p
            })
            .collect();
        // the soft constraints: hard ones under bits of their own, all on at first; after
        // each TRIES attempts without a solution, the one of lowest priority (IEEE 1800-2017
        // 18.5.14.1: first in `items`) that did not hold is off (all are, if none such)
        let mut softs = Vec::new();
        let items = self.soft_bits(&items, true, &mut softs);
        let only_check = self.soft_bits(&only_check, true, &mut softs);
        let stages: Vec<Elems> = stages
            .iter()
            .map(|st| Elems { items: self.soft_bits(&st.items, false, &mut softs), ..st.clone() })
            .collect();
        let one1 = self.const_slot(&Const::from_i64(1, 1, false));
        let zero1 = self.const_slot(&Const::zero(1));
        for sb in &softs {
            self.emit(Instr::Store { t: Target::Whole { sig: sb.sig }, s: one1, mode: rt::StoreMode::Blocking });
            self.emit(Instr::Copy { d: sb.viol, s: zero1, w: 1 });
        }
        let tries = self.ptmp(32);
        let zero = self.const_slot(&Const::zero(32));
        self.emit(Instr::Copy { d: tries, s: zero, w: 32 });
        let top = self.here();
        if !softs.is_empty() {
            self.soft_round(&softs, tries)?;
        }
        // (with the items that move a term of a sum or difference to the other side, for the
        // rules only: `n == s - 1` gives `s == n + 1`)
        let mut rule_items = items.clone();
        rule_items.extend(items.iter().flat_map(|i| moved_terms(&i.it).into_iter().map(|it| Item { it, sid: i.sid })));
        // (and for a disjunction on random variables, one of its parts, picked anew in each
        // attempt)
        let guided = self.guide_ors(&items, rv)?;
        rule_items.extend(guided);
        let mut rules_of = Vec::new();
        for v in 0..rv.len() {
            let mut r = Vec::new();
            Self::rules(&rule_items, rv, v, &mut r);
            rules_of.push(r);
        }
        let order = Self::rand_order(&rules_of);
        // (a bound that names a variable given its value later: that variable's constant
        // bounds in its place, `v < u` and `u <= 9` giving `v <= 9`)
        for (pos, &vi) in order.iter().enumerate() {
            let later = &order[pos + 1..];
            let mut more = Vec::new();
            for r in &rules_of[vi] {
                let (e, lo, strict) = match r.kind {
                    RuleKind::Lo(e, s) => (e, true, s),
                    RuleKind::Hi(e, s) => (e, false, s),
                    _ => continue,
                };
                // (under both rules' conditions, which read no random variables)
                let Some(&u) = later.iter().find(|&&u| rv[u].names.contains(&key(e))) else { continue };
                if r.deps != [u] {
                    continue;
                }
                for q in rules_of[u].iter().filter(|q| q.deps.is_empty()) {
                    let kind = match (q.kind_bound(lo), lo) {
                        (Some((b, s)), true) => RuleKind::Lo(b, strict || s),
                        (Some((b, s)), false) => RuleKind::Hi(b, strict || s),
                        _ => continue,
                    };
                    let guards = r.guards.iter().chain(&q.guards).copied().collect();
                    more.push(Rule { guards, kind, sid: q.sid, deps: vec![] });
                }
            }
            rules_of[vi].extend(more);
        }
        // the values from the rules whose variables have theirs
        for (pos, &vi) in order.iter().enumerate() {
            let v = &rv[vi];
            let before = &order[..pos];
            let rules: Vec<&Rule> = rules_of[vi].iter().filter(|r| r.deps.iter().all(|d| before.contains(d))).collect();
            self.pick(v, &rules, h)?;
        }
        let ok = self.tmp(1);
        let one = self.const_slot(&Const::from_i64(1, 1, false));
        self.emit(Instr::Copy { d: ok, s: one, w: 1 });
        // all constraints hold (the soft ones in the first phase)? first those without
        // elements of rand arrays; then these elements, one after the other (the arrays first
        // sized), and the rest
        self.check_items(items.iter(), ok)?;
        if !stages.is_empty() {
            let skip = self.emit(Instr::Jz { c: ok, w: 1, to: 0 });
            for st in &stages {
                self.rand_stage(st, h, ok)?;
            }
            self.check_items(only_check.iter(), ok)?;
            self.patch_all(vec![skip]);
        }
        // (the soft constraints that are on and do not hold)
        for sb in &softs {
            let Some((e, sid)) = &sb.holds else { continue };
            let (c, cw) = self.truth(e, *sid)?;
            let c1 = self.tmp(1);
            self.emit(Instr::Red { op: rt::RedOp::Bool, d: c1, s: c, w: cw });
            self.emit(Instr::Un { op: rt::UnOp::To2, d: c1, s: c1, w: 1 });
            self.emit(Instr::Un { op: rt::UnOp::Not, d: c1, s: c1, w: 1 });
            let on = self.sig(sb.sig).slot;
            self.emit(Instr::Bin { op: rt::BinOp::And, d: c1, a: c1, b: on, w: 1 });
            self.emit(Instr::Bin { op: rt::BinOp::Or, d: sb.viol, a: sb.viol, b: c1, w: 1 });
        }
        // the randc variables' values not given yet in their cycles, in the first half of
        // each phase (then a value of a cycle that constraints leave no value of starts a
        // new one)
        if rv.iter().any(|v| v.cyc.is_some()) {
            let ph = self.tmp(32);
            let t = self.const_slot(&Const::from_i64(TRIES, 32, true));
            self.emit(Instr::Bin { op: rt::BinOp::Mod, d: ph, a: tries, b: t, w: 32 });
            let half = self.const_slot(&Const::from_i64(TRIES / 2, 32, true));
            let first = self.tmp(1);
            self.emit(Instr::Cmp { op: rt::CmpOp::Lt, d: first, a: ph, b: half, w: 32 });
            let skip = self.emit(Instr::Jz { c: first, w: 1, to: 0 });
            for v in rv {
                let Some(key) = v.cyc else { continue };
                let off = self.mode_skip(v.mode.as_ref(), h)?;
                let x = self.rvar_load(v, h)?;
                let free = self.tmp(1);
                let obj = self.code.rand_obj.unwrap_or(NONE);
                self.emit(Instr::SysF { d: free, f: SysFn::RandcFree { v: x, w: v.w, obj, key } });
                self.emit(Instr::Bin { op: rt::BinOp::And, d: ok, a: ok, b: free, w: 1 });
                self.patch_all(off.into_iter().collect());
            }
            self.patch_all(vec![skip]);
        }
        let done = self.jump_if(ok);
        // another attempt
        let one32 = self.const_slot(&Const::from_i64(1, 32, true));
        self.emit(Instr::Bin { op: rt::BinOp::Add, d: tries, a: tries, b: one32, w: 32 });
        let all = self.const_slot(&Const::from_i64((softs.len().max(1) as i64 + 1) * TRIES, 32, true));
        let more = self.tmp(1);
        self.emit(Instr::Cmp { op: rt::CmpOp::LtS, d: more, a: tries, b: all, w: 32 });
        let again = self.emit(Instr::Jz { c: more, w: 1, to: 0 });
        self.emit(Instr::Jmp { to: top });
        self.patch_all(vec![again]);
        // no solution: the old values, 0 and a warning
        for (v, &o) in rv.iter().zip(&old) {
            self.rvar_store(v, o, h)?;
        }
        let z = self.const_slot(&Const::zero(32));
        self.emit(Instr::Copy { d: res, s: z, w: 32 });
        if !at.is_empty() {
            let msg = format!("{at}: warning: randomize() found no values that satisfy the constraints");
            let scope = String::new();
            self.emit(Instr::Sys(Box::new(rt::SysTask::Display { nl: true, args: vec![rt::FmtArg::Lit(msg)], scope, fd: None, texp: 0, radix: 'd' })));
        }
        let fail_end = self.emit(Instr::Jmp { to: 0 });
        self.patch_all(vec![done]);
        for v in rv {
            let Some(key) = v.cyc else { continue };
            let off = self.mode_skip(v.mode.as_ref(), h)?;
            let x = self.rvar_load(v, h)?;
            let d = self.tmp(1);
            let obj = self.code.rand_obj.unwrap_or(NONE);
            self.emit(Instr::SysF { d, f: SysFn::RandcMark { v: x, w: v.w, obj, key } });
            self.patch_all(off.into_iter().collect());
        }
        let one32 = self.const_slot(&Const::from_i64(1, 32, true));
        self.emit(Instr::Copy { d: res, s: one32, w: 32 });
        self.patch_all(vec![fail_end]);
        Ok(())
    }

    /// The items with each soft constraint a hard one under a new bit of its own
    /// (`SoftBit`, appended to `softs` in the items' order; `follow`: whether it holds is
    /// recorded).
    fn soft_bits(&mut self, items: &[Item], follow: bool, softs: &mut Vec<SoftBit>) -> Vec<Item> {
        /// `it` (under conditions `guards`) with its soft constraints replaced.
        fn walk(me: &mut Compiler, it: &CItem, sid: usize, guards: &mut Vec<Expr>, follow: bool, softs: &mut Vec<SoftBit>) -> CItem {
            let hard = match it {
                CItem::Expr { soft: true, e } => CItem::Expr { soft: false, e: e.clone() },
                CItem::Inside { soft: true, e, set } => CItem::Inside { soft: false, e: e.clone(), set: set.clone() },
                CItem::Dist { soft: true, e, items } => CItem::Dist { soft: false, e: e.clone(), items: items.clone() },
                CItem::Implies(g, v) => {
                    guards.push(g.clone());
                    let v = v.iter().map(|x| walk(me, x, sid, guards, follow, softs)).collect();
                    guards.pop();
                    return CItem::Implies(g.clone(), v);
                }
                CItem::If(g, a, b) => {
                    guards.push(g.clone());
                    let a = a.iter().map(|x| walk(me, x, sid, guards, follow, softs)).collect();
                    guards.pop();
                    guards.push(ExprKind::Unary(UnOp::LNot, Box::new(g.clone())).into());
                    let b = b.iter().map(|x| walk(me, x, sid, guards, follow, softs)).collect();
                    guards.pop();
                    return CItem::If(g.clone(), a, b);
                }
                _ => return it.clone(),
            };
            let (n, sig) = me.rand_hidden(sid, 1);
            let holds = follow.then(|| {
                let e = Compiler::item_expr(&hard);
                let e = match guards.iter().cloned().reduce(|a, b| bin(BinOp::LAnd, a, b)) {
                    Some(g) => bin(BinOp::LOr, ExprKind::Unary(UnOp::LNot, Box::new(g)).into(), e),
                    None => e,
                };
                (e, sid)
            });
            let viol = me.ptmp(1);
            softs.push(SoftBit { sig, holds, viol });
            CItem::If(ExprKind::Ident(n).into(), vec![hard], vec![])
        }
        items.iter().map(|i| Item { it: walk(self, &i.it, i.sid, &mut Vec::new(), follow, softs), sid: i.sid }).collect()
    }

    /// At the start of an attempt: after each TRIES attempts (`tries`) without a solution,
    /// the soft constraint of lowest priority that was on and did not hold is off (all are,
    /// if none such), and none counts as not holding.
    fn soft_round(&mut self, softs: &[SoftBit], tries: u32) -> R<()> {
        let t = self.const_slot(&Const::from_i64(TRIES, 32, true));
        let z32 = self.const_slot(&Const::zero(32));
        let ph = self.tmp(32);
        self.emit(Instr::Bin { op: rt::BinOp::Mod, d: ph, a: tries, b: t, w: 32 });
        let (at, started) = (self.tmp(1), self.tmp(1));
        self.emit(Instr::Cmp { op: rt::CmpOp::Eq, d: at, a: ph, b: z32, w: 32 });
        self.emit(Instr::Cmp { op: rt::CmpOp::Ne, d: started, a: tries, b: z32, w: 32 });
        self.emit(Instr::Bin { op: rt::BinOp::And, d: at, a: at, b: started, w: 1 });
        let skip = self.emit(Instr::Jz { c: at, w: 1, to: 0 });
        let (one1, zero1) = (self.const_slot(&Const::from_i64(1, 1, false)), self.const_slot(&Const::zero(1)));
        let found = self.ptmp(1);
        self.emit(Instr::Copy { d: found, s: zero1, w: 1 });
        let off = |me: &mut Self, sig: u32| me.emit(Instr::Store { t: Target::Whole { sig }, s: zero1, mode: rt::StoreMode::Blocking });
        let mut done = Vec::new();
        for sb in softs.iter().filter(|sb| sb.holds.is_some()) {
            let on = self.sig(sb.sig).slot;
            let c = self.tmp(1);
            self.emit(Instr::Bin { op: rt::BinOp::And, d: c, a: on, b: sb.viol, w: 1 });
            let next = self.emit(Instr::Jz { c, w: 1, to: 0 });
            off(self, sb.sig);
            self.emit(Instr::Copy { d: found, s: one1, w: 1 });
            done.push(self.emit(Instr::Jmp { to: 0 }));
            self.patch_all(vec![next]);
        }
        for sb in softs {
            off(self, sb.sig);
        }
        self.patch_all(done);
        for sb in softs {
            self.emit(Instr::Copy { d: sb.viol, s: zero1, w: 1 });
        }
        self.patch_all(vec![skip]);
        Ok(())
    }

    /// For each disjunction (`a || b || ...`) among the items (in their conjunctions, under
    /// their conditions) that reads random variables: one of its parts as an item under the
    /// condition that a choice variable, given a random value here, picks it. Rules come
    /// from these items only, the disjunctions themselves are checked.
    fn guide_ors(&mut self, items: &[Item], rv: &[RVar]) -> R<Vec<Item>> {
        /// The parts of each disjunction in item `it` (an expression).
        fn find(it: &CItem, rv: &[RVar], out: &mut Vec<Vec<Expr>>) {
            let CItem::Expr { e, .. } = it else { return };
            let mut parts = vec![e];
            while let Some(x) = parts.pop() {
                match &x.kind {
                    ExprKind::Binary(BinOp::LAnd, a, b) => {
                        parts.push(a);
                        parts.push(b);
                    }
                    ExprKind::Binary(BinOp::LOr, ..) if Compiler::reads_rand(x, rv) => {
                        let mut ds = Vec::new();
                        let mut st = vec![x];
                        while let Some(y) = st.pop() {
                            match &y.kind {
                                ExprKind::Binary(BinOp::LOr, a, b) => {
                                    st.push(b);
                                    st.push(a);
                                }
                                _ => ds.push(y.clone()),
                            }
                        }
                        out.push(ds);
                    }
                    _ => {}
                }
            }
        }
        /// `it` with each disjunction replaced by its guided parts (`pick(n)`: the choice of
        /// the next one, among n), items without one dropped.
        fn guide(it: &CItem, rv: &[RVar], pick: &mut dyn FnMut(usize) -> Expr) -> Option<CItem> {
            match it {
                CItem::Expr { soft, .. } => {
                    let mut ors = Vec::new();
                    find(it, rv, &mut ors);
                    let mut out = Vec::new();
                    for ds in ors {
                        let c = pick(ds.len());
                        for (k, d) in ds.into_iter().enumerate() {
                            out.push(CItem::Implies(bin(BinOp::Eq, c.clone(), num(k as i64)), vec![CItem::Expr { soft: *soft, e: d }]));
                        }
                    }
                    (!out.is_empty()).then(|| CItem::If(num(1), out, vec![]))
                }
                CItem::Implies(g, v) => {
                    let v: Vec<CItem> = v.iter().filter_map(|x| guide(x, rv, pick)).collect();
                    (!v.is_empty()).then(|| CItem::Implies(g.clone(), v))
                }
                CItem::If(g, a, b) => {
                    let a: Vec<CItem> = a.iter().filter_map(|x| guide(x, rv, pick)).collect();
                    let b: Vec<CItem> = b.iter().filter_map(|x| guide(x, rv, pick)).collect();
                    (!a.is_empty() || !b.is_empty()).then(|| CItem::If(g.clone(), a, b))
                }
                _ => None,
            }
        }
        let mut out = Vec::new();
        for i in items {
            // (the choices: variables of the item's scope, given values below)
            let mut picks: Vec<(String, usize)> = Vec::new();
            let mut pick = |n: usize| {
                let name = format!("$rpick{}", picks.len());
                picks.push((name.clone(), n));
                Expr::from(ExprKind::Ident(name))
            };
            let Some(mut it) = guide(&i.it, rv, &mut pick) else { continue };
            for (name, n) in picks {
                let (hn, hs) = self.rand_hidden(i.sid, 32);
                it = subst_item_to(&it, &name, &ExprKind::Ident(hn).into());
                let (lo, hi) = (self.const_slot(&Const::from_i64(0, 64, false)), self.const_slot(&Const::from_i64(n as i64 - 1, 64, false)));
                let d = self.tmp(64);
                self.emit(Instr::SysF { d, f: SysFn::RandRange { lo, hi, w: 32, signed: false, obj: self.code.rand_obj.unwrap_or(NONE) } });
                self.emit(Instr::Store { t: Target::Whole { sig: hs }, s: d, mode: rt::StoreMode::Blocking });
            }
            out.push(Item { it, sid: i.sid });
        }
        Ok(out)
    }

    /// A value for variable `v` from `rules` (their variables have theirs) into its home,
    /// unless its rand_mode is off.
    fn pick(&mut self, v: &RVar, rules: &[&Rule], h: Option<u32>) -> R<()> {
        // (a variable whose rand_mode is off keeps its value: a state variable)
        let off = self.mode_skip(v.mode.as_ref(), h)?;
        let val = self.tmp(v.w.max(64));
        let picked = self.tmp(1);
        let z1 = self.const_slot(&Const::zero(1));
        self.emit(Instr::Copy { d: picked, s: z1, w: 1 });
        // the range the bounds leave (`v < e`, `v >= e`, `v == e`, ...)
        let bounds = if v.w <= 64 { Some(self.rand_bounds(v, rules)?) } else { None };
        // a set (inside, dist) whose conditions hold (an inside range within the bounds)
        for r in rules.iter().copied().filter(|r| matches!(r.kind, RuleKind::Inside(_) | RuleKind::Dist(_))) {
            let mut skips = vec![self.jump_if(picked)];
            skips.extend(self.rule_guard(r)?);
            match r.kind {
                RuleKind::Inside(set) => self.pick_inside(set, r.sid, v, val, bounds)?,
                RuleKind::Dist(d) => self.pick_dist(d, r.sid, v, val)?,
                _ => unreachable!(),
            }
            let one = self.const_slot(&Const::from_i64(1, 1, false));
            self.emit(Instr::Copy { d: picked, s: one, w: 1 });
            self.patch_all(skips);
        }
        // otherwise a value in the range the bounds leave
        let skip = self.jump_if(picked);
        if let Some((lo, hi)) = bounds {
            let obj = self.code.rand_obj.unwrap_or(NONE);
            let f = match v.cyc {
                Some(key) => SysFn::RandcPick { lo, hi, w: v.w, signed: v.signed, obj, key },
                None => SysFn::RandRange { lo, hi, w: v.w, signed: v.signed, obj },
            };
            self.emit(Instr::SysF { d: val, f });
        } else {
            self.emit(Instr::SysF { d: val, f: SysFn::RandRange { lo: NONE, hi: NONE, w: v.w, signed: false, obj: self.code.rand_obj.unwrap_or(NONE) } });
        }
        self.patch_all(vec![skip]);
        self.rvar_store(v, val, h)?;
        self.patch_all(off.into_iter().collect());
        Ok(())
    }

    /// `ok` (1 bit) and-ed with whether the items hold.
    fn check_items<'i>(&mut self, items: impl Iterator<Item = &'i Item>, ok: u32) -> R<()> {
        let mut checks = Vec::new();
        for i in items {
            Self::checks(&i.it, None, i.sid, &mut checks);
        }
        for (e, _, sid) in checks {
            let c = self.truth(&e, sid)?;
            let c1 = self.tmp(1);
            self.emit(Instr::Red { op: rt::RedOp::Bool, d: c1, s: c.0, w: c.1 });
            // (x: false)
            self.emit(Instr::Un { op: rt::UnOp::To2, d: c1, s: c1, w: 1 });
            self.emit(Instr::Bin { op: rt::BinOp::And, d: ok, a: ok, b: c1, w: 1 });
        }
        Ok(())
    }

    /// The elements of a rand array (stage `st`): the array gets its new size, then each
    /// element a value from the stage's items and `ok` and-ed with whether they hold for it.
    fn rand_stage(&mut self, st: &Elems, h: Option<u32>, ok: u32) -> R<()> {
        let line = self.line;
        if let Some(hs) = st.size {
            let off = self.mode_skip(st.var.mode.as_ref(), h)?;
            let hn = self.sig(hs).name.rsplit('.').next().unwrap().to_string();
            let n = Expr::from(ExprKind::Ident(hn));
            self.resize_rand(&st.arr, n, st.queue, st.sid)?;
            self.patch_all(off.into_iter().collect());
        }
        let ExprKind::Ident(ivn) = &st.iv.kind else { unreachable!() };
        let set = |v: Expr| Stmt::Assign { lhs: ExprKind::Ident(ivn.clone()).into(), rhs: v, nonblocking: false, timing: None, line };
        self.stmt(&set(num(0)), st.sid)?;
        let top = self.here();
        let size = Expr::from(ExprKind::MethodCall(Box::new(st.arr.clone()), "size".into(), vec![]));
        let (c, cw) = self.truth(&bin(BinOp::Lt, st.iv.clone(), size), st.sid)?;
        let exit = self.emit(Instr::Jz { c, w: cw, to: 0 });
        let mut rules = Vec::new();
        Self::rules(&st.items, std::slice::from_ref(&st.var), 0, &mut rules);
        let rules: Vec<&Rule> = rules.iter().collect();
        self.pick(&st.var, &rules, h)?;
        self.check_items(st.items.iter(), ok)?;
        self.stmt(&set(bin(BinOp::Add, st.iv.clone(), num(1))), st.sid)?;
        self.emit(Instr::Jmp { to: top });
        self.patch_all(vec![exit]);
        Ok(())
    }

    /// Rand array `a` (in scope `sid`) resized to `n` elements (a queue emptied first).
    fn resize_rand(&mut self, a: &Expr, n: Expr, queue: bool, sid: usize) -> R<()> {
        let line = self.line;
        if queue {
            let call = |m: &str, args: Vec<Expr>| Stmt::MethodCall { obj: a.clone(), name: m.into(), args, line };
            self.stmt(&call("delete", vec![]), sid)?;
            let fill = Stmt::Repeat { count: n, body: Box::new(call("push_back", vec![num(0)])), line };
            self.stmt(&fill, sid)?;
        } else {
            let new = Expr::from(ExprKind::NewArray(Box::new(n), None));
            self.stmt(&Stmt::Assign { lhs: a.clone(), rhs: new, nonblocking: false, timing: None, line }, sid)?;
        }
        Ok(())
    }

    /// The range (lo, hi: 64-bit slots) the bounds among `rules` leave for `v` (at most 64
    /// bits): its type's range narrowed by `v > e`, `v <= e`, `v == e`, ... whose conditions
    /// hold.
    fn rand_bounds(&mut self, v: &RVar, rules: &[&Rule]) -> R<(u32, u32)> {
        let (lo, hi) = (self.tmp(64), self.tmp(64));
        let (min, max) = if v.signed {
            (-(1i128 << (v.w - 1)), (1i128 << (v.w - 1)) - 1)
        } else {
            (0, (1i128 << v.w) - 1)
        };
        let c64 = |me: &mut Self, x: i128| me.const_slot(&Const::from_i64(x as i64, 64, v.signed));
        let (cmin, cmax) = (c64(self, min), c64(self, max));
        self.emit(Instr::Copy { d: lo, s: cmin, w: 64 });
        self.emit(Instr::Copy { d: hi, s: cmax, w: 64 });
        let one64 = c64(self, 1);
        for r in rules.iter().copied() {
            let (e, is_lo, is_hi, strict) = match r.kind {
                RuleKind::Lo(e, s) => (e, true, false, s),
                RuleKind::Hi(e, s) => (e, false, true, s),
                RuleKind::Eq(e) => (e, true, true, false),
                _ => continue,
            };
            let skips = self.rule_guard(r)?;
            let b = self.bound64(e, r.sid, v)?;
            let b2 = self.tmp(64);
            let op = if is_lo { rt::BinOp::Add } else { rt::BinOp::Sub };
            if strict {
                self.emit(Instr::Bin { op, d: b2, a: b, b: one64, w: 64 });
            } else {
                self.emit(Instr::Copy { d: b2, s: b, w: 64 });
            }
            if is_lo {
                self.max64(lo, b2, v.signed);
            }
            if is_hi {
                self.min64(hi, b2, v.signed);
            }
            self.patch_all(skips);
        }
        Ok((lo, hi))
    }

    /// `x = max(x, b)` (64 bits).
    fn max64(&mut self, x: u32, b: u32, signed: bool) {
        let lt = if signed { rt::CmpOp::LtS } else { rt::CmpOp::Lt };
        let c = self.tmp(1);
        self.emit(Instr::Cmp { op: lt, d: c, a: x, b, w: 64 });
        let j = self.emit(Instr::Jz { c, w: 1, to: 0 });
        self.emit(Instr::Copy { d: x, s: b, w: 64 });
        self.patch_all(vec![j]);
    }

    /// `x = min(x, b)` (64 bits).
    fn min64(&mut self, x: u32, b: u32, signed: bool) {
        let lt = if signed { rt::CmpOp::LtS } else { rt::CmpOp::Lt };
        let c = self.tmp(1);
        self.emit(Instr::Cmp { op: lt, d: c, a: b, b: x, w: 64 });
        let j = self.emit(Instr::Jz { c, w: 1, to: 0 });
        self.emit(Instr::Copy { d: x, s: b, w: 64 });
        self.patch_all(vec![j]);
    }

    /// A value of `set` (`inside`) into `val`: one of its items at random, a value of a range
    /// at random.
    fn pick_inside(&mut self, set: &[(Expr, Option<Expr>)], sid: usize, v: &RVar, val: u32, bounds: Option<(u32, u32)>) -> R<()> {
        let n = set.len() as i64;
        let (lo, hi) = (self.const_slot(&Const::zero(64)), self.const_slot(&Const::from_i64(n - 1, 64, false)));
        let k = self.tmp(64);
        self.emit(Instr::SysF { d: k, f: SysFn::RandRange { lo, hi, w: 64, signed: false, obj: self.code.rand_obj.unwrap_or(NONE) } });
        for (j, (a, b)) in set.iter().enumerate() {
            let kj = self.const_slot(&Const::from_i64(j as i64, 64, false));
            let is = self.tmp(1);
            self.emit(Instr::Cmp { op: rt::CmpOp::Eq, d: is, a: k, b: kj, w: 64 });
            let skip = self.emit(Instr::Jz { c: is, w: 1, to: 0 });
            self.range_value(a, b.as_ref(), sid, v, val, bounds)?;
            self.patch_all(vec![skip]);
        }
        Ok(())
    }

    /// A value of `[a:b]` (or `a`) into `val`; a range within `bounds` (lo, hi) if given.
    fn range_value(&mut self, a: &Expr, b: Option<&Expr>, sid: usize, v: &RVar, val: u32, bounds: Option<(u32, u32)>) -> R<()> {
        let w = v.w.max(64);
        match b {
            None => {
                let s = self.expr(a, sid, w, v.signed)?;
                self.emit(Instr::Copy { d: val, s, w });
            }
            Some(b) => {
                let (x, y) = (self.bound64(a, sid, v)?, self.bound64(b, sid, v)?);
                // (either order)
                let (lo, hi) = (self.tmp(64), self.tmp(64));
                let lt = if v.signed { rt::CmpOp::LtS } else { rt::CmpOp::Lt };
                let c = self.tmp(1);
                self.emit(Instr::Cmp { op: lt, d: c, a: y, b: x, w: 64 });
                self.emit(Instr::Copy { d: lo, s: x, w: 64 });
                self.emit(Instr::Copy { d: hi, s: y, w: 64 });
                let j = self.emit(Instr::Jz { c, w: 1, to: 0 });
                self.emit(Instr::Copy { d: lo, s: y, w: 64 });
                self.emit(Instr::Copy { d: hi, s: x, w: 64 });
                self.patch_all(vec![j]);
                // (an empty intersection gives a value the check rejects: another attempt)
                if let Some((blo, bhi)) = bounds {
                    self.max64(lo, blo, v.signed);
                    self.min64(hi, bhi, v.signed);
                }
                let obj = self.code.rand_obj.unwrap_or(NONE);
                let f = match v.cyc {
                    Some(key) => SysFn::RandcPick { lo, hi, w: v.w, signed: v.signed, obj, key },
                    None => SysFn::RandRange { lo, hi, w: v.w.min(64), signed: v.signed, obj },
                };
                self.emit(Instr::SysF { d: val, f });
            }
        }
        Ok(())
    }

    /// A value of `dist` items into `val`, by their weights.
    fn pick_dist(&mut self, items: &[ferrooxide_front::ast::DistItem], sid: usize, v: &RVar, val: u32) -> R<()> {
        // each item's weight (`:=` of a range: per value), and their running sum
        let total = self.tmp(64);
        let z = self.const_slot(&Const::zero(64));
        self.emit(Instr::Copy { d: total, s: z, w: 64 });
        let mut ends = Vec::new();
        for d in items {
            let w = self.expr(&d.weight, sid, 64, false)?;
            let wt = self.tmp(64);
            match (&d.hi, d.per_value) {
                (Some(hi), true) => {
                    let size = bin(BinOp::Add, bin(BinOp::Sub, hi.clone(), d.lo.clone()), num(1));
                    let s = self.expr(&size, sid, 64, false)?;
                    self.emit(Instr::Bin { op: rt::BinOp::Mul, d: wt, a: w, b: s, w: 64 });
                }
                _ => {
                    self.emit(Instr::Copy { d: wt, s: w, w: 64 });
                }
            }
            let e = self.tmp(64);
            self.emit(Instr::Bin { op: rt::BinOp::Add, d: e, a: total, b: wt, w: 64 });
            self.emit(Instr::Copy { d: total, s: e, w: 64 });
            ends.push(e);
        }
        // r in [0, total): the first item whose running sum exceeds it
        let r = self.tmp(64);
        let hi = self.tmp(64);
        let one = self.const_slot(&Const::from_i64(1, 64, false));
        self.emit(Instr::Bin { op: rt::BinOp::Sub, d: hi, a: total, b: one, w: 64 });
        self.emit(Instr::SysF { d: r, f: SysFn::RandRange { lo: z, hi, w: 64, signed: false, obj: self.code.rand_obj.unwrap_or(NONE) } });
        let mut out = Vec::new();
        for (d, e) in items.iter().zip(ends) {
            let c = self.tmp(1);
            self.emit(Instr::Cmp { op: rt::CmpOp::Lt, d: c, a: r, b: e, w: 64 });
            let skip = self.emit(Instr::Jz { c, w: 1, to: 0 });
            self.range_value(&d.lo, d.hi.as_ref(), sid, v, val, None)?;
            out.push(self.emit(Instr::Jmp { to: 0 }));
            self.patch_all(vec![skip]);
        }
        self.patch_all(out);
        Ok(())
    }

    /// The items with the reduction methods (`sum`, `product`, `and`, `or`, `xor`, without
    /// `with`) of one-dimensional fixed-size arrays of vectors written out over their
    /// elements, as wide as an element (IEEE 1800-2017 18.5.8.2, 7.12.3). `s == e` of a sum
    /// becomes, per element `a[i]`, `a[i] == e - (the others)` (when `e` is no wider than an
    /// element): a rule for the random element that gets its value last.
    fn expand_reductions(&mut self, items: Vec<Item>, rv: &[RVar]) -> R<Vec<Item>> {
        // the calls: (call, its operator, the elements, their width and sign)
        let mut calls: Vec<(Expr, BinOp, Vec<Expr>, u32, bool)> = Vec::new();
        let mut eqs: Vec<(Expr, usize)> = Vec::new();
        for i in &items {
            let mut found: Vec<Expr> = Vec::new();
            let mut cands: Vec<Expr> = Vec::new();
            {
                let mut collect = |e: &Expr| {
                    if matches!(e.kind, ExprKind::MethodCall(..) | ExprKind::Call(..) | ExprKind::Hier(_)) {
                        cands.push(e.clone());
                    }
                    if let ExprKind::Binary(BinOp::Eq, ..) = e.kind {
                        found.push(e.clone());
                    }
                };
                Self::visit(&i.it, &mut |it| {
                    if let CItem::Expr { e, .. } | CItem::Inside { e, .. } | CItem::Dist { e, .. } = it {
                        Self::walk_expr(e, &mut collect);
                    }
                });
            }
            for c in cands {
                let (op, arr) = match &c.kind {
                    ExprKind::MethodCall(o, m, a) if a.iter().all(|x| matches!(x.kind, ExprKind::EmptyArg)) => (m.clone(), (**o).clone()),
                    ExprKind::Call(n, a) if a.iter().all(|x| matches!(x.kind, ExprKind::EmptyArg)) => match n.rsplit_once('.') {
                        Some((b, m)) => {
                            let p: Vec<String> = b.split('.').map(String::from).collect();
                            (m.to_string(), Expr::from(if p.len() == 1 { ExprKind::Ident(b.to_string()) } else { ExprKind::Hier(p) }))
                        }
                        None => continue,
                    },
                    ExprKind::Hier(p) if p.len() >= 2 => {
                        let b = &p[..p.len() - 1];
                        (p[p.len() - 1].clone(), Expr::from(if b.len() == 1 { ExprKind::Ident(b[0].clone()) } else { ExprKind::Hier(b.to_vec()) }))
                    }
                    _ => continue,
                };
                let op = match op.as_str() {
                    "sum" => BinOp::Add,
                    "product" => BinOp::Mul,
                    "and" => BinOp::And,
                    "or" => BinOp::Or,
                    "xor" => BinOp::Xor,
                    _ => continue,
                };
                let Some(f) = self.fixed_arr(&arr, i.sid)? else { continue };
                if f.elem.leaf != crate::types::Leaf::Bits || f.elem.class != NONE {
                    continue;
                }
                let elems: Vec<Expr> = (0..f.n).map(|k| Self::fixed_elem_at(&f, &arr, k)).collect();
                calls.push((c, op, elems, f.elem.w, f.elem.signed));
            }
            for e in found {
                eqs.push((e, i.sid));
            }
        }
        if calls.is_empty() {
            return Ok(items);
        }
        let join = |op: BinOp, v: &[Expr]| v.iter().cloned().reduce(|a, b| bin(op, a, b)).unwrap_or(num(0));
        let cast = |w: u32, signed: bool, e: Expr| -> Expr {
            let sign = if signed { CastSign::Signed } else { CastSign::Unsigned };
            ExprKind::SizeCast { width: Box::new(num(w as i64)), sign, e: Box::new(e) }.into()
        };
        // `sum == e` and `e == sum`: each random element on its own
        let mut whole: Vec<(String, Expr)> = Vec::new();
        for (eq, sid) in &eqs {
            let ExprKind::Binary(BinOp::Eq, l, r) = &eq.kind else { continue };
            for (s, other) in [(l, r), (r, l)] {
                let Some((_, _, elems, w, signed)) = calls.iter().find(|c| c.1 == BinOp::Add && key(&c.0) == key(s)) else { continue };
                if Self::reads_rand(other, rv) || self.type_of(other, *sid).map_or(true, |t| t.width() > *w) {
                    continue;
                }
                let parts: Vec<Expr> = (0..elems.len())
                    .map(|k| {
                        let others: Vec<Expr> = elems.iter().enumerate().filter(|(j, _)| *j != k).map(|(_, x)| x.clone()).collect();
                        let rest = if others.is_empty() { (**other).clone() } else { bin(BinOp::Sub, (**other).clone(), join(BinOp::Add, &others)) };
                        bin(BinOp::Eq, elems[k].clone(), cast(*w, *signed, rest))
                    })
                    .collect();
                whole.push((key(eq), join(BinOp::LAnd, &parts)));
                break;
            }
        }
        let calls: Vec<(String, Expr)> = calls.into_iter().map(|(c, op, elems, w, signed)| (key(&c), cast(w, signed, join(op, &elems)))).collect();
        let f = |e: &Expr| {
            let mut x = e.clone();
            for (k, to) in whole.iter().chain(calls.iter()) {
                x = replace(&x, std::slice::from_ref(k), to);
            }
            x
        };
        Ok(items.into_iter().map(|i| Item { it: map_item(&i.it, &f), sid: i.sid }).collect())
    }

    /// Call `f` on `e` and on each expression inside it.
    fn walk_expr(e: &Expr, f: &mut dyn FnMut(&Expr)) {
        f(e);
        e.for_each_child(&mut |c| Self::walk_expr(c, f));
    }

    /// The items without the soft constraints a `disable soft v` discards (IEEE 1800-2017
    /// 18.5.14.2): those of lower priority (earlier in `items`) that name `v`. A `disable soft`
    /// under conditions keeps them under the opposite condition (the conditions taken before
    /// the solving: they may not read random variables).
    fn disable_soft(&mut self, mut items: Vec<Item>, rv: &[RVar]) -> R<Vec<Item>> {
        /// Whether `it` is a soft item.
        fn is_soft(it: &CItem) -> bool {
            matches!(it, CItem::Expr { soft: true, .. } | CItem::Inside { soft: true, .. } | CItem::Dist { soft: true, .. })
        }
        /// The `disable soft` items in `it`: (their number among the soft and `disable soft`
        /// items, counted in `n`, the conditions they are under, the variable).
        type Found = Vec<(usize, Vec<(Expr, bool)>, Expr)>;
        fn find(it: &CItem, n: &mut usize, guards: &mut Vec<(Expr, bool)>, out: &mut Found) {
            match it {
                CItem::DisableSoft(e) => {
                    *n += 1;
                    out.push((*n, guards.clone(), e.clone()));
                }
                CItem::Implies(g, v) => {
                    guards.push((g.clone(), true));
                    v.iter().for_each(|x| find(x, n, guards, out));
                    guards.pop();
                }
                CItem::If(g, a, b) => {
                    for (pol, v) in [(true, a), (false, b)] {
                        guards.push((g.clone(), pol));
                        v.iter().for_each(|x| find(x, n, guards, out));
                        guards.pop();
                    }
                }
                _ if is_soft(it) => *n += 1,
                _ => {}
            }
        }
        /// `it` with `f` applied to each soft item numbered (in the count `n`, as `find`)
        /// below `upto` that `names` accepts.
        fn rewrite(it: &CItem, n: &mut usize, upto: usize, names: &dyn Fn(&CItem) -> bool, f: &dyn Fn(CItem) -> CItem) -> CItem {
            let all = |v: &[CItem], n: &mut usize| v.iter().map(|x| rewrite(x, n, upto, names, f)).collect::<Vec<_>>();
            match it {
                CItem::Implies(g, v) => CItem::Implies(g.clone(), all(v, n)),
                CItem::If(g, a, b) => {
                    let a = all(a, n);
                    CItem::If(g.clone(), a, all(b, n))
                }
                CItem::DisableSoft(_) => {
                    *n += 1;
                    it.clone()
                }
                _ if is_soft(it) => {
                    *n += 1;
                    if *n < upto && names(it) {
                        f(it.clone())
                    } else {
                        it.clone()
                    }
                }
                _ => it.clone(),
            }
        }
        let mut plan = Vec::new();
        let mut n = 0;
        for i in &items {
            let mut v = Vec::new();
            find(&i.it, &mut n, &mut Vec::new(), &mut v);
            plan.extend(v.into_iter().map(|(at, g, e)| (at, g, e, i.sid)));
        }
        for (at, guards, e, dsid) in plan {
            // the variable it names: a random variable (by any of its names) or another one
            let var = rv.iter().position(|v| v.names.contains(&key(&e)));
            let ek = key(&e);
            let names = |it: &CItem| -> bool {
                let x = Self::item_expr(it);
                match var {
                    Some(v) => Self::deps_of(&x, rv).contains(&v),
                    None => Self::any_expr(&x, &|y| key(y) == ek),
                }
            };
            // its conditions, taken now, in a variable every item's scope sees
            let cond = if guards.is_empty() {
                None
            } else {
                let mut c: Option<Expr> = None;
                for (g, pol) in guards {
                    if Self::reads_rand(&g, rv) {
                        return self.err("disable soft under a condition on random variables is not supported");
                    }
                    let g = if pol { g } else { ExprKind::Unary(UnOp::LNot, Box::new(g)).into() };
                    c = Some(match c {
                        Some(c) => bin(BinOp::LAnd, c, g),
                        None => g,
                    });
                }
                let (hn, hs) = self.rand_hidden(dsid, 1);
                let (t, tw) = self.truth(&c.unwrap(), dsid)?;
                let b = self.tmp(1);
                self.emit(Instr::Red { op: rt::RedOp::Bool, d: b, s: t, w: tw });
                self.emit(Instr::Un { op: rt::UnOp::To2, d: b, s: b, w: 1 });
                self.store_value(&crate::stmt::Lhs::Sig(hs), b, 1, rt::StoreMode::Blocking)?;
                for i in &items {
                    self.scopes[i.sid].syms.insert(hn.clone(), Sym::Sig(hs));
                }
                Some(Expr::from(ExprKind::Ident(hn)))
            };
            // the soft items before it that name the variable: gone (a soft item that always
            // holds keeps the count of the later ones), or kept when its conditions do not hold
            let f = |x: CItem| match &cond {
                None => CItem::Expr { soft: true, e: num(1) },
                Some(c) => CItem::Implies(ExprKind::Unary(UnOp::LNot, Box::new(c.clone())).into(), vec![x]),
            };
            let mut n = 0;
            for i in items.iter_mut() {
                i.it = rewrite(&i.it, &mut n, at, &names, &f);
            }
        }
        Ok(items)
    }

    /// The checks of constraint item `it` under condition `guard`: (expression, soft,
    /// scope) per item that is no implication or `if` (a soft item stays soft under one).
    fn checks(it: &CItem, guard: Option<Expr>, sid: usize, out: &mut Vec<(Expr, bool, usize)>) {
        let and = |g: &Option<Expr>, c: Expr| Some(match g {
            Some(g) => bin(BinOp::LAnd, g.clone(), c),
            None => c,
        });
        match it {
            CItem::Implies(g, v) => v.iter().for_each(|x| Self::checks(x, and(&guard, g.clone()), sid, out)),
            CItem::If(g, a, b) => {
                a.iter().for_each(|x| Self::checks(x, and(&guard, g.clone()), sid, out));
                let ng: Expr = ExprKind::Unary(UnOp::LNot, Box::new(g.clone())).into();
                b.iter().for_each(|x| Self::checks(x, and(&guard, ng.clone()), sid, out));
            }
            _ => {
                let soft = matches!(it, CItem::Expr { soft: true, .. } | CItem::Inside { soft: true, .. } | CItem::Dist { soft: true, .. });
                let e = Self::item_expr(it);
                let e = match guard {
                    Some(g) => bin(BinOp::LOr, ExprKind::Unary(UnOp::LNot, Box::new(g)).into(), e),
                    None => e,
                };
                out.push((e, soft, sid));
            }
        }
    }

    /// Call `f` on constraint item `it` and on each item nested in it.
    fn visit(it: &CItem, f: &mut dyn FnMut(&CItem)) {
        f(it);
        match it {
            CItem::Implies(_, v) | CItem::Foreach { items: v, .. } => v.iter().for_each(|x| Self::visit(x, f)),
            CItem::If(_, a, b) => a.iter().chain(b).for_each(|x| Self::visit(x, f)),
            _ => {}
        }
    }

    /// A constraint item as a boolean expression.
    fn item_expr(it: &CItem) -> Expr {
        let all = |v: &[CItem]| v.iter().map(Self::item_expr).reduce(|a, b| bin(BinOp::LAnd, a, b)).unwrap_or(num(1));
        let in_range = |e: &Expr, a: &Expr, b: &Option<Expr>| match b {
            None => bin(BinOp::Eq, e.clone(), a.clone()),
            // (either order)
            Some(b) => bin(
                BinOp::LOr,
                bin(BinOp::LAnd, bin(BinOp::Ge, e.clone(), a.clone()), bin(BinOp::Le, e.clone(), b.clone())),
                bin(BinOp::LAnd, bin(BinOp::Ge, e.clone(), b.clone()), bin(BinOp::Le, e.clone(), a.clone())),
            ),
        };
        match it {
            CItem::Expr { e, .. } => e.clone(),
            CItem::Inside { e, set, .. } => set.iter().map(|(a, b)| in_range(e, a, b)).reduce(|a, b| bin(BinOp::LOr, a, b)).unwrap_or(num(0)),
            // (an item of weight 0 is no value of the variable)
            CItem::Dist { e, items, .. } => items
                .iter()
                .map(|d| bin(BinOp::LAnd, bin(BinOp::Ne, d.weight.clone(), num(0)), in_range(e, &d.lo, &d.hi)))
                .reduce(|a, b| bin(BinOp::LOr, a, b))
                .unwrap_or(num(0)),
            CItem::Implies(g, v) => bin(BinOp::LOr, ExprKind::Unary(UnOp::LNot, Box::new(g.clone())).into(), all(v)),
            CItem::If(g, a, b) => ExprKind::Cond(Box::new(g.clone()), Box::new(all(a)), Box::new(all(b))).into(),
            CItem::Unique(v) => {
                let mut acc = num(1);
                for i in 0..v.len() {
                    for j in i + 1..v.len() {
                        acc = bin(BinOp::LAnd, acc, bin(BinOp::Ne, v[i].clone(), v[j].clone()));
                    }
                }
                acc
            }
            // (unrolled before)
            CItem::Foreach { .. } | CItem::SolveBefore | CItem::DisableSoft(_) => num(1),
        }
    }
}

impl<'a> Compiler<'a> {
    /// `x.rand_mode(on)`, `x.rand_mode()`, `c.constraint_mode(on)`, `c.constraint_mode()`
    /// of a member, `obj.rand_mode(on)` and `obj.constraint_mode(on)` of a whole object (IEEE
    /// 1800-2017 18.8, 18.9): the result of a query (int), None if `m` is neither method.
    pub(crate) fn mode_method(&mut self, obj: &Expr, m: &str, args: &[Expr], sid: usize) -> R<Option<(Option<u32>, u32, bool)>> {
        let (prefix, what) = match m {
            "rand_mode" => (RAND_MODE, "random variable"),
            "constraint_mode" => (CONSTRAINT_MODE, "constraint"),
            _ => return Ok(None),
        };
        let args: &[Expr] = if let [Expr { kind: ExprKind::EmptyArg, .. }] = args { &[] } else { args };
        if args.len() > 1 {
            return self.err(format!("too many arguments to '{m}()'"));
        }
        // a member through a handle, or one of `this` by its name (a property of `this` by
        // its name: `this.p`)
        let this = || Expr::from(ExprKind::Ident("this".into()));
        let own;
        let obj = match (&obj.kind, self.class_of_scope(sid)) {
            (ExprKind::Ident(n), Some(c)) if self.lookup(n, sid).is_none() && self.classes.list[c as usize].props.iter().any(|p| p.name == *n) => {
                own = Expr::from(ExprKind::Member(Box::new(this()), n.clone()));
                &own
            }
            _ => obj,
        };
        let member = match &obj.kind {
            ExprKind::Member(b, n) => Some(((**b).clone(), n.clone())),
            ExprKind::Hier(p) if p.len() >= 2 => {
                let b = if p.len() == 2 { ExprKind::Ident(p[0].clone()) } else { ExprKind::Hier(p[..p.len() - 1].to_vec()) };
                Some((b.into(), p[p.len() - 1].clone()))
            }
            ExprKind::Ident(n) if self.class_of_scope(sid).is_some() && self.lookup(n, sid).is_none() => Some((this(), n.clone())),
            ExprKind::Index(a, _) if m == "rand_mode" && matches!(a.kind, ExprKind::Member(..) | ExprKind::Ident(_) | ExprKind::Hier(_)) => {
                return self.err("rand_mode() of an element of a rand array is not supported");
            }
            _ => None,
        };
        // the member's mode bit: a hidden property, or a variable of the class's scope for a
        // static one (else: the whole object, if `obj` is a handle)
        let mut target = None;
        let mut missing = None;
        if let Some((base, n)) = member {
            if let Ok(Some(c)) = self.handle_class(&base, sid) {
                let flag = format!("{prefix}{n}");
                if self.classes.list[c as usize].props.iter().any(|p| p.name == flag) {
                    target = Some((Expr::from(ExprKind::Member(Box::new(base), flag)), sid));
                } else {
                    let found = self.class_chain(c).into_iter().rev().map(|cc| self.classes.list[cc as usize].scope).find(|&cs| self.scopes[cs].syms.contains_key(&flag));
                    match found {
                        Some(cs) => target = Some((Expr::from(ExprKind::Ident(flag)), cs)),
                        None => missing = Some(format!("'{n}' is not a {what} of class '{}'", self.classes.list[c as usize].name)),
                    }
                }
            }
        }
        let Some((target, tsid)) = target else {
            // the whole object: the modes of all random variables or constraints of its class
            let c = match self.handle_class(obj, sid) {
                Ok(Some(c)) => c,
                _ if missing.is_some() => return self.err(missing.unwrap()),
                r => {
                    r?;
                    return Ok(None);
                }
            };
            let [v] = args else {
                return self.err(format!("'{m}()' of a whole object needs the new mode (a member's mode is read)"));
            };
            let on = self.mode_value(v, sid)?;
            let h = self.handle_value(obj, sid)?;
            let cls = self.tmp(32);
            self.emit(Instr::Obj { op: ObjOp::Class, d: cls, a: h, b: NONE, off: 0, w: 0 });
            let classes: Vec<u32> = (0..self.classes.list.len() as u32).filter(|&d| d == c || self.derives(d, c)).collect();
            let mut ends = Vec::new();
            for d in classes {
                let k = self.const_slot(&Const::from_i64(d as i64, 32, false));
                let is = self.tmp(1);
                self.emit(Instr::Cmp { op: rt::CmpOp::Eq, d: is, a: cls, b: k, w: 32 });
                let skip = self.emit(Instr::Jz { c: is, w: 1, to: 0 });
                let offs: Vec<u32> = self.classes.list[d as usize].props.iter().filter(|p| p.name.starts_with(prefix)).map(|p| p.off).collect();
                for off in offs {
                    self.emit(Instr::Obj { op: ObjOp::Set, d: NONE, a: h, b: on, off, w: 1 });
                }
                for cc in self.class_chain(d) {
                    let cs = self.classes.list[cc as usize].scope;
                    let statics: Vec<String> = self.scopes[cs].syms.keys().filter(|k| k.starts_with(prefix)).cloned().collect();
                    for s in statics {
                        self.store_value(&crate::stmt::Lhs::Expr(&ExprKind::Ident(s).into(), cs), on, 1, rt::StoreMode::Blocking)?;
                    }
                }
                ends.push(self.emit(Instr::Jmp { to: 0 }));
                self.patch_all(vec![skip]);
            }
            self.patch_all(ends);
            return Ok(Some((None, 0, false)));
        };
        match args {
            [] => {
                let d = self.expr(&target, tsid, 32, true)?;
                Ok(Some((Some(d), 32, true)))
            }
            [v] => {
                let on = self.mode_value(v, sid)?;
                self.store_value(&crate::stmt::Lhs::Expr(&target, tsid), on, 1, rt::StoreMode::Blocking)?;
                Ok(Some((None, 0, false)))
            }
            _ => unreachable!(),
        }
    }

    /// The new mode `v` of `rand_mode(v)` / `constraint_mode(v)`: a 2-state bit.
    fn mode_value(&mut self, v: &Expr, sid: usize) -> R<u32> {
        let s = self.expr(v, sid, 1, false)?;
        let d = self.tmp(1);
        self.emit(Instr::Un { op: rt::UnOp::To2, d, s, w: 1 });
        Ok(d)
    }
}
