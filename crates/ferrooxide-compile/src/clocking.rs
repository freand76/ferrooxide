//! Clocking blocks (IEEE 1800-2017 14), expanded into ordinary declarations, processes and
//! statements.
//!
//! A block `ck` is a scope of its own beside the event `ck` of its parent scope. It holds a
//! variable per input (`ck.x`, also of an inout) and the time step of the last clocking
//! event (`$t`, in ticks). A process waits for the clocking event, stores each input's
//! sampled value (`#1step`: the value in the Preponed region, `$sampled`; `#d`: a copy of the
//! signal delayed by d), records the time step and then triggers the event (14.13: the
//! sampled values are updated before the block's event). A synchronous drive `ck.y <= ##n v`
//! (14.16) drives `y` with a nonblocking assignment, after the output skew, at the clocking
//! event it names: at once when the block's event happened in this time step and n is 0,
//! else from a process forked to wait for that event. `##n` (14.11) waits for events of the
//! default clocking block the same way.

use crate::*;
use ferrooxide_front::ast::{ClockSkew, Clocking, Dir, IntKw, Join, ProcKind};

/// A clocking block's outputs and where its variables are (`Code::clockings`, by the
/// block's scope).
pub(crate) struct ClockingInfo {
    /// output (and inout) names -> the output skew
    pub(crate) outputs: HashMap<String, ClockSkew>,
}

/// The name of the variable holding the sampled value of input `n` in the block's scope (the
/// name `n` itself refers to it once the block is declared).
fn in_var(n: &str) -> String {
    format!("$in:{n}")
}

/// The name of the copy of input `n` delayed by its input skew.
fn delayed_var(n: &str) -> String {
    format!("$skew:{n}")
}

/// The name of the alias of the signal output `n` drives.
fn out_var(n: &str) -> String {
    format!("$out:{n}")
}

/// The variable holding the time step (ticks) of the block's last clocking event.
const TICK_VAR: &str = "$tick";

/// The block's event (also the name of the block in its parent scope).
const EVENT_VAR: &str = "$event";

/// The name of an unnamed default clocking block.
const UNNAMED: &str = "$clocking";

/// `name` as an expression: a hierarchical name from `prefix`.
fn hier(prefix: &[String], name: &str, line: Loc) -> Expr {
    let mut p = prefix.to_vec();
    p.push(name.to_string());
    Expr::new(ExprKind::Hier(p), line)
}

/// A 32-bit signed decimal number.
fn int(v: i64) -> Expr {
    crate::types::num(v)
}

/// `a op b`.
fn bin(op: BinOp, a: Expr, b: Expr) -> Expr {
    ExprKind::Binary(op, Box::new(a), Box::new(b)).into()
}

/// The current time step in ticks.
fn ticks() -> Expr {
    ExprKind::SysCall("$__ticks".into(), Vec::new()).into()
}

impl<'a> Compiler<'a> {
    /// Elaborate clocking block `c` of scope `sid`: its scope, variables and processes.
    pub(crate) fn clocking_block(&mut self, c: &'a Clocking, sid: usize) -> R<()> {
        self.line = c.line;
        let name = if c.name.is_empty() { UNNAMED.to_string() } else { c.name.clone() };
        if !c.name.is_empty() {
            self.scope_name_free(&name, &name, sid)?;
        }
        let path = format!("{}.{}", self.scopes[sid].name, name);
        let file = self.file.clone();
        let b = self.new_scope(path, Some(sid), file);
        self.scopes[sid].children.insert(name.clone(), b);
        // (its variables under names no signal expression can mean: the expressions are
        // typed in the block's scope)
        let line = c.line;
        let var = |ty: DataType, n: String| Item::Decl(Decl::var(ty, vec![Declarator { name: n, dims: vec![], heap: None, inner: vec![], init: None, line }], false, line));
        let mut items = vec![
            var(DataType::of(TypeKind::Event, line), EVENT_VAR.into()),
            var(DataType::of(TypeKind::Int(IntKw::Time), line), TICK_VAR.into()),
        ];
        let mut outputs = HashMap::new();
        for s in &c.signals {
            if matches!(s.dir, Dir::Input | Dir::Inout) {
                let ty = DataType::of(TypeKind::TypeOf(Box::new(s.signal.clone())), line);
                items.push(var(ty.clone(), in_var(&s.name)));
                if let ClockSkew::Delay(d) = &s.input {
                    if self.const_value(d, sid) == Some(0) {
                        self.line = s.line;
                        return self.unsupported("an input skew of #0 (sampled in the Observed region)");
                    }
                    items.push(var(ty, delayed_var(&s.name)));
                }
            }
            if matches!(s.dir, Dir::Output | Dir::Inout) {
                outputs.insert(s.name.clone(), s.output.clone());
            }
        }
        let items: &'a [Item] = Box::leak(items.into_boxed_slice());
        self.elab_items(items, b, false, &HashMap::new(), None)?;
        // the names of the block: its inputs; its event in the parent scope (`@(ck)`)
        for s in &c.signals {
            if matches!(s.dir, Dir::Input | Dir::Inout) {
                let v = self.scopes[b].syms[&in_var(&s.name)].clone();
                self.scopes[b].syms.insert(s.name.clone(), v);
            }
            if matches!(s.dir, Dir::Output | Dir::Inout) {
                // (an output drives a variable named by the signal expression)
                let target = match &s.signal.kind {
                    ExprKind::Ident(n) => self.lookup(n, sid),
                    ExprKind::Hier(p) => self.lookup_hier(p, sid),
                    _ => None,
                };
                let Some(t @ Sym::Sig(_)) = target else {
                    self.line = s.line;
                    return self.unsupported(&format!("clocking output '{}' of an expression other than a variable's name", s.name));
                };
                self.scopes[b].syms.insert(out_var(&s.name), t);
            }
        }
        let ev = self.scopes[b].syms[EVENT_VAR].clone();
        if !c.name.is_empty() {
            self.scopes[sid].syms.insert(name.clone(), ev);
        }
        if c.default && self.code.default_clocking.insert(sid, b).is_some() {
            return self.err("a scope has more than one default clocking block");
        }
        self.code.clockings.insert(b, ClockingInfo { outputs });
        // the sampling process
        let me = std::slice::from_ref(&name);
        let mut body = Vec::new();
        for s in &c.signals {
            if !matches!(s.dir, Dir::Input | Dir::Inout) {
                continue;
            }
            let value = match &s.input {
                ClockSkew::Step => ExprKind::SysCall("$sampled".into(), vec![s.signal.clone()]).into(),
                ClockSkew::Delay(_) => hier(me, &delayed_var(&s.name), line),
            };
            body.push(Stmt::Assign { lhs: hier(me, &in_var(&s.name), line), rhs: value, nonblocking: false, timing: None, line });
        }
        body.push(Stmt::Assign { lhs: hier(me, TICK_VAR, line), rhs: ticks(), nonblocking: false, timing: None, line });
        body.push(Stmt::Trigger { target: hier(me, EVENT_VAR, line), nonblocking: false, line });
        let block = Stmt::Block { name: None, decls: vec![], imports: vec![], params: vec![], typedefs: vec![], stmts: body, fork: None };
        let proc: &'a Stmt = Box::leak(Box::new(Stmt::Timed { timing: Timing::Event(c.event.clone()), body: Box::new(block), line }));
        self.code.jobs.push(Job::Proc { kind: ProcKind::Always, body: proc, scope: sid, line });
        // the delayed copies of inputs with a skew of #d: `copy <= #d x` from the start and
        // after every change
        for s in &c.signals {
            if let (Dir::Input | Dir::Inout, ClockSkew::Delay(d)) = (s.dir, &s.input) {
                let assign = Stmt::Assign { lhs: hier(me, &delayed_var(&s.name), line), rhs: s.signal.clone(), nonblocking: true, timing: Some(Timing::Delay(d.clone())), line };
                let ec = EventCtl::List(vec![(Edge::Any, s.signal.clone())]);
                let wait = Stmt::Timed { timing: Timing::Event(ec), body: Box::new(Stmt::Null), line };
                let body = Stmt::Block { name: None, decls: vec![], imports: vec![], params: vec![], typedefs: vec![], stmts: vec![assign, wait], fork: None };
                let proc: &'a Stmt = Box::leak(Box::new(body));
                self.code.jobs.push(Job::Proc { kind: ProcKind::Always, body: proc, scope: sid, line });
            }
        }
        Ok(())
    }

    /// The clocking block whose output `lhs` names: (the path of the block as written, the
    /// block's scope, the output's name).
    pub(crate) fn clocking_output(&self, lhs: &Expr, sid: usize) -> Option<(Vec<String>, usize, String)> {
        if self.code.clockings.is_empty() {
            return None;
        }
        let path: Vec<String> = match &lhs.kind {
            ExprKind::Hier(p) => p.clone(),
            ExprKind::Member(b, m) => match &b.kind {
                ExprKind::Ident(n) => vec![n.clone(), m.clone()],
                ExprKind::Hier(p) => p.iter().cloned().chain([m.clone()]).collect(),
                _ => return None,
            },
            _ => return None,
        };
        let (n, prefix) = path.split_last()?;
        let b = self.hier_scope(prefix, sid)?;
        let info = self.code.clockings.get(&b)?;
        info.outputs.contains_key(n).then(|| (prefix.to_vec(), b, n.clone()))
    }

    /// The number of clocking events to wait for `##n` of block `blk` (its path): n when the
    /// block's event happened in this time step, else at least 1 (IEEE 1800-2017 14.11).
    fn cycle_count(blk: &[String], n: &Expr, line: Loc) -> Expr {
        let now = bin(BinOp::CaseEq, hier(blk, TICK_VAR, line), ticks());
        let at_least_1 = ExprKind::Cond(Box::new(bin(BinOp::Eq, n.clone(), int(0))), Box::new(int(1)), Box::new(n.clone())).into();
        ExprKind::Cond(Box::new(now), Box::new(n.clone()), Box::new(at_least_1)).into()
    }

    /// `repeat (count) @(blk);`
    fn cycle_wait(blk: &[String], count: Expr, line: Loc) -> Stmt {
        let ec = EventCtl::List(vec![(Edge::Any, hier(blk, EVENT_VAR, line))]);
        let wait = Stmt::Timed { timing: Timing::Event(ec), body: Box::new(Stmt::Null), line };
        Stmt::Repeat { count, body: Box::new(wait), line }
    }

    /// A synchronous drive `blk.y <= [##n] v` (IEEE 1800-2017 14.16) as statements of scope
    /// `sid`.
    pub(crate) fn clocking_drive(&mut self, lhs: &Expr, rhs: &Expr, nonblocking: bool, timing: Option<&Timing>, sid: usize) -> R<Option<Stmt>> {
        let Some((blk, b, n)) = self.clocking_output(lhs, sid) else { return Ok(None) };
        if !nonblocking {
            return self.err(format!("clocking output '{n}' is driven with `<=` only"));
        }
        let cycles = match timing {
            None => int(0),
            Some(Timing::Cycle(c)) => c.clone(),
            Some(_) => return self.err("a synchronous drive takes a cycle delay (`##n`), no other timing control"),
        };
        let line = self.line;
        let target = hier(&blk, &out_var(&n), line);
        let skew = match &self.code.clockings[&b].outputs[&n] {
            ClockSkew::Step => return self.err("an output skew of 1step"),
            ClockSkew::Delay(d) if self.const_value(d, sid) == Some(0) => None,
            ClockSkew::Delay(d) => Some(Timing::Delay(d.clone())),
        };
        let drive = |v: Expr| Stmt::Assign { lhs: target.clone(), rhs: v, nonblocking: true, timing: skew.clone(), line };
        // later: the value now, the drive from a process waiting for the event
        let vty = DataType::of(TypeKind::TypeOf(Box::new(target.clone())), line);
        let decl = |ty: DataType, n: &str, init: Expr| Decl::var(ty, vec![Declarator { name: n.into(), dims: vec![], heap: None, inner: vec![], init: Some(init), line }], true, line);
        let int_ty = DataType::of(TypeKind::Int(IntKw::Int), line);
        let ident = |n: &str| Expr::new(ExprKind::Ident(n.into()), line);
        let later = Stmt::Block {
            name: None,
            decls: vec![decl(vty, "$value", rhs.clone()), decl(int_ty, "$cycles", Self::cycle_count(&blk, &cycles, line))],
            imports: vec![],
            params: vec![],
            typedefs: vec![],
            stmts: vec![Stmt::Block {
                name: None,
                decls: vec![],
                imports: vec![],
                params: vec![],
                typedefs: vec![],
                stmts: vec![Self::cycle_wait(&blk, ident("$cycles"), line), drive(ident("$value"))],
                fork: None,
            }],
            fork: Some(Join::None),
        };
        // at once: in the time step of the event, without a cycle delay
        let now = bin(BinOp::LAnd, bin(BinOp::CaseEq, hier(&blk, TICK_VAR, line), ticks()), bin(BinOp::Eq, cycles, int(0)));
        Ok(Some(Stmt::If { cond: now, then_s: Box::new(drive(rhs.clone())), else_s: Some(Box::new(later)), line }))
    }

    /// `##n body` (IEEE 1800-2017 14.11): the wait for the events of the default clocking
    /// block, then the body, as statements of scope `sid`.
    pub(crate) fn cycle_delay(&mut self, n: &Expr, body: &Stmt, sid: usize) -> R<Stmt> {
        let mut s = Some(sid);
        let blk = loop {
            let Some(x) = s else { return self.err("a cycle delay (`##n`) without a default clocking block") };
            if let Some(&b) = self.code.default_clocking.get(&x) {
                break self.scopes[b].name.rsplit('.').next().unwrap_or_default().to_string();
            }
            s = self.scopes[x].parent;
        };
        let line = self.line;
        let blk = [blk];
        let wait = Self::cycle_wait(&blk, Self::cycle_count(&blk, n, line), line);
        Ok(Stmt::Block { name: None, decls: vec![], imports: vec![], params: vec![], typedefs: vec![], stmts: vec![wait, body.clone()], fork: None })
    }
}
