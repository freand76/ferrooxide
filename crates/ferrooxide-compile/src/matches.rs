//! Pattern matching (IEEE 1800-2017 12.6): `case ... matches`, `if (e matches p &&& g)` and
//! `e matches p ? a : b`. A pattern becomes tests of the tags (`TagIs`) and of the values it
//! names, run outermost first, from the type of the value matched; its pattern variables
//! become variables of a block around the code that sees them (`type()` of the part of the
//! value they take; in a conditional expression: the members they name).

use crate::types::{Packed, Type};
use crate::*;

/// One test of a pattern.
enum Test {
    /// the tag of the tagged union value is member `m`
    Tag(Expr, String),
    /// the value is a constant (compared as the case statement compares)
    Value(Expr, Expr),
}

/// A pattern variable: its name and the part of the value it takes.
struct Bind {
    /// the variable
    name: String,
    /// the part of the matched value it takes
    sel: Expr,
}

/// `lhs = rhs;`
fn assign(lhs: Expr, rhs: Expr, line: Loc) -> Stmt {
    Stmt::Assign { lhs, rhs, nonblocking: false, timing: None, line }
}

/// A name expression.
fn ident(n: &str) -> Expr {
    ExprKind::Ident(n.to_string()).into()
}

/// A 1-bit constant.
fn bit(v: u64) -> Expr {
    ExprKind::Num(Number { size: Some(1), signed: false, base: 2, based: true, digits: v.to_string(), fill: false }).into()
}

/// `!e`
fn not(e: Expr) -> Expr {
    ExprKind::Unary(UnOp::LNot, Box::new(e)).into()
}

/// A block of declarations and statements.
fn block(decls: Vec<Decl>, stmts: Vec<Stmt>) -> Stmt {
    Stmt::Block { name: None, decls, imports: vec![], params: vec![], typedefs: vec![], stmts, fork: None }
}

/// An automatic variable `n` of type `type(of)`.
fn var_of(n: &str, of: Expr, line: Loc) -> Decl {
    let dt = DataType { kind: TypeKind::TypeOf(Box::new(of)), signed: None, packed: vec![], line };
    Decl::var(dt, vec![Declarator { name: n.to_string(), dims: vec![], heap: None, inner: vec![], init: None, line }], true, line)
}

/// An automatic `bit` variable `n`.
fn flag_var(n: &str, line: Loc) -> Decl {
    let dt = DataType::int(IntKw::Bit, None, vec![], line);
    Decl::var(dt, vec![Declarator { name: n.to_string(), dims: vec![], heap: None, inner: vec![], init: None, line }], true, line)
}

/// `inner` run when the tests pass, the tags tested before the members under them.
fn tested(tests: Vec<Test>, kind: CaseKind, inner: Stmt, line: Loc) -> Stmt {
    tests.into_iter().rev().fold(inner, |acc, t| match t {
        Test::Tag(e, m) => Stmt::If { cond: ExprKind::TagIs(Box::new(e), m).into(), then_s: Box::new(acc), else_s: None, line },
        Test::Value(e, v) => Stmt::Case { kind, expr: e, arms: vec![(vec![v], acc)], default: None, line },
    })
}

/// `e` with the pattern variables replaced by the members they name; a member chain of one
/// (`v.m`, also written as a hierarchical name) is read as a whole without tag checks.
fn substitute(e: &mut Expr, binds: &[Bind]) {
    // the pattern variable a member chain starts with, and the members after it
    fn chain<'e>(e: &'e Expr, ms: &mut Vec<&'e str>) -> Option<&'e str> {
        match &e.kind {
            ExprKind::Ident(n) => Some(n),
            ExprKind::Hier(p) => {
                ms.extend(p[1..].iter().rev().map(String::as_str));
                Some(&p[0])
            }
            ExprKind::Member(a, m) => {
                ms.push(m);
                chain(a, ms)
            }
            _ => None,
        }
    }
    let mut ms = Vec::new();
    if let Some(b) = chain(e, &mut ms).and_then(|n| binds.iter().find(|b| b.name == n)) {
        let mut x = b.sel.clone();
        for m in ms.iter().rev() {
            x = ExprKind::Member(Box::new(x), m.to_string()).into();
        }
        *e = ExprKind::Unchecked(Box::new(x)).into();
        return;
    }
    e.for_each_child_mut(&mut |c| substitute(c, binds));
}

impl<'a> Compiler<'a> {
    /// A fresh name for a variable of the pattern matching code.
    fn match_name(&mut self, what: &str) -> String {
        self.subr.auto_count += 1;
        format!("{what}${}", self.subr.auto_count)
    }

    /// The layout of the value `e` matches (None: an array).
    fn match_layout(&mut self, e: &Expr, sid: usize) -> R<Option<Packed>> {
        let e = match &e.kind {
            ExprKind::Unchecked(x) => &**x,
            _ => e,
        };
        let r = self.typeof_resolved(e, sid)?;
        Ok((r.unpacked.is_empty() && r.heap.is_empty() && matches!(r.ty, Type::Vec { .. })).then_some(r.packed))
    }

    /// The tests and variables of pattern `p` for value `sel` of layout `ty` (None: an
    /// array or a value without members).
    fn pattern_parts(&mut self, p: &MatchPattern, sel: Expr, ty: Option<&Packed>, tests: &mut Vec<Test>, binds: &mut Vec<Bind>) -> R<()> {
        let fields = ty.filter(|t| t.dims.is_empty()).and_then(|t| t.fields.clone());
        match p {
            MatchPattern::Var(n) => {
                if binds.iter().any(|b| b.name == *n) {
                    return self.err(format!("pattern variable '{n}' is declared twice in the pattern"));
                }
                binds.push(Bind { name: n.clone(), sel });
            }
            MatchPattern::Wild => {}
            MatchPattern::Expr(e) => tests.push(Test::Value(sel, e.clone())),
            MatchPattern::Tagged(m, inner) => {
                let Some(f) = fields.filter(|f| f.tagged) else {
                    return self.err(format!("pattern `tagged {m}` for a value that is not a tagged union"));
                };
                let Some((_, mt)) = f.fields.iter().find(|x| x.0 == *m) else {
                    return self.err(format!("the tagged union has no member '{m}'"));
                };
                tests.push(Test::Tag(sel.clone(), m.clone()));
                if let Some(q) = inner {
                    if mt.fields.as_ref().is_some_and(|x| x.fields.is_empty() && !x.union) {
                        return self.err(format!("'{m}' is a void member: `tagged {m}` takes no pattern"));
                    }
                    self.pattern_parts(q, ExprKind::Member(Box::new(sel), m.clone()).into(), Some(mt), tests, binds)?;
                }
            }
            MatchPattern::List(items) => {
                let Some(f) = fields.filter(|f| !f.union) else {
                    return match ty {
                        None => self.err("a pattern of an array is not supported"),
                        Some(_) => self.err("a structure pattern `'{...}` for a value that is not a struct"),
                    };
                };
                let named = items.iter().any(|i| i.0.is_some());
                if named && items.iter().any(|i| i.0.is_none()) {
                    return self.err("a structure pattern with both positional and named members");
                }
                if !named && items.len() != f.fields.len() {
                    return self.err(format!("the structure pattern has {} members for a struct of {}", items.len(), f.fields.len()));
                }
                for (k, (n, q)) in items.iter().enumerate() {
                    let (name, mt) = match n {
                        None => f.fields[k].clone(),
                        Some(n) => match f.fields.iter().find(|x| x.0 == *n) {
                            Some(x) => x.clone(),
                            None => return self.err(format!("the struct has no member '{n}'")),
                        },
                    };
                    self.pattern_parts(q, ExprKind::Member(Box::new(sel.clone()), name).into(), Some(&mt), tests, binds)?;
                }
            }
        }
        Ok(())
    }

    /// The pattern variables declared and set, then `rest`, in a block.
    fn with_binds(binds: Vec<Bind>, rest: Stmt, line: Loc) -> Stmt {
        let mut decls = Vec::new();
        let mut stmts = Vec::new();
        for b in binds {
            decls.push(var_of(&b.name, b.sel.clone(), line));
            stmts.push(assign(ident(&b.name), b.sel, line));
        }
        stmts.push(rest);
        block(decls, stmts)
    }

    /// The parts of an `if` condition from `parts` on: each `e matches p` tests `e` (copied
    /// into a variable) against `p`, each other part is a condition; when all hold, `flag` is
    /// set and `then` runs.
    fn if_chain(&mut self, parts: &[CondPart], then: &Stmt, flag: &str, line: Loc, sid: usize) -> R<Stmt> {
        let Some((first, rest)) = parts.split_first() else {
            return Ok(block(vec![], vec![assign(ident(flag), bit(1), line), then.clone()]));
        };
        let (e, p) = match first {
            CondPart::Expr(c) => {
                let inner = self.if_chain(rest, then, flag, line, sid)?;
                return Ok(Stmt::If { cond: c.clone(), then_s: Box::new(inner), else_s: None, line });
            }
            CondPart::Matches(e, p) => (e, p),
        };
        let ty = self.match_layout(e, sid)?;
        let tmp = self.match_name("matches");
        let (mut tests, mut binds) = (Vec::new(), Vec::new());
        self.pattern_parts(p, ident(&tmp), ty.as_ref(), &mut tests, &mut binds)?;
        let inner = self.if_chain(rest, then, flag, line, sid)?;
        let inner = tested(tests, CaseKind::Case, Self::with_binds(binds, inner, line), line);
        Ok(block(vec![var_of(&tmp, e.clone(), line)], vec![assign(ident(&tmp), e.clone(), line), inner]))
    }

    /// `if (cond) then else` with patterns in `cond`, as plain statements.
    pub(crate) fn if_matches(&mut self, cond: &[CondPart], then: &Stmt, else_: Option<&Stmt>, line: Loc, sid: usize) -> R<Stmt> {
        let flag = self.match_name("matched");
        let chain = self.if_chain(cond, then, &flag, line, sid)?;
        let mut stmts = vec![assign(ident(&flag), bit(0), line), chain];
        if let Some(e) = else_ {
            stmts.push(Stmt::If { cond: not(ident(&flag)), then_s: Box::new(e.clone()), else_s: None, line });
        }
        Ok(block(vec![flag_var(&flag, line)], stmts))
    }

    /// `case (e) matches` as plain statements: the first item whose pattern matches and
    /// whose guard holds runs, else the default item.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn case_matches(&mut self, kind: CaseKind, unique: bool, e: &Expr, items: &[MatchItem], default: Option<&Stmt>, line: Loc, sid: usize) -> R<Stmt> {
        let ty = self.match_layout(e, sid)?;
        let (tmp, flag) = (self.match_name("matches"), self.match_name("matched"));
        let decls = vec![var_of(&tmp, e.clone(), line), flag_var(&flag, line)];
        let mut stmts = vec![assign(ident(&tmp), e.clone(), line), assign(ident(&flag), bit(0), line)];
        for it in items {
            self.line = it.line;
            let (mut tests, mut binds) = (Vec::new(), Vec::new());
            self.pattern_parts(&it.pattern, ident(&tmp), ty.as_ref(), &mut tests, &mut binds)?;
            let hit = block(vec![], vec![assign(ident(&flag), bit(1), it.line), it.body.clone()]);
            let hit = match &it.guard {
                Some(g) => Stmt::If { cond: g.clone(), then_s: Box::new(hit), else_s: None, line: it.line },
                None => hit,
            };
            let arm = tested(tests, kind, Self::with_binds(binds, hit, it.line), it.line);
            stmts.push(Stmt::If { cond: not(ident(&flag)), then_s: Box::new(arm), else_s: None, line: it.line });
        }
        // a value no item matches is reported at run time (not for unique0)
        let unhandled = Stmt::SysTask { name: "$__unhandled_case".into(), args: Vec::new(), line };
        let default = match default {
            Some(d) => Some(d.clone()),
            None if unique => Some(unhandled),
            None => None,
        };
        if let Some(d) = default {
            stmts.push(Stmt::If { cond: not(ident(&flag)), then_s: Box::new(d), else_s: None, line });
        }
        Ok(block(decls, stmts))
    }

    /// `cond ? a : b` with patterns in `cond`, as a plain conditional: the tests as one
    /// condition (`===` for the values), the pattern variables in `a` replaced by the members
    /// they name.
    pub(crate) fn cond_matches(&mut self, cond: &[CondPart], a: &Expr, b: &Expr, sid: usize) -> R<Expr> {
        let mut conds: Vec<Expr> = Vec::new();
        let mut binds = Vec::new();
        for part in cond {
            let (e, p) = match part {
                CondPart::Expr(c) => {
                    let mut c = c.clone();
                    substitute(&mut c, &binds);
                    conds.push(c);
                    continue;
                }
                CondPart::Matches(e, p) => (e, p),
            };
            let mut v = e.clone();
            substitute(&mut v, &binds);
            let ty = self.match_layout(&v, sid)?;
            let mut tests = Vec::new();
            self.pattern_parts(p, v, ty.as_ref(), &mut tests, &mut binds)?;
            for t in tests {
                conds.push(match t {
                    Test::Tag(e, m) => ExprKind::TagIs(Box::new(e), m).into(),
                    Test::Value(e, v) => ExprKind::Binary(BinOp::CaseEq, Box::new(ExprKind::Unchecked(Box::new(e)).into()), Box::new(v)).into(),
                });
            }
        }
        let cond = conds.into_iter().reduce(|x, y| ExprKind::Binary(BinOp::LAnd, Box::new(x), Box::new(y)).into()).unwrap_or_else(|| bit(1));
        let mut a = a.clone();
        substitute(&mut a, &binds);
        Ok(ExprKind::Cond(Box::new(cond), Box::new(a), Box::new(b.clone())).into())
    }
}
