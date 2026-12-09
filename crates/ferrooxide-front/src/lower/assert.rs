//! Concurrent assertions (IEEE 1800-2017 16): the properties and sequences of the syntax tree
//! as those of the AST. Named sequences and properties are expanded where they are used,
//! their formal arguments standing for the actual ones (lowered where the instance is); the
//! clock and `disable iff` come from the property or from the module's default clocking and
//! `default disable iff`.

use super::Lower;
use crate::ast::*;
use crate::syntax::tree as t;
use crate::Result;
use std::collections::HashMap;
use std::rc::Rc;

/// A named sequence or property.
pub(crate) struct SvaDecl {
    /// its formal arguments
    ports: Vec<t::TfPort>,
    /// its body
    body: t::Prop,
    /// a property (else a sequence)
    property: bool,
    /// the declarations of its local variables (hidden variables at each expansion)
    locals: Vec<t::Item>,
    /// where it is declared
    loc: t::Loc,
}

/// The declarations of the assertion context that a checker's body may change.
pub(crate) struct SvaScope {
    /// named sequences and properties
    decls: HashMap<String, Rc<SvaDecl>>,
    /// clocking blocks by name
    clockings: HashMap<String, t::EventCtl>,
    /// the clock of `default clocking`
    default_clock: Option<t::EventCtl>,
    /// the clocking block `default clocking name;` names
    default_name: Option<String>,
    /// the condition of `default disable iff`
    default_disable: Option<t::Expr>,
    /// `let` declarations
    lets: HashMap<String, Rc<t::LetDecl>>,
}

/// The assertion context of a module.
#[derive(Default)]
pub(crate) struct Sva {
    /// the named sequences and properties of the module
    decls: HashMap<String, Rc<SvaDecl>>,
    /// clocking blocks by name, for `default clocking name;`
    clockings: HashMap<String, t::EventCtl>,
    /// the clock of `default clocking`
    default_clock: Option<t::EventCtl>,
    /// the clocking block `default clocking name;` names
    default_name: Option<String>,
    /// the event of the module's global clocking block (IEEE 1800-2017 14.14)
    pub(crate) global_clock: Option<t::EventCtl>,
    /// a global clocking sampled value function was lowered (`$past_gclk`, ...)
    pub(crate) gclk_used: bool,
    /// the condition of `default disable iff`
    default_disable: Option<t::Expr>,
    /// the named sequences and properties being expanded, innermost last: their formal
    /// arguments and the actual ones
    pub(crate) env: Vec<HashMap<String, t::Expr>>,
    /// the frames of `env` that bind the formal arguments of checker instances being
    /// expanded: visible also from the frames above them (the checker's own named sequences,
    /// properties and lets)
    pub(crate) checker_frames: Vec<usize>,
    /// the frames `sva_caller` keeps: those below the one `sva_actual` found its name in
    caller: std::cell::Cell<usize>,
    /// `let` declarations
    pub(crate) lets: HashMap<String, Rc<t::LetDecl>>,
    /// the items that event controls on sequences need (`seq_event`), for the module's
    /// items after the item being lowered
    pub(crate) seq_items: Vec<Item>,
    /// the number of event controls on sequences in the module
    seq_count: usize,
    /// the clock of the procedure being lowered, for its assertions (IEEE 1800-2017
    /// 16.14.6)
    pub(crate) proc_clock: Option<t::EventCtl>,
    /// expanding named properties only to look at them (`sva_is_seq`)
    pub(crate) probing: u32,
    /// the clock of the assertion being lowered (`dump::event_ctl`): a named sequence or
    /// property inside it may have the same one
    clock_key: Option<String>,
    /// lowering a concurrent assertion (depth)
    in_assert: u32,
    /// the hidden variables of the local variables of the assertion being lowered
    local_names: Vec<String>,
    /// the types of the local variables' hidden variables, by name
    local_types: HashMap<String, Rc<DataType>>,
    /// the number of local variables made (for their names)
    local_count: usize,
    /// the number of procedural assertions lowered (`proc_flush`)
    pub(crate) proc_asserts: usize,
}

/// A concurrent assertion's clock and `disable iff`, as found while lowering its property.
#[derive(Default)]
struct Head {
    /// the clocking event
    clock: Option<EventCtl>,
    /// the `disable iff` condition
    disable: Option<Expr>,
}

/// Initial values of local variables: (hidden variable, value).
type Inits = Vec<(String, Expr)>;

/// `p` after initializers `v` (if any).
fn prop_init(v: Inits, p: Property) -> Property {
    if v.is_empty() {
        p
    } else {
        Property::Init(v, Box::new(p))
    }
}

/// `Box::new`, for the property constructors.
fn boxed<X>(x: X) -> Box<X> {
    Box::new(x)
}

/// A use of a named sequence or property: its declaration and the actual arguments by
/// formal name.
type SvaUse = (Rc<SvaDecl>, HashMap<String, t::Expr>);

impl Lower {
    /// The module items that set the assertion context (named sequences and properties,
    /// clocking blocks, `default disable iff`), wherever they are in the module.
    pub(crate) fn sva_prescan(&mut self, items: &[&t::Item]) -> Result<()> {
        for it in items {
            self.sva_item(it)?;
        }
        Ok(())
    }

    /// An item of the assertion context; true if `it` is one.
    pub(crate) fn sva_item(&mut self, it: &t::Item) -> Result<bool> {
        match it {
            t::Item::Property(d) => {
                let decl = SvaDecl { ports: d.ports.clone(), body: d.prop.clone(), property: true, locals: d.decls.clone(), loc: d.loc };
                self.sva_decl(&d.name, decl);
            }
            t::Item::Sequence(d) => {
                let decl = SvaDecl { ports: d.ports.clone(), body: d.seq.clone(), property: false, locals: d.decls.clone(), loc: d.loc };
                self.sva_decl(&d.name, decl);
            }
            t::Item::Clocking(c) => {
                if c.items.iter().any(|i| matches!(i, t::ClockingItem::Item(_))) {
                    return self.unsupported(c.loc, "a property, sequence or let in a clocking block");
                }
                match c.kind {
                    Some(crate::syntax::kw::Kw::Global) => self.sva.global_clock = Some(c.event.clone()),
                    Some(_) => self.sva.default_clock = Some(c.event.clone()),
                    None => {}
                }
                if let Some(n) = &c.name {
                    self.sva.clockings.insert(n.clone(), c.event.clone());
                }
            }
            t::Item::ClockingRef { global: true, loc, .. } => return self.unsupported(*loc, "a global clocking block"),
            t::Item::ClockingRef { global: false, name, loc } => match self.sva.clockings.get(name) {
                Some(ev) => {
                    self.sva.default_clock = Some(ev.clone());
                    self.sva.default_name = Some(name.clone());
                }
                None => return self.err(*loc, format!("unknown clocking block '{name}'")),
            },
            t::Item::DefaultDisable(e, _) => self.sva.default_disable = Some(e.clone()),
            t::Item::Let(d) => {
                self.sva.lets.insert(d.name.clone(), Rc::new((**d).clone()));
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// A clocking block with its default skews applied (None: a global clocking block, whose
    /// event only assertions use).
    pub(crate) fn clocking(&mut self, c: &t::ClockingDecl) -> Result<Option<Clocking>> {
        if matches!(c.kind, Some(crate::syntax::kw::Kw::Global)) {
            return Ok(None);
        }
        let skew = |l: &mut Self, s: &t::Skew| -> Result<Option<ClockSkew>> {
            if s.edge.is_some() {
                return l.unsupported(c.loc, "a clocking skew with an edge");
            }
            Ok(match &s.delay {
                None => None,
                Some(t::Expr { kind: t::ExprKind::Step, .. }) => Some(ClockSkew::Step),
                Some(d) => Some(ClockSkew::Delay(l.expr(d)?)),
            })
        };
        // (IEEE 1800-2017 14.3: inputs default to #1step, outputs to #0)
        let (mut din, mut dout) = (ClockSkew::Step, ClockSkew::Delay(ExprKind::Num(dec(0)).into()));
        for it in &c.items {
            if let t::ClockingItem::Default { input, output } = it {
                if let Some(s) = input.as_ref().map(|s| skew(self, s)).transpose()?.flatten() {
                    din = s;
                }
                if let Some(s) = output.as_ref().map(|s| skew(self, s)).transpose()?.flatten() {
                    dout = s;
                }
            }
        }
        let mut signals = Vec::new();
        for it in &c.items {
            let t::ClockingItem::Signals { dir, input, output, names } = it else { continue };
            let dir = match dir {
                // (`input #a output #b x`: an inout with both skews, IEEE 1800-2017 A.6.11)
                t::Dir::Input if output.is_some() => Dir::Inout,
                t::Dir::Input => Dir::Input,
                t::Dir::Output => Dir::Output,
                t::Dir::Inout => Dir::Inout,
                t::Dir::Ref | t::Dir::ConstRef => return self.err(c.loc, "a clocking signal is an input, output or inout"),
            };
            let input = input.as_ref().map(|s| skew(self, s)).transpose()?.flatten().unwrap_or_else(|| din.clone());
            let output = output.as_ref().map(|s| skew(self, s)).transpose()?.flatten().unwrap_or_else(|| dout.clone());
            for (n, e) in names {
                let signal = match e {
                    Some(e) => self.expr(e)?,
                    None => Expr::new(ExprKind::Ident(n.clone()), c.loc),
                };
                signals.push(ClockingSignal { name: n.clone(), dir, input: input.clone(), output: output.clone(), signal, line: c.loc });
            }
        }
        let name = c.name.clone().unwrap_or_default();
        let default = matches!(c.kind, Some(crate::syntax::kw::Kw::Default)) || (!name.is_empty() && self.sva.default_name.as_deref() == Some(name.as_str()));
        if name.is_empty() && !default {
            return self.err(c.loc, "a clocking block that is not the default clocking needs a name");
        }
        let event = self.event_ctl(&c.event, c.loc)?;
        Ok(Some(Clocking { name, default, event, signals, line: c.loc }))
    }

    /// Record a named sequence or property.
    fn sva_decl(&mut self, name: &str, decl: SvaDecl) {
        self.sva.decls.insert(name.to_string(), Rc::new(decl));
    }

    /// A concurrent assertion (None: one that simulation ignores, `restrict`).
    pub(crate) fn conc_assert(&mut self, a: &t::Assertion) -> Result<Option<ConcAssert>> {
        let (kind, body) = match (&a.kind, &a.body) {
            (t::AssertKind::Restrict, _) => return Ok(None),
            (t::AssertKind::Cover, t::AssertBody::Sequence(p)) => (AssertKind::CoverSeq, p),
            (_, t::AssertBody::Sequence(_)) => return self.err(a.loc, "only `cover` takes a sequence"),
            (t::AssertKind::Assert, t::AssertBody::Property(p)) => (AssertKind::Assert, p),
            (t::AssertKind::Assume, t::AssertBody::Property(p)) => (AssertKind::Assume, p),
            (t::AssertKind::Cover, t::AssertBody::Property(p)) => (AssertKind::Cover, p),
            (_, t::AssertBody::Immediate { .. }) => unreachable!("a deferred assertion"),
        };
        let mut head = Head::default();
        self.sva.gclk_used = false;
        let outer_locals = std::mem::take(&mut self.sva.local_names);
        // (the clock it gets when its property has none, for named sequences inside it)
        let fallback = match self.sva.proc_clock.clone().or_else(|| self.sva.default_clock.clone()) {
            Some(ev) => Some(crate::dump::event_ctl(&self.event_ctl(&ev, a.loc)?)),
            None => None,
        };
        let saved = std::mem::replace(&mut self.sva.clock_key, fallback);
        self.sva.in_assert += 1;
        let prop = self.sva_top(body, &mut head, a.loc);
        self.sva.in_assert -= 1;
        self.sva.clock_key = saved;
        let locals = std::mem::replace(&mut self.sva.local_names, outer_locals);
        let prop = prop?;
        let gclk = std::mem::take(&mut self.sva.gclk_used);
        if kind == AssertKind::CoverSeq && !matches!(prop, Property::Seq(_)) {
            return self.err(a.loc, "`cover sequence` takes a sequence");
        }
        let clock = match head.clock {
            Some(c) => c,
            None => match self.sva.proc_clock.clone().or_else(|| self.sva.default_clock.clone()) {
                Some(ev) => self.event_ctl(&ev, a.loc)?,
                // several leading clocks (16.13.3): an attempt starts at a tick of any of them,
                // each operand at the first tick of its own clock
                None => match leading_clocks(&prop) {
                    Some(v) => {
                        let mut items = Vec::new();
                        for ev in v {
                            let EventCtl::List(l) = ev else { return self.unsupported(a.loc, "`@*` as a clock") };
                            items.extend(l);
                        }
                        let mut seen = std::collections::HashSet::new();
                        items.retain(|(e, x)| seen.insert(crate::dump::event_ctl(&EventCtl::List(vec![(*e, x.clone())]))));
                        EventCtl::List(items)
                    }
                    None => return self.unsupported(a.loc, "a concurrent assertion without a clock"),
                },
            },
        };
        // the global clocking sampled value functions: of the assertion's clock only (the
        // registers of their past values shift at its ticks)
        if gclk {
            let g = self.sva.global_clock.clone().unwrap();
            let g = self.event_ctl(&g, a.loc)?;
            if crate::dump::event_ctl(&g) != crate::dump::event_ctl(&clock) {
                return self.unsupported(a.loc, "a global clocking sampled value function in an assertion whose clock is not the global clock");
            }
        }
        let disable = match head.disable {
            Some(d) => Some(d),
            None => match self.sva.default_disable.clone() {
                Some(e) => Some(self.expr(&e)?),
                None => None,
            },
        };
        let line = a.loc;
        let pass = match &a.action.pass {
            Some(s) => self.stmt(s)?,
            None => Stmt::Null,
        };
        let fail = match &a.action.fail {
            Some(s) => self.stmt(s)?,
            // (16.14.1: `$error` when there is no fail statement; `cover` has none)
            None if matches!(kind, AssertKind::Cover | AssertKind::CoverSeq) => Stmt::Null,
            None => Stmt::SysTask { name: "$error".into(), args: Vec::new(), line },
        };
        let label = a.label.as_ref().map(|l| self.name(l, a.loc));
        Ok(Some(ConcAssert { kind, label, clock, disable, prop, pass, fail, start: None, procedural: false, endpoint: None, locals, line }))
    }

    /// `@seq` (IEEE 1800-2017 9.4.2.4): if `e` names a sequence, a hidden event that the
    /// match of each attempt triggers (a hidden `cover sequence`), for the event control to
    /// wait on.
    pub(crate) fn seq_event(&mut self, e: &t::Expr, loc: t::Loc) -> Result<Option<Expr>> {
        match self.sva_ref(e)? {
            Some((d, _)) if !d.property => {}
            _ => return Ok(None),
        }
        self.sva.seq_count += 1;
        let name = format!("$seq{}", self.sva.seq_count);
        let ev: Expr = ExprKind::Ident(name.clone()).into();
        let a = t::Assertion {
            label: None,
            kind: t::AssertKind::Cover,
            body: t::AssertBody::Sequence(t::Prop::Expr(e.clone())),
            action: t::ActionBlock { pass: None, fail: None },
            loc,
        };
        let Some(mut c) = self.conc_assert(&a)? else { unreachable!("a cover") };
        c.pass = Stmt::Trigger { target: ev.clone(), nonblocking: false, line: loc };
        let ty = DataType { kind: TypeKind::Event, signed: None, packed: vec![], line: loc };
        let decl = Declarator { name, dims: vec![], heap: None, inner: vec![], init: None, line: loc };
        self.sva.seq_items.push(Item::Decl(Decl::var(ty, vec![decl], false, loc)));
        self.sva.seq_items.push(Item::Assert(Box::new(c)));
        Ok(Some(ev))
    }

    /// `expect (p) pass else fail` (IEEE 1800-2017 16.17): a hidden assertion whose one
    /// attempt starts at the clock tick after the statement sets its start variable; the
    /// statement waits for its result and runs the action.
    pub(crate) fn expect(&mut self, prop: &t::Prop, action: &t::ActionBlock, label: Option<&String>, loc: t::Loc) -> Result<Stmt> {
        self.sva.seq_count += 1;
        let k = self.sva.seq_count;
        let id = |n: &str| -> Expr { ExprKind::Ident(format!("$expect{k}{n}")).into() };
        let a = t::Assertion { label: None, kind: t::AssertKind::Assert, body: t::AssertBody::Property(prop.clone()), action: t::ActionBlock { pass: None, fail: None }, loc };
        let Some(mut c) = self.conc_assert(&a)? else { unreachable!("an assertion") };
        let set = |v: Expr, x: u64| Stmt::Assign { lhs: v, rhs: num(x), nonblocking: false, timing: None, line: loc };
        let done = |ok: u64| Stmt::Block {
            name: None,
            decls: vec![],
            imports: vec![],
            params: vec![],
            typedefs: vec![],
            stmts: vec![set(id("ok"), ok), Stmt::Trigger { target: id("done"), nonblocking: false, line: loc }],
            fork: None,
        };
        c.pass = done(1);
        c.fail = done(0);
        c.start = Some(id("go"));
        let var = |n: &str, kind: TypeKind| {
            let ty = DataType { kind, signed: None, packed: vec![], line: loc };
            let d = Declarator { name: format!("$expect{k}{n}"), dims: vec![], heap: None, inner: vec![], init: None, line: loc };
            Item::Decl(Decl::var(ty, vec![d], false, loc))
        };
        self.sva.seq_items.push(var("go", TypeKind::Int(IntKw::Bit)));
        self.sva.seq_items.push(var("ok", TypeKind::Int(IntKw::Bit)));
        self.sva.seq_items.push(var("done", TypeKind::Event));
        self.sva.seq_items.push(Item::Assert(Box::new(c)));
        let pass = match &action.pass {
            Some(s) => self.stmt(s)?,
            None => Stmt::Null,
        };
        let fail = match &action.fail {
            Some(s) => self.stmt(s)?,
            // (as an assertion's: `$error`)
            None => Stmt::SysTask { name: "$error".into(), args: Vec::new(), line: loc },
        };
        let wait = Stmt::Timed { timing: Timing::Event(EventCtl::List(vec![(Edge::Any, id("done"))])), body: Box::new(Stmt::Null), line: loc };
        let check = Stmt::If { cond: id("ok"), then_s: Box::new(pass), else_s: Some(Box::new(fail)), line: loc };
        Ok(Stmt::Block { name: label.cloned(), decls: vec![], imports: vec![], params: vec![], typedefs: vec![], stmts: vec![set(id("go"), 1), wait, check], fork: None })
    }

    /// A concurrent assertion in a procedure (IEEE 1800-2017 16.14.6): reaching it queues an
    /// attempt (the procedure flushes the queue where it resumes, `proc_flush`).
    pub(crate) fn proc_assertion(&mut self, a: &t::Assertion, label: Option<&String>) -> Result<Stmt> {
        let a = t::Assertion { label: label.cloned(), ..a.clone() };
        let Some(mut c) = self.conc_assert(&a)? else { return Ok(Stmt::Null) };
        c.procedural = true;
        self.sva.proc_asserts += 1;
        Ok(Stmt::ProcAssert(Box::new(c)))
    }

    /// The body of a procedure with procedural assertions (`n` of them were lowered before
    /// it): where it resumes from its event control (or at its top, `always_comb`), the
    /// attempts it queued in this time step are dropped (16.14.6.2).
    pub(crate) fn proc_flush(&mut self, kind: t::ProcKind, n: usize, body: Stmt) -> Stmt {
        if self.sva.proc_asserts == n || matches!(kind, t::ProcKind::Initial | t::ProcKind::Final) {
            return body;
        }
        let block = |stmts: Vec<Stmt>| Stmt::Block { name: None, decls: vec![], imports: vec![], params: vec![], typedefs: vec![], stmts, fork: None };
        match body {
            Stmt::Timed { timing, body, line } => Stmt::Timed { timing, body: Box::new(block(vec![Stmt::AssertFlush, *body])), line },
            b => block(vec![Stmt::AssertFlush, b]),
        }
    }

    /// The clock a procedure gives its concurrent assertions (IEEE 1800-2017 16.14.6): of an
    /// `always`/`always_ff` whose body starts with an event control with one edge event.
    pub(crate) fn infer_proc_clock(kind: t::ProcKind, body: &t::Stmt) -> Option<t::EventCtl> {
        if !matches!(kind, t::ProcKind::Always | t::ProcKind::AlwaysFf) {
            return None;
        }
        let t::StmtKind::Timed { timing: t::Timing::Event(t::EventCtl::List(items)), .. } = &body.kind else { return None };
        let mut edges = items.iter().filter(|i| i.edge.is_some());
        match (edges.next(), edges.next()) {
            (Some(e), None) => Some(t::EventCtl::List(vec![e.clone()])),
            _ => None,
        }
    }

    /// The top of an assertion's property: its clock and `disable iff` go to `head`.
    fn sva_top(&mut self, p: &t::Prop, head: &mut Head, loc: t::Loc) -> Result<Property> {
        match p {
            t::Prop::Clocked(ev, inner) => {
                let ev = self.event_ctl(ev, loc)?;
                let k = crate::dump::event_ctl(&ev);
                if head.clock.is_some() && self.sva.clock_key.as_ref() != Some(&k) {
                    return self.unsupported(loc, "a property with several clocks");
                }
                head.clock = Some(ev);
                let saved = self.sva.clock_key.replace(k);
                let r = self.sva_top(inner, head, loc);
                self.sva.clock_key = saved;
                r
            }
            t::Prop::DisableIff(e, inner) => {
                if head.disable.is_some() {
                    return self.err(loc, "a property with two `disable iff`");
                }
                head.disable = Some(self.expr(e)?);
                self.sva_top(inner, head, loc)
            }
            t::Prop::Expr(e) => match self.sva_ref(e)? {
                Some((d, env)) => {
                    let (p, inits) = self.sva_expand(&d, env, |l, body| l.sva_top(body, head, loc))?;
                    Ok(prop_init(inits, p))
                }
                None => self.sva_prop(p),
            },
            _ => self.sva_prop(p),
        }
    }

    /// Whether `ev` is the clock of the assertion being lowered.
    fn same_clock(&mut self, ev: &t::EventCtl, loc: t::Loc) -> Result<bool> {
        let Some(k) = self.sva.clock_key.clone() else { return Ok(false) };
        let ev = self.event_ctl(ev, loc)?;
        Ok(crate::dump::event_ctl(&ev) == k)
    }

    /// A use of a named sequence or property (`s`, `s(args)`): its declaration and the
    /// actual arguments of its formal ones.
    fn sva_ref(&mut self, e: &t::Expr) -> Result<Option<SvaUse>> {
        let (name, args): (&str, &[t::Arg]) = match &e.kind {
            t::ExprKind::Ident(n) => (n, &[]),
            t::ExprKind::Call { func, args, with_: None, .. } => match &func.kind {
                t::ExprKind::Ident(n) => (n, args),
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        // (a formal argument hides a named sequence of its name)
        if self.sva.env.last().is_some_and(|m| m.contains_key(name)) {
            return Ok(None);
        }
        let Some(d) = self.sva.decls.get(name).cloned() else { return Ok(None) };
        let env = self.bind_formals(&d.ports, args, name, e.loc)?;
        Ok(Some((d, env)))
    }

    /// The `let` that name `n` refers to: the module's, one a package import makes visible
    /// (not hiding a variable of the module), one at file scope.
    fn let_named(&self, n: &str) -> Option<Rc<t::LetDecl>> {
        if let Some(d) = self.sva.lets.get(n) {
            return Some(d.clone());
        }
        if self.vars.contains(n) {
            return None;
        }
        if let Some((p, _, _)) = self.let_imports.iter().rev().find(|x| x.1 == n) {
            return self.pkg_lets.get(p).and_then(|m| m.get(n)).cloned();
        }
        for imp in self.mod_pkgs.iter().chain(&self.unit_pkgs) {
            if imp.name.as_deref().is_none_or(|x| x == n) {
                if let Some(d) = self.pkg_lets.get(&imp.package).and_then(|m| m.get(n)) {
                    return Some(d.clone());
                }
            }
        }
        self.unit_lets.get(n).cloned()
    }

    /// Record the `let` declarations of package `pkg` (whose lowered items are `items`): in
    /// their bodies, the names the package declares (other than formal arguments) are
    /// qualified, so that they mean the package's where the let is used.
    pub(crate) fn package_lets(&mut self, pkg: &str, lets: HashMap<String, Rc<t::LetDecl>>, items: &[Item]) {
        let mut names: std::collections::HashSet<String> = lets.keys().cloned().collect();
        for it in items {
            match it {
                Item::Decl(d) => names.extend(d.names.iter().map(|x| x.name.clone())),
                Item::Param(p) => _ = names.insert(p.name.clone()),
                Item::Subroutine(s) => _ = names.insert(s.name.clone()),
                _ => {}
            }
        }
        let mut out = HashMap::new();
        for (n, d) in lets {
            let formals: std::collections::HashSet<&str> = d.ports.iter().map(|p| p.name.as_str()).collect();
            let q = |x: &str| names.contains(x) && !formals.contains(x);
            let expr = qualify(&d.expr, pkg, &q);
            out.insert(n, Rc::new(t::LetDecl { expr, ..(*d).clone() }));
        }
        self.pkg_lets.insert(pkg.to_string(), out);
    }

    /// The actual arguments of formal arguments `ports` of `name` (a named sequence or
    /// property, a `let`) from the arguments of a use: positional, named, defaults.
    pub(crate) fn bind_formals(&mut self, ports: &[t::TfPort], args: &[t::Arg], name: &str, loc: t::Loc) -> Result<HashMap<String, t::Expr>> {
        let mut env = HashMap::new();
        for (k, a) in args.iter().enumerate() {
            let (port, actual) = match a {
                t::Arg::Pos(x) => match ports.get(k) {
                    Some(p) => (p, x),
                    None => return self.err(loc, format!("too many arguments to '{name}'")),
                },
                t::Arg::Named(n, x) => match ports.iter().find(|p| &p.name == n) {
                    Some(p) => (p, x),
                    None => return self.err(loc, format!("'{name}' has no argument '{n}'")),
                },
            };
            if let Some(x) = actual {
                if env.insert(port.name.clone(), x.clone()).is_some() {
                    return self.err(loc, format!("argument '{}' of '{name}' is given twice", port.name));
                }
            }
        }
        for p in ports {
            if !env.contains_key(&p.name) {
                match &p.default {
                    Some(x) => {
                        env.insert(p.name.clone(), x.clone());
                    }
                    None => return self.err(loc, format!("argument '{}' of '{name}' has no value", p.name)),
                }
            }
        }
        Ok(env)
    }

    /// A use of a `let` declaration (IEEE 1800-2017 11.12), `name` or `name(args)`: its
    /// expression with the formal arguments standing for the actual ones (cast to the type of
    /// a typed formal); None if `e` is none.
    pub(crate) fn let_use(&mut self, e: &t::Expr) -> Result<Option<Expr>> {
        let (f, args): (&t::Expr, &[t::Arg]) = match &e.kind {
            t::ExprKind::Call { func, args, with_: None, parens: true } => (func, args),
            _ => (e, &[]),
        };
        let (d, name) = match &f.kind {
            t::ExprKind::Ident(n) => {
                // (a formal argument hides a let of its name)
                if self.sva.env.last().is_some_and(|m| m.contains_key(n)) {
                    return Ok(None);
                }
                let Some(d) = self.let_named(n) else { return Ok(None) };
                (d, n.as_str())
            }
            // `p::f(args)`: a let of package p
            t::ExprKind::Scoped(n) if n.scopes.len() == 1 && n.scopes[0].params.is_none() && n.params.is_none() => {
                let Some(d) = self.pkg_lets.get(&n.scopes[0].name).and_then(|m| m.get(&n.name)).cloned() else { return Ok(None) };
                (d, n.name.as_str())
            }
            _ => return Ok(None),
        };
        let mut env = self.bind_formals(&d.ports, args, name, e.loc)?;
        // (a port without a type takes the previous one's, unless it has a direction)
        let mut ty: Option<&t::DataType> = None;
        for p in &d.ports {
            if p.dir.is_some() {
                return self.err(p.loc, "a let argument cannot have a direction");
            }
            if !p.dims.is_empty() {
                return self.unsupported(p.loc, "an unpacked dimension of a let argument");
            }
            if let Some(t) = &p.ty {
                ty = Some(t);
            }
            // (`untyped`: no cast)
            let Some(t) = ty.filter(|t| !(matches!(t.kind, t::TypeKind::Implicit) && t.packed.is_empty() && t.signed.is_none())) else { continue };
            let a = env.get_mut(&p.name).unwrap();
            let loc = a.loc;
            *a = t::Expr::new(t::ExprKind::Cast(t::CastTarget::Type(Box::new(t.clone())), Box::new(a.clone())), loc);
        }
        if self.sva.env.len() > 64 {
            return self.err(d.loc, "let declarations nested too deeply (a recursive one?)");
        }
        self.sva.env.push(env);
        let r = self.expr(&d.expr);
        self.sva.env.pop();
        r.map(Some)
    }

    /// `f` on the body of named sequence or property `d` with its formal arguments bound,
    /// and the initial values of its local variables (each a hidden variable, declared as a
    /// module item, that its name stands for in the body).
    fn sva_expand<X>(&mut self, d: &SvaDecl, mut env: HashMap<String, t::Expr>, f: impl FnOnce(&mut Self, &t::Prop) -> Result<X>) -> Result<(X, Inits)> {
        if self.sva.env.len() > 64 {
            return self.err(d.loc, "named sequences or properties nested too deeply (a recursive one?)");
        }
        // `local input` formal arguments (16.8.2): local variables, their initial values the
        // actual arguments (lowered where those are written)
        let mut pre = Vec::new();
        let mut decls = Vec::new();
        for p in d.ports.iter().filter(|p| p.local) {
            if !matches!(p.dir, None | Some(t::Dir::Input)) {
                return self.unsupported(p.loc, "a `local inout` or `local output` argument");
            }
            let Some(ty) = &p.ty else { return self.err(p.loc, "a `local` argument needs a type") };
            if !p.dims.is_empty() {
                return self.unsupported(p.loc, "an array local variable of a sequence or property");
            }
            let actual = env[&p.name].clone();
            let v = self.expr(&actual)?;
            let decl = t::Declarator { name: p.name.clone(), dims: vec![], init: None, loc: p.loc };
            decls.push((t::VarDecl { const_: false, var: true, lifetime: None, ty: ty.clone(), decls: vec![decl], loc: p.loc }, Some(v)));
        }
        for it in &d.locals {
            let t::Item::Var(v) = it else { return self.unsupported(super::item_loc(it), "this declaration in a sequence or property") };
            decls.push((v.clone(), None));
        }
        let mut inits = Vec::new();
        for (v, actual) in &decls {
            for x in &v.decls {
                if !x.dims.is_empty() {
                    return self.unsupported(x.loc, "an array local variable of a sequence or property");
                }
                self.sva.local_count += 1;
                let name = format!("$lv{}_{}", self.sva.local_count, x.name);
                env.insert(x.name.clone(), t::Expr::new(t::ExprKind::Ident(name.clone()), x.loc));
                let Some(ty) = self.data_type(&v.ty)? else { return self.unsupported(v.loc, "a local variable of this type") };
                self.sva.local_types.insert(name.clone(), Rc::new(ty));
                if self.sva.probing == 0 {
                    let decl = t::Declarator { name: name.clone(), dims: vec![], init: None, loc: x.loc };
                    let item = t::Item::Var(t::VarDecl { const_: false, var: true, lifetime: None, ty: v.ty.clone(), decls: vec![decl], loc: v.loc });
                    for dd in self.block_decls(&[item])?.decls {
                        self.sva.seq_items.push(Item::Decl(dd));
                    }
                    self.sva.local_names.push(name.clone());
                }
                if let Some(a) = actual {
                    let a = self.local_cast(&name, a.clone());
                    pre.push((name, a));
                } else if let Some(e) = &x.init {
                    inits.push((name, e));
                }
            }
        }
        self.sva.env.push(env);
        let r = self.sva_inits(inits).and_then(|i| Ok((f(self, &d.body)?, pre.into_iter().chain(i).collect())));
        self.sva.env.pop();
        r
    }

    /// Initializers of local variables `v` (hidden name, value as written): the values cast
    /// to the variables' types.
    fn sva_inits(&mut self, v: Vec<(String, &t::Expr)>) -> Result<Inits> {
        let mut out = Vec::new();
        for (n, e) in v {
            let x = self.expr(e)?;
            out.push((n.clone(), self.local_cast(&n, x)));
        }
        Ok(out)
    }

    /// `T'(e)` for the hidden variable `n` of a local variable of type T.
    fn local_cast(&self, n: &str, e: Expr) -> Expr {
        let line = e.line;
        Expr::new(ExprKind::Cast(self.sva.local_types[n].clone(), Box::new(e)), line)
    }

    /// The hidden variable of the local variable that match item target `e` names.
    fn local_target(&mut self, e: &t::Expr) -> Result<String> {
        if let t::ExprKind::Ident(n) = &e.kind {
            if let Some(t::Expr { kind: t::ExprKind::Ident(h), .. }) = self.sva_actual(n) {
                if self.sva.local_types.contains_key(&h) {
                    return Ok(h);
                }
            }
            return self.err(e.loc, format!("'{n}' is not a local variable of the sequence or property"));
        }
        self.unsupported(e.loc, "a match item assigning to something that is not a local variable")
    }

    /// A match item.
    fn match_item(&mut self, it: &t::Expr) -> Result<SeqItem> {
        let one = || t::Expr::new(t::ExprKind::Num(crate::lexer::Number { size: None, signed: true, base: 10, based: false, digits: "1".into(), fill: false }), it.loc);
        let (lhs, op, rhs) = match &it.kind {
            t::ExprKind::Call { .. } | t::ExprKind::SysCall { .. } => {
                let st = self.stmt(&t::Stmt { kind: t::StmtKind::Expr(it.clone()), label: None, loc: it.loc })?;
                return Ok(SeqItem::Call(Box::new(st)));
            }
            t::ExprKind::Assign(op, lhs, rhs) => (lhs, *op, (**rhs).clone()),
            t::ExprKind::IncDec { inc, e, .. } => (e, if *inc { t::AssignOp::Add } else { t::AssignOp::Sub }, one()),
            _ => return self.unsupported(it.loc, "a match item other than an assignment to a local variable or a subroutine call"),
        };
        let n = self.local_target(lhs)?;
        let r = self.expr(&rhs)?;
        let v = match super::stmt::assign_binop(op) {
            Some(b) => Expr::new(ExprKind::Binary(b, Box::new(Expr::new(ExprKind::Ident(n.clone()), it.loc)), Box::new(r)), it.loc),
            None => r,
        };
        let v = self.local_cast(&n, v);
        Ok(SeqItem::Assign(n, v))
    }

    /// `f` where the actual arguments of the innermost expansion were written.
    /// (After `sva_actual`: where the actual it returned was written.)
    pub(crate) fn sva_caller<X>(&mut self, f: impl FnOnce(&mut Self) -> Result<X>) -> Result<X> {
        let cut = self.sva.caller.get().min(self.sva.env.len().saturating_sub(1));
        let top = self.sva.env.split_off(cut);
        let r = f(self);
        self.sva.env.extend(top);
        r
    }

    /// The actual argument for formal argument `n` of the innermost expansion, else of the
    /// innermost checker instance being expanded.
    pub(crate) fn sva_actual(&self, n: &str) -> Option<t::Expr> {
        let env = &self.sva.env;
        if let Some(a) = env.last()?.get(n) {
            self.sva.caller.set(env.len() - 1);
            return Some(a.clone());
        }
        let &k = self.sva.checker_frames.iter().rev().find(|&&k| k < env.len())?;
        let a = env[k].get(n)?;
        self.sva.caller.set(k);
        Some(a.clone())
    }

    /// The declarations a checker's body may change (named sequences and properties,
    /// clocking, `default disable iff`, `let`): saved before it is expanded.
    pub(crate) fn sva_scope(&self) -> SvaScope {
        let s = &self.sva;
        SvaScope {
            decls: s.decls.clone(),
            clockings: s.clockings.clone(),
            default_clock: s.default_clock.clone(),
            default_name: s.default_name.clone(),
            default_disable: s.default_disable.clone(),
            lets: s.lets.clone(),
        }
    }

    /// None of the declarations `sva_scope` saves (a checker's body, declared outside the
    /// module, sees none of the module's).
    pub(crate) fn clear_sva_scope(&mut self) {
        let s = &mut self.sva;
        s.decls.clear();
        s.clockings.clear();
        s.default_clock = None;
        s.default_name = None;
        s.default_disable = None;
        s.lets.clear();
    }

    /// Restore the declarations `sva_scope` saved.
    pub(crate) fn set_sva_scope(&mut self, x: SvaScope) {
        let s = &mut self.sva;
        s.decls = x.decls;
        s.clockings = x.clockings;
        s.default_clock = x.default_clock;
        s.default_name = x.default_name;
        s.default_disable = x.default_disable;
        s.lets = x.lets;
    }

    /// The event of `default clocking` (`$inferred_clock`, IEEE 1800-2017 16.14.7).
    pub(crate) fn default_clock(&self) -> Option<t::EventCtl> {
        self.sva.default_clock.clone()
    }

    /// The condition of `default disable iff` (`$inferred_disable`).
    pub(crate) fn default_disable(&self) -> Option<t::Expr> {
        self.sva.default_disable.clone()
    }

    /// Whether `p` is a sequence (else a property).
    fn sva_is_seq(&mut self, p: &t::Prop) -> bool {
        match p {
            t::Prop::Expr(e) => {
                if let t::ExprKind::Ident(n) = &e.kind {
                    if let Some(a) = self.sva_actual(n) {
                        return match &a.kind {
                            t::ExprKind::Prop(q) => {
                                let q = (**q).clone();
                                self.sva_caller(|l| Ok(l.sva_is_seq(&q))).unwrap_or(true)
                            }
                            _ => true,
                        };
                    }
                }
                match self.sva_ref(e) {
                    Ok(Some((d, env))) => {
                        let d2 = d.clone();
                        self.sva.probing += 1;
                        let r = !d.property || self.sva_expand(&d2, env, |l, b| Ok(l.sva_is_seq(b))).map(|r| r.0).unwrap_or(false);
                        self.sva.probing -= 1;
                        r
                    }
                    _ => true,
                }
            }
            t::Prop::Delay(..) | t::Prop::Repeat(..) | t::Prop::FirstMatch(..) | t::Prop::MatchItems(..) => true,
            t::Prop::Binary(t::PropOp::Or | t::PropOp::And | t::PropOp::Intersect | t::PropOp::Within | t::PropOp::Throughout, a, b) => {
                self.sva_is_seq(a) && self.sva_is_seq(b)
            }
            _ => false,
        }
    }

    /// A property.
    fn sva_prop(&mut self, p: &t::Prop) -> Result<Property> {
        if self.sva_is_seq(p) {
            return Ok(Property::Seq(self.sva_seq(p)?));
        }
        let loc = prop_loc(p);
        Ok(match p {
            t::Prop::Expr(e) => {
                if let t::ExprKind::Ident(n) = &e.kind {
                    if let Some(a) = self.sva_actual(n) {
                        return self.sva_caller(|l| match &a.kind {
                            t::ExprKind::Prop(q) => l.sva_prop(q),
                            _ => Ok(Property::Seq(Sequence::Bool(l.expr(&a)?))),
                        });
                    }
                }
                if let t::ExprKind::Prop(q) = &e.kind {
                    return self.sva_prop(q);
                }
                match self.sva_ref(e)? {
                    Some((d, env)) => {
                        let (p, inits) = self.sva_expand(&d, env, |l, body| match body {
                            t::Prop::Clocked(ev, inner) => l.clocked_prop(ev, inner, loc),
                            t::Prop::DisableIff(..) => l.unsupported(loc, "`disable iff` inside a property"),
                            _ => l.sva_prop(body),
                        })?;
                        prop_init(inits, p)
                    }
                    None => Property::Seq(Sequence::Bool(self.expr(e)?)),
                }
            }
            t::Prop::Not(a) => Property::Not(boxed(self.sva_prop(a)?)),
            t::Prop::Binary(op, a, b) => match op {
                t::PropOp::ImplOverlap | t::PropOp::ImplNext => {
                    if !self.sva_is_seq(a) {
                        return self.err(loc, "the left side of an implication must be a sequence");
                    }
                    Property::Implies { ante: self.sva_seq(a)?, next: *op == t::PropOp::ImplNext, cons: boxed(self.sva_prop(b)?) }
                }
                t::PropOp::And => Property::And(boxed(self.sva_prop(a)?), boxed(self.sva_prop(b)?)),
                t::PropOp::Or => Property::Or(boxed(self.sva_prop(a)?), boxed(self.sva_prop(b)?)),
                // `a implies b`: `not a or b`; `a iff b`: both or neither
                t::PropOp::Implies => Property::Or(boxed(Property::Not(boxed(self.sva_prop(a)?))), boxed(self.sva_prop(b)?)),
                t::PropOp::Iff => {
                    let (x, y) = (self.sva_prop(a)?, self.sva_prop(b)?);
                    let both = Property::And(boxed(x.clone()), boxed(y.clone()));
                    let neither = Property::And(boxed(Property::Not(boxed(x))), boxed(Property::Not(boxed(y))));
                    Property::Or(boxed(both), boxed(neither))
                }
                // `s #-# p`: `not (s |-> not p)`; `s #=# p`: `not (s |=> not p)` (16.12.9)
                t::PropOp::FollowOverlap | t::PropOp::FollowNext => {
                    if !self.sva_is_seq(a) {
                        return self.err(loc, "the left side of a followed-by property must be a sequence");
                    }
                    let ante = self.sva_seq(a)?;
                    let cons = boxed(Property::Not(boxed(self.sva_prop(b)?)));
                    Property::Not(boxed(Property::Implies { ante, next: *op == t::PropOp::FollowNext, cons }))
                }
                // `a until b` (16.12.13) of boolean operands: the sequence `(a && !b)[*0:$] ##1
                // b` (`until_with`: the last tick `a && b`), weak (`s_until`: strong)
                t::PropOp::Until | t::PropOp::UntilWith | t::PropOp::SUntil | t::PropOp::SUntilWith => {
                    let (Property::Seq(Sequence::Bool(x)), Property::Seq(Sequence::Bool(y))) = (self.sva_prop(a)?, self.sva_prop(b)?) else {
                        return self.unsupported(loc, "an `until` property whose operands are not boolean expressions");
                    };
                    let un = |op: UnOp, e: &Expr| Expr::new(ExprKind::Unary(op, boxed(e.clone())), e.line);
                    let and = |a: Expr, b: Expr| Expr::new(ExprKind::Binary(BinOp::LAnd, boxed(a), boxed(b)), loc);
                    let hold = and(x.clone(), un(UnOp::LNot, &y));
                    let with = matches!(op, t::PropOp::UntilWith | t::PropOp::SUntilWith);
                    let last = if with { and(x, y) } else { y };
                    let run = Sequence::Repeat(boxed(Sequence::Bool(hold)), Cycles { lo: num(0), hi: None, unbounded: true });
                    let s = Sequence::Delay(Some(boxed(run)), Cycles { lo: num(1), hi: None, unbounded: false }, boxed(Sequence::Bool(last)));
                    if matches!(op, t::PropOp::SUntil | t::PropOp::SUntilWith) {
                        Property::Strong(s)
                    } else {
                        Property::Seq(s)
                    }
                }
                t::PropOp::Intersect | t::PropOp::Within | t::PropOp::Throughout => {
                    return self.err(loc, "this operator takes sequences, not properties")
                }
            },
            t::Prop::If(c, a, b) => {
                let c = self.expr(c)?;
                let b = match b {
                    Some(b) => Some(boxed(self.sva_prop(b)?)),
                    None => None,
                };
                Property::If(c, boxed(self.sva_prop(a)?), b)
            }
            t::Prop::Strength(strong, a) => {
                if !self.sva_is_seq(a) {
                    return self.err(loc, "`strong` and `weak` take a sequence");
                }
                let s = self.sva_seq(a)?;
                if *strong {
                    Property::Strong(s)
                } else {
                    Property::Seq(s)
                }
            }
            t::Prop::Unary(kw, r, a) => {
                let r = match r {
                    Some(r) => Some(self.cycles(r)?),
                    None => None,
                };
                let p = self.sva_prop(a)?;
                self.temporal(*kw, r, p, loc)?
            }
            // (16.12.16: the first item with a label `===` the expression; none: true)
            t::Prop::Case(e, items) => {
                let x = self.expr(e)?;
                let mut out: Option<Property> = None;
                if let Some((_, d)) = items.iter().find(|i| i.0.is_empty()) {
                    out = Some(self.sva_prop(d)?);
                }
                for (labels, p) in items.iter().rev().filter(|i| !i.0.is_empty()) {
                    let mut cond: Option<Expr> = None;
                    for l in labels {
                        let eq = Expr::new(ExprKind::Binary(BinOp::CaseEq, boxed(x.clone()), boxed(self.expr(l)?)), loc);
                        cond = Some(match cond {
                            Some(c) => Expr::new(ExprKind::Binary(BinOp::LOr, boxed(c), boxed(eq)), loc),
                            None => eq,
                        });
                    }
                    out = Some(Property::If(cond.unwrap(), boxed(self.sva_prop(p)?), out.map(boxed)));
                }
                match out {
                    Some(p) => p,
                    None => return self.err(loc, "a `case` property without items"),
                }
            }
            t::Prop::Abort(kw, c, a) => {
                use crate::syntax::kw::Kw;
                let (accept, sync) = match kw {
                    Kw::AcceptOn => (true, false),
                    Kw::RejectOn => (false, false),
                    Kw::SyncAcceptOn => (true, true),
                    _ => (false, true),
                };
                Property::Abort { accept, sync, cond: self.expr(c)?, prop: boxed(self.sva_prop(a)?) }
            }
            t::Prop::Clocked(ev, inner) => return self.clocked_prop(ev, inner, loc),
            t::Prop::DisableIff(..) => return self.unsupported(loc, "`disable iff` inside a property"),
            t::Prop::Delay(..) | t::Prop::Repeat(..) | t::Prop::FirstMatch(..) | t::Prop::MatchItems(..) => unreachable!("sequences"),
        })
    }

    /// `nexttime`, `always`, `eventually` and their strong forms (16.12.10-12) on property
    /// `p`, with ticks `r`, from implications whose antecedent `##[m:n] 1` matches at the
    /// ticks they name: `always [m:n] p` is `##[m:n] 1 |-> p`, the existence of the ticks of a
    /// strong form is a strong sequence, and `eventually` is the dual of `always`.
    fn temporal(&mut self, kw: crate::syntax::kw::Kw, r: Option<Cycles>, p: Property, loc: t::Loc) -> Result<Property> {
        use crate::syntax::kw::Kw;
        let name = kw.as_str();
        let one = || Sequence::Bool(num(1));
        let ticks = |c: Cycles| Sequence::Delay(None, c, boxed(one()));
        let at = |n: Expr| Cycles { lo: n, hi: None, unbounded: false };
        let not = |p: Property| Property::Not(boxed(p));
        let every = |c: Cycles, p: Property| Property::Implies { ante: ticks(c), next: false, cons: boxed(p) };
        let r = match (kw, r) {
            (Kw::Nexttime | Kw::SNexttime, None) => at(num(1)),
            (Kw::Nexttime | Kw::SNexttime, Some(c)) if c.hi.is_none() && !c.unbounded => c,
            (Kw::Nexttime | Kw::SNexttime, Some(_)) => return self.err(loc, format!("`{name}` takes one tick count, not a range")),
            (_, None) if matches!(kw, Kw::Always | Kw::SEventually) => Cycles { lo: num(0), hi: None, unbounded: true },
            (_, None) => return self.err(loc, format!("`{name}` needs a range")),
            (Kw::SAlways | Kw::Eventually, Some(c)) if c.unbounded => return self.err(loc, format!("the range of `{name}` must be bounded")),
            (_, Some(c)) => c,
        };
        // the last tick of the range, for the strong forms
        let last = |c: &Cycles| at(c.hi.clone().unwrap_or_else(|| c.lo.clone()));
        Ok(match kw {
            Kw::Nexttime | Kw::Always => every(r, p),
            Kw::SNexttime | Kw::SEventually => not(every(r, not(p))),
            Kw::SAlways => {
                let end = Property::Strong(ticks(last(&r)));
                Property::And(boxed(every(r, p)), boxed(end))
            }
            _ => {
                let end = not(Property::Strong(ticks(last(&r))));
                Property::Or(boxed(not(every(r, not(p)))), boxed(end))
            }
        })
    }

    /// `s.triggered`, `s.matched` (16.13.5-6) if `e` is one, `s` a sequence: a hidden `cover
    /// sequence` of `s` giving its end points (`ConcAssert::endpoint`).
    pub(crate) fn seq_method(&mut self, e: &t::Expr) -> Result<Option<Expr>> {
        let t::ExprKind::Member(base, m) = &e.kind else { return Ok(None) };
        if m != "triggered" && m != "matched" {
            return Ok(None);
        }
        match self.sva_ref(base)? {
            Some((d, _)) if !d.property => {}
            _ => return Ok(None),
        }
        if m == "matched" && self.sva.in_assert == 0 {
            return self.err(e.loc, "`.matched` is only allowed in a sequence");
        }
        self.sva.seq_count += 1;
        let name = format!("$seq{}", self.sva.seq_count);
        let a = t::Assertion {
            label: None,
            kind: t::AssertKind::Cover,
            body: t::AssertBody::Sequence(t::Prop::Expr((**base).clone())),
            action: t::ActionBlock { pass: None, fail: None },
            loc: e.loc,
        };
        // (inside an assertion: lowered as an assertion of its own)
        let gclk = std::mem::take(&mut self.sva.gclk_used);
        let saved = std::mem::replace(&mut self.sva.in_assert, 0);
        let c = self.conc_assert(&a);
        self.sva.in_assert = saved;
        self.sva.gclk_used = gclk;
        let Some(mut c) = c? else { unreachable!("a cover") };
        c.endpoint = Some(name.clone());
        let loc = e.loc;
        let ev = DataType { kind: TypeKind::Event, signed: None, packed: vec![], line: loc };
        let cnt = DataType { kind: TypeKind::Int(IntKw::Int), signed: None, packed: vec![], line: loc };
        let decl = |n: String| Declarator { name: n, dims: vec![], heap: None, inner: vec![], init: None, line: loc };
        self.sva.seq_items.push(Item::Decl(Decl::var(ev, vec![decl(name.clone())], false, loc)));
        self.sva.seq_items.push(Item::Decl(Decl::var(cnt, vec![decl(format!("{name}c"))], false, loc)));
        self.sva.seq_items.push(Item::Assert(Box::new(c)));
        Ok(Some(if m == "triggered" { Expr::new(ExprKind::Hier(vec![name, "triggered".into()]), loc) } else { Expr::new(ExprKind::Matched(name), loc) }))
    }

    /// A sequence.
    fn sva_seq(&mut self, p: &t::Prop) -> Result<Sequence> {
        let loc = prop_loc(p);
        let bs = |l: &mut Self, x: &t::Prop| -> Result<Box<Sequence>> { Ok(boxed(l.sva_seq(x)?)) };
        Ok(match p {
            t::Prop::Expr(e) => {
                if let t::ExprKind::Ident(n) = &e.kind {
                    if let Some(a) = self.sva_actual(n) {
                        return self.sva_caller(|l| match &a.kind {
                            t::ExprKind::Prop(q) => l.sva_seq(q),
                            _ => Ok(Sequence::Bool(l.expr(&a)?)),
                        });
                    }
                }
                if let t::ExprKind::Prop(q) = &e.kind {
                    return self.sva_seq(q);
                }
                match self.sva_ref(e)? {
                    Some((d, _)) if d.property => return self.err(loc, "a property where a sequence is expected"),
                    Some((d, env)) => {
                        let (s, inits) = self.sva_expand(&d, env, |l, body| match body {
                            t::Prop::Clocked(ev, inner) => l.clocked_seq(ev, inner, loc),
                            _ => l.sva_seq(body),
                        })?;
                        if inits.is_empty() {
                            s
                        } else {
                            Sequence::Init(inits, boxed(s))
                        }
                    }
                    None => Sequence::Bool(self.expr(e)?),
                }
            }
            t::Prop::Delay(a, r, b) => {
                let a = match a {
                    Some(a) => Some(bs(self, a)?),
                    None => None,
                };
                Sequence::Delay(a, self.cycles(r)?, bs(self, b)?)
            }
            t::Prop::Repeat(s, kind, r) => {
                let c = match (kind, r) {
                    (t::RepeatKind::Plus, _) => Cycles { lo: num(1), hi: None, unbounded: true },
                    (t::RepeatKind::Consecutive, None) => Cycles { lo: num(0), hi: None, unbounded: true },
                    (_, Some(r)) => self.cycles(r)?,
                    (_, None) => return self.err(loc, "this repetition needs a count"),
                };
                match kind {
                    t::RepeatKind::Consecutive | t::RepeatKind::Plus => Sequence::Repeat(bs(self, s)?, c),
                    t::RepeatKind::Goto | t::RepeatKind::NonConsecutive => {
                        let Sequence::Bool(b) = self.sva_seq(s)? else {
                            return self.err(loc, "a goto or nonconsecutive repetition needs a boolean expression");
                        };
                        if *kind == t::RepeatKind::Goto {
                            Sequence::Goto(b, c)
                        } else {
                            Sequence::NonCons(b, c)
                        }
                    }
                }
            }
            t::Prop::Binary(op, a, b) => match op {
                t::PropOp::Or => Sequence::Or(bs(self, a)?, bs(self, b)?),
                t::PropOp::And => Sequence::And(bs(self, a)?, bs(self, b)?),
                t::PropOp::Intersect => Sequence::Intersect(bs(self, a)?, bs(self, b)?),
                t::PropOp::Within => Sequence::Within(bs(self, a)?, bs(self, b)?),
                t::PropOp::Throughout => {
                    let Sequence::Bool(c) = self.sva_seq(a)? else {
                        return self.err(loc, "the left side of `throughout` must be a boolean expression");
                    };
                    Sequence::Throughout(c, bs(self, b)?)
                }
                _ => return self.err(loc, "a property where a sequence is expected"),
            },
            t::Prop::FirstMatch(s, items) => {
                let s = Sequence::FirstMatch(bs(self, s)?);
                if items.is_empty() {
                    s
                } else {
                    let items = items.iter().map(|it| self.match_item(it)).collect::<Result<Vec<_>>>()?;
                    Sequence::Match(boxed(s), items)
                }
            }
            t::Prop::MatchItems(s, items) => {
                let s = self.sva_seq(s)?;
                let items = items.iter().map(|it| self.match_item(it)).collect::<Result<Vec<_>>>()?;
                Sequence::Match(boxed(s), items)
            }
            t::Prop::Clocked(ev, inner) => return self.clocked_seq(ev, inner, loc),
            _ => return self.err(loc, "a property where a sequence is expected"),
        })
    }

    /// `@(ev) s` inside a sequence: `s` itself under the clock around it, else a sequence
    /// of its own clock.
    fn clocked_seq(&mut self, ev: &t::EventCtl, inner: &t::Prop, loc: t::Loc) -> Result<Sequence> {
        if self.same_clock(ev, loc)? {
            return self.sva_seq(inner);
        }
        let ev = self.event_ctl(ev, loc)?;
        let saved = self.sva.clock_key.replace(crate::dump::event_ctl(&ev));
        let r = self.sva_seq(inner);
        self.sva.clock_key = saved;
        Ok(Sequence::Clocked(ev, Box::new(r?)))
    }

    /// `@(ev) p` inside a property: `p` itself under the clock around it, else a property
    /// of its own clock (16.13.2).
    fn clocked_prop(&mut self, ev: &t::EventCtl, inner: &t::Prop, loc: t::Loc) -> Result<Property> {
        if self.same_clock(ev, loc)? {
            return self.sva_prop(inner);
        }
        let ev = self.event_ctl(ev, loc)?;
        let saved = self.sva.clock_key.replace(crate::dump::event_ctl(&ev));
        let r = self.sva_prop(inner);
        self.sva.clock_key = saved;
        Ok(Property::Clocked(ev, Box::new(r?)))
    }

    /// A cycle count or range (`##[a:b]`, `[*a:$]`).
    fn cycles(&mut self, r: &t::CycleRange) -> Result<Cycles> {
        Ok(match r {
            t::CycleRange::One(e) => Cycles { lo: self.expr(e)?, hi: None, unbounded: false },
            t::CycleRange::Range(a, b) if matches!(b.kind, t::ExprKind::Dollar) => Cycles { lo: self.expr(a)?, hi: None, unbounded: true },
            t::CycleRange::Range(a, b) => Cycles { lo: self.expr(a)?, hi: Some(self.expr(b)?), unbounded: false },
        })
    }
}

impl Lower {
    /// A sampled value function with a clocking event (IEEE 1800-2017 16.9.3): `$past(e, n,
    /// g, ev)` is the sampled value of `e` at the n-th tick of `ev` strictly before the
    /// current time step (counting the ticks where `g` is true), the value change functions
    /// compare `$sampled(e)` with `$past(e, 1, , ev)`. In an assertion of that clock: as
    /// without it. Elsewhere, hidden registers shifted at each tick, read sampled: their
    /// value from before the time step is the one from before its tick.
    pub(crate) fn clocked_sampled(&mut self, name: &str, args: &[t::Arg], loc: t::Loc) -> Result<Expr> {
        let past = name == "$past";
        if !past && !matches!(name, "$rose" | "$fell" | "$stable" | "$changed") {
            return self.err(loc, format!("{name} takes no clocking event"));
        }
        let mut pos = Vec::new();
        for a in args {
            let t::Arg::Pos(x) = a else { return self.err(loc, format!("{name} takes no named arguments")) };
            pos.push(x.as_ref());
        }
        let last = if past { 3 } else { 1 };
        let is_ev = |x: Option<&t::Expr>| matches!(x, Some(t::Expr { kind: t::ExprKind::EventArg(_), .. }));
        if pos.len() != last + 1 || pos[..last].iter().any(|x| is_ev(*x)) {
            return self.err(loc, format!("the clocking event of {name} is its argument {}", last + 1));
        }
        let Some(t::Expr { kind: t::ExprKind::EventArg(ev), .. }) = pos[last] else { unreachable!("checked") };
        let Some(x) = pos[0] else { return self.err(loc, format!("{name} needs an argument")) };
        let ticks = pos.get(1).copied().flatten().filter(|_| past);
        let gate = pos.get(2).copied().flatten().filter(|_| past);
        if self.sva.in_assert > 0 {
            if !self.same_clock(ev, loc)? {
                return self.unsupported(loc, &format!("{name} with a clocking event other than its assertion's"));
            }
            let mut a = vec![self.expr(x)?];
            if ticks.is_some() || gate.is_some() {
                a.push(match ticks {
                    Some(n) => self.expr(n)?,
                    None => num(1),
                });
            }
            if let Some(g) = gate {
                a.push(self.expr(g)?);
            }
            return Ok(ExprKind::SysCall(name.into(), a).into());
        }
        let ev = self.event_ctl(ev, loc)?;
        let e = self.expr(x)?;
        let n = match ticks {
            Some(n) => self.expr(n)?,
            None => num(1),
        };
        let g = gate.map(|g| self.expr(g)).transpose()?;
        self.sva.seq_count += 1;
        let k = self.sva.seq_count;
        let id = |s: &str| -> Expr { ExprKind::Ident(format!("$svf{k}{s}")).into() };
        let bin = |op, a: Expr, b: Expr| -> Expr { ExprKind::Binary(op, Box::new(a), Box::new(b)).into() };
        let idx = |a: Expr, i: Expr| -> Expr { ExprKind::Index(Box::new(a), Box::new(i)).into() };
        let sampled = |v: Expr| -> Expr { ExprKind::SysCall("$sampled".into(), vec![v]).into() };
        let set = |l: Expr, r: Expr| Stmt::Assign { lhs: l, rhs: r, nonblocking: false, timing: None, line: loc };
        let last_i = bin(BinOp::Sub, n, num(1));
        // the registers: `[0]` the value at the latest tick, `[n-1]` at the n-th latest
        let ty = DataType { kind: TypeKind::TypeOf(Box::new(e.clone())), signed: None, packed: vec![], line: loc };
        let regs = Declarator { name: format!("$svf{k}r"), dims: vec![(num(0), last_i.clone())], heap: None, inner: vec![], init: None, line: loc };
        let int = DataType { kind: TypeKind::Int(IntKw::Int), signed: None, packed: vec![], line: loc };
        let iv = Declarator { name: format!("$svf{k}i"), dims: vec![], heap: None, inner: vec![], init: None, line: loc };
        self.sva.seq_items.push(Item::Decl(Decl::var(ty, vec![regs], false, loc)));
        self.sva.seq_items.push(Item::Decl(Decl::var(int, vec![iv], false, loc)));
        let shift = Stmt::For {
            init: Box::new(set(id("i"), last_i.clone())),
            cond: bin(BinOp::Gt, id("i"), num(0)),
            step: Box::new(set(id("i"), bin(BinOp::Sub, id("i"), num(1)))),
            body: Box::new(set(idx(id("r"), id("i")), idx(id("r"), bin(BinOp::Sub, id("i"), num(1))))),
            line: loc,
        };
        let body = Stmt::Block { name: None, decls: vec![], imports: vec![], params: vec![], typedefs: vec![], stmts: vec![shift, set(idx(id("r"), num(0)), sampled(e.clone()))], fork: None };
        let body = match g {
            Some(g) => Stmt::If { cond: sampled(g), then_s: Box::new(body), else_s: None, line: loc },
            None => body,
        };
        self.sva.seq_items.push(Item::Process { kind: ProcKind::Always, body: Stmt::Timed { timing: Timing::Event(ev), body: Box::new(body), line: loc }, line: loc });
        let pv = sampled(idx(id("r"), last_i));
        if past {
            return Ok(pv);
        }
        let bit = |d: &str| -> Expr { ExprKind::Num(Number { size: Some(1), signed: false, base: 2, based: true, digits: d.into(), fill: false }).into() };
        let lsb = |v: Expr| bin(BinOp::And, v, bit("1"));
        let now = sampled(e);
        Ok(match name {
            // (on the least significant bit: from not 1 to 1, from not 0 to 0)
            "$rose" | "$fell" => {
                let d = if name == "$rose" { "1" } else { "0" };
                bin(BinOp::LAnd, bin(BinOp::CaseEq, lsb(now), bit(d)), bin(BinOp::CaseNe, lsb(pv), bit(d)))
            }
            "$stable" => bin(BinOp::CaseEq, now, pv),
            _ => bin(BinOp::CaseNe, now, pv),
        })
    }
}

/// The leading clocks of a property all of whose parts have a clock of their own (None: a
/// part has none).
fn leading_clocks(p: &Property) -> Option<Vec<EventCtl>> {
    fn seq(s: &Sequence) -> Option<Vec<EventCtl>> {
        match s {
            Sequence::Clocked(ev, _) => Some(vec![ev.clone()]),
            Sequence::Delay(Some(x), ..) | Sequence::Match(x, _) | Sequence::Init(_, x) => seq(x),
            _ => None,
        }
    }
    match p {
        Property::Clocked(ev, _) => Some(vec![ev.clone()]),
        Property::Seq(s) | Property::Strong(s) | Property::Implies { ante: s, .. } => seq(s),
        Property::Not(a) | Property::Init(_, a) | Property::Abort { prop: a, .. } => leading_clocks(a),
        Property::And(a, b) | Property::Or(a, b) => {
            let mut v = leading_clocks(a)?;
            v.extend(leading_clocks(b)?);
            Some(v)
        }
        Property::If(..) => None,
    }
}

/// An unsized decimal constant.
fn num(v: u64) -> Expr {
    ExprKind::Num(dec(v)).into()
}

/// A location of a property for messages: its first expression's.
pub(crate) fn prop_loc(p: &t::Prop) -> t::Loc {
    match p {
        t::Prop::Expr(e) | t::Prop::If(e, ..) | t::Prop::Case(e, _) | t::Prop::Abort(_, e, _) | t::Prop::DisableIff(e, _) => e.loc,
        t::Prop::MatchItems(a, _) | t::Prop::Repeat(a, ..) | t::Prop::Binary(_, a, _) | t::Prop::Not(a) | t::Prop::Strength(_, a) | t::Prop::Unary(.., a) | t::Prop::FirstMatch(a, _) | t::Prop::Clocked(_, a) => prop_loc(a),
        t::Prop::Delay(Some(a), ..) => prop_loc(a),
        t::Prop::Delay(None, r, _) => match r {
            t::CycleRange::One(e) | t::CycleRange::Range(e, _) => e.loc,
        },
    }
}

/// `e` with each name `q` accepts (and calls of such names) qualified with package `pkg`.
fn qualify(e: &t::Expr, pkg: &str, q: &dyn Fn(&str) -> bool) -> t::Expr {
    let r = |x: &t::Expr| Box::new(qualify(x, pkg, q));
    let args = |v: &[t::Arg]| -> Vec<t::Arg> {
        v.iter()
            .map(|a| match a {
                t::Arg::Pos(Some(x)) => t::Arg::Pos(Some(qualify(x, pkg, q))),
                t::Arg::Named(n, Some(x)) => t::Arg::Named(n.clone(), Some(qualify(x, pkg, q))),
                other => other.clone(),
            })
            .collect()
    };
    let k = match &e.kind {
        t::ExprKind::Ident(n) if q(n) => {
            t::ExprKind::Scoped(Box::new(t::Name { scopes: vec![t::NamePart { name: pkg.to_string(), params: None }], name: n.clone(), params: None, loc: e.loc }))
        }
        t::ExprKind::Unary(op, a) => t::ExprKind::Unary(*op, r(a)),
        t::ExprKind::Binary(op, a, c) => t::ExprKind::Binary(*op, r(a), r(c)),
        t::ExprKind::Cond(a, c, d) => t::ExprKind::Cond(r(a), r(c), r(d)),
        t::ExprKind::Index(a, i) => t::ExprKind::Index(r(a), r(i)),
        t::ExprKind::Range(a, k, x, y) => t::ExprKind::Range(r(a), *k, r(x), r(y)),
        t::ExprKind::Member(a, m) => t::ExprKind::Member(r(a), m.clone()),
        t::ExprKind::Concat(v) => t::ExprKind::Concat(v.iter().map(|x| qualify(x, pkg, q)).collect()),
        t::ExprKind::Repl(n, v) => t::ExprKind::Repl(r(n), v.iter().map(|x| qualify(x, pkg, q)).collect()),
        t::ExprKind::SysCall { name, args: a, parens } => t::ExprKind::SysCall { name: name.clone(), args: args(a), parens: *parens },
        t::ExprKind::Call { func, args: a, parens, with_: None } => t::ExprKind::Call { func: r(func), args: args(a), parens: *parens, with_: None },
        t::ExprKind::Cast(c, a) => t::ExprKind::Cast(c.clone(), r(a)),
        t::ExprKind::Inside(a, v) => t::ExprKind::Inside(r(a), v.clone()),
        _ => return e.clone(),
    };
    t::Expr::new(k, e.loc)
}
