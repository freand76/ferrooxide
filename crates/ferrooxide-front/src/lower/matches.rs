//! Pattern matching (IEEE 1800-2017 12.6): `case ... matches`, `if (e matches p &&& g)` and
//! `e matches p ? a : b` become `Stmt::CaseMatches`, `Stmt::IfMatches` and
//! `ExprKind::CondMatches` with their patterns as written; the compiler makes the tests from
//! the type of the value matched. The pattern variables are names of the code that sees them.

use super::Lower;
use crate::ast::*;
use crate::syntax::kw::Kw;
use crate::syntax::tree as t;
use crate::Result;

/// The parts of a condition `a &&& b &&& ...`, left to right.
fn cond_parts(e: &t::Expr) -> Vec<&t::Expr> {
    match &e.kind {
        t::ExprKind::TripleAnd(a, b) => {
            let mut v = cond_parts(a);
            v.extend(cond_parts(b));
            v
        }
        _ => vec![e],
    }
}

impl Lower {
    /// Pattern `p` as written, its pattern variables named as the code that sees them names
    /// them.
    fn match_pattern(&mut self, p: &t::Pattern, loc: t::Loc) -> Result<MatchPattern> {
        Ok(match p {
            t::Pattern::Var(n) => MatchPattern::Var(self.name(n, loc)),
            t::Pattern::Wild => MatchPattern::Wild,
            t::Pattern::Expr(e) => MatchPattern::Expr(self.expr(e)?),
            t::Pattern::Tagged(m, inner) => MatchPattern::Tagged(m.clone(), match inner {
                Some(q) => Some(Box::new(self.match_pattern(q, loc)?)),
                None => None,
            }),
            t::Pattern::List(items) => {
                let mut v = Vec::new();
                for (n, q) in items {
                    v.push((n.clone(), self.match_pattern(q, loc)?));
                }
                MatchPattern::List(v)
            }
        })
    }

    /// The parts of a condition with patterns; `names` collects their pattern variables.
    fn cond(&mut self, cond: &t::Expr, names: &mut Vec<String>) -> Result<Vec<CondPart>> {
        let mut out = Vec::new();
        for part in cond_parts(cond) {
            let t::ExprKind::Matches(e, p) = &part.kind else {
                out.push(CondPart::Expr(self.with_locals(names, |l| l.expr(part))?));
                continue;
            };
            let e = self.with_locals(names, |l| l.expr(e))?;
            let p = self.match_pattern(p, part.loc)?;
            p.vars(names);
            out.push(CondPart::Matches(e, p));
        }
        Ok(out)
    }

    /// `f` with pattern variables `names` visible (as locals: not members of a class or
    /// names of a wildcard import).
    fn with_locals<T>(&mut self, names: &[String], f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let n = self.wild.locals.len();
        self.wild.locals.extend(names.iter().cloned());
        let r = f(self);
        self.wild.locals.truncate(n);
        r
    }

    /// `if (cond) then else` with a pattern or `&&&` in `cond`.
    pub(crate) fn if_matches(&mut self, cond: &t::Expr, then: &t::Stmt, else_: Option<&t::Stmt>, loc: t::Loc) -> Result<Stmt> {
        let mut names = Vec::new();
        let cond = self.cond(cond, &mut names)?;
        let then_s = Box::new(self.with_locals(&names, |l| l.stmt(then))?);
        let else_s = match else_ {
            Some(e) => Some(Box::new(self.stmt(e)?)),
            None => None,
        };
        Ok(Stmt::IfMatches { cond, then_s, else_s, line: loc })
    }

    /// `case (e) matches` (`casez`, `casex`).
    pub(crate) fn case_matches(&mut self, kind: CaseKind, qual: Option<Kw>, e: &t::Expr, items: &[t::CaseItem], loc: t::Loc) -> Result<Stmt> {
        let expr = self.expr(e)?;
        let mut out = Vec::new();
        let mut default = None;
        for it in items {
            let Some(p) = &it.pattern else {
                default = Some(Box::new(self.stmt(&it.body)?));
                continue;
            };
            let pattern = self.match_pattern(p, it.loc)?;
            let mut names = Vec::new();
            pattern.vars(&mut names);
            let guard = match &it.guard {
                Some(g) => {
                    let g = cond_parts(g);
                    if g.iter().any(|x| matches!(x.kind, t::ExprKind::Matches(..))) {
                        return self.unsupported(it.loc, "a pattern in the guard of a case item");
                    }
                    let mut cond = self.with_locals(&names, |l| l.expr(g[0]))?;
                    for x in &g[1..] {
                        let y = self.with_locals(&names, |l| l.expr(x))?;
                        cond = ExprKind::Binary(BinOp::LAnd, Box::new(cond), Box::new(y)).into();
                    }
                    Some(cond)
                }
                None => None,
            };
            let body = self.with_locals(&names, |l| l.stmt(&it.body))?;
            out.push(MatchItem { pattern, guard, body, line: it.loc });
        }
        // (a value no item matches is reported at run time: not for unique0)
        let unique = matches!(qual, Some(Kw::Unique | Kw::Priority));
        Ok(Stmt::CaseMatches { kind, unique, expr, items: out, default, line: loc })
    }

    /// `cond ? a : b` with a pattern or `&&&` in `cond`.
    pub(crate) fn cond_matches(&mut self, cond: &t::Expr, a: &t::Expr, b: &t::Expr, _loc: t::Loc) -> Result<Expr> {
        for part in cond_parts(cond) {
            if let t::ExprKind::Matches(e, _) = &part.kind {
                if super::stmt::syn_side_effects(e) {
                    return self.unsupported(e.loc, "pattern matching of an expression with side effects in a conditional expression");
                }
            }
        }
        let mut names = Vec::new();
        let parts = self.cond(cond, &mut names)?;
        let a = self.with_locals(&names, |l| l.expr(a))?;
        let b = self.expr(b)?;
        Ok(ExprKind::CondMatches(parts, Box::new(a), Box::new(b)).into())
    }
}
