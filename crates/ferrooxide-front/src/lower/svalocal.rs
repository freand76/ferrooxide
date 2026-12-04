//! Local variables of named sequences and properties (IEEE 1800-2017 16.10), where every
//! read is a fixed number of clock ticks after the assignment it sees: the body is rewritten
//! (at each expansion, the delays may be formal arguments) so that a read is the assigned expression's value that many ticks back
//! (`$past(T'(e), n)`, or `T'(e)` at the tick of the assignment), and the assignments go.
//! Any other use (a read after a range or repetition, an assignment in a repeated part,
//! an assignment other than `v = e`) is reported as not supported.
//!
//! A subroutine call in a match item (16.11) runs where the sequence up to it matches: from
//! a hidden `cover sequence` of that part (the delays before it in the attempt), once per
//! attempt that gets there.

use super::Lower;
use crate::syntax::tree as t;
use crate::Result;
use std::collections::HashMap;

/// A local variable's last assignment: its value as written (cast to the variable's type)
/// and the tick of the attempt it is made at.
#[derive(Clone)]
struct Assigned {
    /// `T'(e)`
    value: t::Expr,
    /// the tick (from the attempt's first, 0)
    at: i64,
}

/// The state of the rewrite: the local variables and their types, their assignments so far.
struct Locals {
    /// the declared variables and their types
    types: HashMap<String, t::DataType>,
    /// the assignments that reach the part being rewritten
    assigned: HashMap<String, Assigned>,
    /// the parts before the one being rewritten, innermost last: `a ##n` (`##n` without a)
    before: Vec<(Option<t::Prop>, t::CycleRange)>,
    /// the part being rewritten matches from the attempt's start as `before` says (not in
    /// a consequent, a condition's branches, a negation)
    chain: bool,
    /// the clock of the sequence or property
    clock: Option<t::EventCtl>,
}

/// An unsized decimal constant.
fn num(v: i64, loc: t::Loc) -> t::Expr {
    t::Expr::new(t::ExprKind::Num(crate::lexer::Number { size: None, signed: true, base: 10, based: false, digits: v.to_string(), fill: false }), loc)
}

/// The location of a property.
fn loc_of(p: &t::Prop) -> t::Loc {
    super::assert::prop_loc(p)
}

impl Locals {
    /// Whether `x` (an expression or property, by its debug form) names a local variable.
    fn mentions(&self, x: &impl std::fmt::Debug) -> bool {
        let s = format!("{x:?}");
        self.types.keys().any(|n| s.contains(&format!("Ident({n:?})")))
    }
}

impl Lower {
    /// The body of a named sequence or property with local variables `decls`, rewritten (see
    /// the module).
    pub(crate) fn sva_locals(&mut self, decls: &[t::Item], body: &t::Prop) -> Result<t::Prop> {
        let mut l = Locals { types: HashMap::new(), assigned: HashMap::new(), before: Vec::new(), chain: true, clock: None };
        let mut inits = Vec::new();
        for it in decls {
            let t::Item::Var(v) = it else { return self.unsupported(super::item_loc(it), "this declaration in a sequence or property") };
            for d in &v.decls {
                if !d.dims.is_empty() {
                    return self.unsupported(d.loc, "an array local variable of a sequence or property");
                }
                l.types.insert(d.name.clone(), v.ty.clone());
                if let Some(e) = &d.init {
                    inits.push((d.name.clone(), e.clone()));
                }
            }
        }
        // (an initializer: assigned at the attempt's first tick, IEEE 1800-2017 16.10)
        for (n, e) in inits {
            if l.mentions(&e) {
                return self.unsupported(e.loc, "a local variable initializer that reads a local variable");
            }
            let value = self.local_cast(&l, &n, e);
            l.assigned.insert(n, Assigned { value, at: 0 });
        }
        let (p, _) = self.local_prop(&mut l, body, Some(0))?;
        Ok(p)
    }

    /// `T'(e)` for local variable `n` of type T.
    fn local_cast(&self, l: &Locals, n: &str, e: t::Expr) -> t::Expr {
        let loc = e.loc;
        t::Expr::new(t::ExprKind::Cast(t::CastTarget::Type(Box::new(l.types[n].clone())), Box::new(e)), loc)
    }

    /// `p` starting at tick `start` (None: not a fixed one) with the reads of local variables
    /// replaced; the tick it ends at when that is fixed (a sequence of fixed length).
    fn local_prop(&mut self, l: &mut Locals, p: &t::Prop, start: Option<i64>) -> Result<(t::Prop, Option<i64>)> {
        let b = Box::new;
        Ok(match p {
            t::Prop::Expr(e) => {
                if let t::ExprKind::Prop(q) = &e.kind {
                    let (q, end) = self.local_prop(l, q, start)?;
                    return Ok((t::Prop::Expr(t::Expr::new(t::ExprKind::Prop(b(q)), e.loc)), end));
                }
                let boolean = !self.sva_is_instance(e)?;
                let e = self.local_reads(l, e, start)?;
                // (a boolean: one tick; an instance of a named sequence: a length not known here)
                (t::Prop::Expr(e), if boolean { start } else { None })
            }
            t::Prop::MatchItems(s, items) => {
                let (s, end) = self.local_prop(l, s, start)?;
                let mut calls = Vec::new();
                for it in items {
                    if matches!(it.kind, t::ExprKind::SysCall { .. } | t::ExprKind::Call { .. }) {
                        calls.push(self.local_reads(l, it, end)?);
                        continue;
                    }
                    let t::ExprKind::Assign(t::AssignOp::Eq, lhs, rhs) = &it.kind else {
                        return self.unsupported(it.loc, "a match item other than an assignment to a local variable or a subroutine call");
                    };
                    let t::ExprKind::Ident(n) = &lhs.kind else { return self.unsupported(it.loc, "a match item assigning to something that is not a local variable") };
                    if !l.types.contains_key(n) {
                        return self.err(it.loc, format!("'{n}' is not a local variable of the sequence or property"));
                    }
                    let Some(at) = end else {
                        return self.unsupported(it.loc, "a local variable assigned at the end of a sequence of variable length");
                    };
                    let rhs = self.local_reads(l, rhs, end)?;
                    let value = self.local_cast(l, n, rhs);
                    l.assigned.insert(n.clone(), Assigned { value, at });
                }
                if !calls.is_empty() {
                    self.match_calls(l, &s, calls)?;
                }
                (s, end)
            }
            t::Prop::Delay(lhs, range, rhs) => {
                let (lhs, end) = match lhs {
                    Some(a) => {
                        let (a, end) = self.local_prop(l, a, start)?;
                        (Some(b(a)), end)
                    }
                    // (`##n b`: n ticks after the attempt's first)
                    None => (None, start),
                };
                let n = match range {
                    t::CycleRange::One(e) => self.local_count(e),
                    t::CycleRange::Range(..) => None,
                };
                let next = end.zip(n).map(|(e, n)| e + n);
                l.before.push((lhs.as_deref().cloned(), range.clone()));
                let r = self.local_prop(l, rhs, next);
                l.before.pop();
                let (rhs, end) = r?;
                (t::Prop::Delay(lhs, range.clone(), b(rhs)), end)
            }
            t::Prop::Binary(op @ (t::PropOp::ImplOverlap | t::PropOp::ImplNext), a, c) => {
                let (a, end) = self.local_prop(l, a, start)?;
                let next = end.map(|e| e + i64::from(*op == t::PropOp::ImplNext));
                let c = self.local_off_chain(l, |me, l| me.local_prop(l, c, next))?.0;
                (t::Prop::Binary(*op, b(a), b(c)), None)
            }
            t::Prop::Not(a) => (t::Prop::Not(b(self.local_off_chain(l, |me, l| me.local_prop(l, a, start))?.0)), None),
            t::Prop::Strength(s, a) => {
                let (a, end) = self.local_prop(l, a, start)?;
                (t::Prop::Strength(*s, b(a)), end)
            }
            t::Prop::Clocked(ev, a) => {
                l.clock = Some(ev.clone());
                let (a, end) = self.local_prop(l, a, start)?;
                (t::Prop::Clocked(ev.clone(), b(a)), end)
            }
            t::Prop::If(c, x, y) => {
                let c = self.local_reads(l, c, start)?;
                let saved = l.assigned.clone();
                let (x, _) = self.local_off_chain(l, |me, l| me.local_prop(l, x, start))?;
                l.assigned = saved.clone();
                let y = match y {
                    Some(y) => Some(b(self.local_off_chain(l, |me, l| me.local_prop(l, y, start))?.0)),
                    None => None,
                };
                l.assigned = saved;
                (t::Prop::If(c, b(x), y), None)
            }
            // (others: only without local variables)
            other => {
                if l.mentions(other) {
                    return self.unsupported(loc_of(other), "a local variable used in this sequence or property operator");
                }
                (other.clone(), None)
            }
        })
    }

    /// `f` on a part that does not match from the attempt's start as `before` says.
    fn local_off_chain<X>(&mut self, l: &mut Locals, f: impl FnOnce(&mut Self, &mut Locals) -> Result<X>) -> Result<X> {
        let chain = std::mem::replace(&mut l.chain, false);
        let r = f(self, l);
        l.chain = chain;
        r
    }

    /// Subroutine calls of a match item after sequence `s` (rewritten): a hidden `cover
    /// sequence` of the attempt's sequence up to the end of `s` runs them at each match.
    fn match_calls(&mut self, l: &Locals, s: &t::Prop, calls: Vec<t::Expr>) -> Result<()> {
        let loc = calls[0].loc;
        if !l.chain {
            return self.unsupported(loc, "a subroutine call in a match item of a consequent, a negation or a condition's branch");
        }
        // (`sva_is_seq` expanding a property to look at it: nothing to add)
        if self.sva.probing > 0 {
            return Ok(());
        }
        let mut seq = s.clone();
        for (lhs, range) in l.before.iter().rev() {
            seq = t::Prop::Delay(lhs.clone().map(Box::new), range.clone(), Box::new(seq));
        }
        if let Some(ev) = &l.clock {
            seq = t::Prop::Clocked(ev.clone(), Box::new(seq));
        }
        let stmts: Vec<t::Stmt> = calls.into_iter().map(|e| t::Stmt { loc: e.loc, kind: t::StmtKind::Expr(e), label: None }).collect();
        let pass = t::Stmt { kind: t::StmtKind::Block { fork: None, name: None, decls: vec![], stmts }, label: None, loc };
        let a = t::Assertion { label: None, kind: t::AssertKind::Cover, body: t::AssertBody::Sequence(seq), action: t::ActionBlock { pass: Some(pass), fail: None }, loc };
        if let Some(c) = self.conc_assert(&a)? {
            self.sva.seq_items.push(crate::ast::Item::Assert(Box::new(c)));
        }
        Ok(())
    }

    /// The value of delay count `e`: a decimal number, or a formal argument whose actual
    /// argument is one.
    fn local_count(&self, e: &t::Expr) -> Option<i64> {
        let e = match &e.kind {
            t::ExprKind::Ident(n) => self.sva_actual(n).unwrap_or_else(|| e.clone()),
            _ => e.clone(),
        };
        match &e.kind {
            t::ExprKind::Num(x) if !x.based || x.base == 10 => x.digits.replace('_', "").parse::<i64>().ok(),
            _ => None,
        }
    }

    /// `e` at tick `at` with each read of a local variable replaced by the value it was
    /// assigned, as many ticks back.
    fn local_reads(&mut self, l: &Locals, e: &t::Expr, at: Option<i64>) -> Result<t::Expr> {
        if !l.mentions(e) {
            return Ok(e.clone());
        }
        let Some(at) = at else {
            return self.unsupported(e.loc, "a local variable read after a delay or repetition of variable length");
        };
        let out = match Self::replace_locals(l, e, at) {
            Ok(x) => x,
            Err((msg, loc)) => return self.err(loc, msg),
        };
        if l.mentions(&out) {
            return self.unsupported(e.loc, "a local variable read in this expression");
        }
        Ok(out)
    }

    /// `e` with reads of local variables replaced (see `local_reads`); for a variable not
    /// assigned yet, an error message and its location.
    fn replace_locals(l: &Locals, e: &t::Expr, at: i64) -> std::result::Result<t::Expr, (String, t::Loc)> {
        let r = |x: &t::Expr| Self::replace_locals(l, x, at).map(Box::new);
        let args = |v: &[t::Arg]| -> std::result::Result<Vec<t::Arg>, (String, t::Loc)> {
            v.iter()
                .map(|a| {
                    Ok(match a {
                        t::Arg::Pos(Some(x)) => t::Arg::Pos(Some(Self::replace_locals(l, x, at)?)),
                        t::Arg::Named(n, Some(x)) => t::Arg::Named(n.clone(), Some(Self::replace_locals(l, x, at)?)),
                        other => other.clone(),
                    })
                })
                .collect()
        };
        let k = match &e.kind {
            t::ExprKind::Ident(n) if l.types.contains_key(n) => {
                let Some(a) = l.assigned.get(n) else {
                    return Err((format!("local variable '{n}' is read before it is assigned"), e.loc));
                };
                if a.at == at {
                    return Ok(a.value.clone());
                }
                let past = t::ExprKind::SysCall { name: "$past".into(), args: vec![t::Arg::Pos(Some(a.value.clone())), t::Arg::Pos(Some(num(at - a.at, e.loc)))], parens: true };
                return Ok(t::Expr::new(past, e.loc));
            }
            t::ExprKind::Unary(op, a) => t::ExprKind::Unary(*op, r(a)?),
            t::ExprKind::Binary(op, a, c) => t::ExprKind::Binary(*op, r(a)?, r(c)?),
            t::ExprKind::Cond(a, c, d) => t::ExprKind::Cond(r(a)?, r(c)?, r(d)?),
            t::ExprKind::Index(a, i) => t::ExprKind::Index(r(a)?, r(i)?),
            t::ExprKind::Range(a, k, x, y) => t::ExprKind::Range(r(a)?, *k, r(x)?, r(y)?),
            t::ExprKind::Member(a, m) => t::ExprKind::Member(r(a)?, m.clone()),
            t::ExprKind::Concat(v) => t::ExprKind::Concat(v.iter().map(|x| Self::replace_locals(l, x, at)).collect::<std::result::Result<_, _>>()?),
            t::ExprKind::SysCall { name, args: a, parens } => t::ExprKind::SysCall { name: name.clone(), args: args(a)?, parens: *parens },
            t::ExprKind::Call { func, args: a, parens, with_: None } => t::ExprKind::Call { func: func.clone(), args: args(a)?, parens: *parens, with_: None },
            t::ExprKind::Cast(c, a) => t::ExprKind::Cast(c.clone(), r(a)?),
            _ => return Ok(e.clone()),
        };
        Ok(t::Expr::new(k, e.loc))
    }
}
