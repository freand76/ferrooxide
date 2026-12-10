//! Concurrent assertions (IEEE 1800-2017 16): a property becomes automata over the ticks of
//! its clock (`rt::assert`) and a process that, at each tick, evaluates the boolean leaves on
//! sampled values, steps the assertion and runs the action blocks in the Reactive region.
//!
//! Sampled values (16.5.1) are copies of the signals the leaves read, made before each time
//! step (`Program::samples`); a leaf reads the copy (`$smp<s>`). `$past` is a chain of
//! registers shifted at each tick; `$rose`, `$fell`, `$stable` and `$changed` compare the
//! sampled value with `$past`. `disable iff` reads current values: a second process ends the
//! running attempts when it becomes true, and no attempt starts at a tick where it is.
//!
//! Local variables (16.10) are hidden variables that hold the frame being evaluated: with
//! them, the process loops over the frames the step asks for, evaluating the leaves and the
//! values that match items assign or pass to calls, until the step completes. Within one
//! transition, a read of a local variable assigned before it in the same tick reads the
//! assigned value (`subst_edge`).
//!
//! A procedural assertion (16.14.6) queues an attempt where the procedure reaches it, with
//! the values of the automatic variables it reads, which it reads as local variables. A
//! hidden `cover sequence` gives the end points of a sequence for `.triggered`/`.matched`
//! in the Observed region; assertions reading them step in the Reactive region. Running
//! attempts that can fail when simulation ends (strong sequences) end in a `final`
//! process.

use crate::*;
use ferrooxide_rt::assert::{Act, AssertDef, Edge, Lit, Nfa, Part, PropDef};
use std::collections::{HashMap, VecDeque};

/// The most states an assertion's automata may have.
const MAX_STATES: usize = 1 << 16;

/// A sequence being built: its automaton and whether it matches the empty sequence.
#[derive(Clone)]
struct Frag {
    /// its automaton
    nfa: Nfa,
    /// it matches the empty sequence
    empty: bool,
}

/// An edge without actions.
fn edge(cond: Vec<Lit>, to: u32) -> Edge {
    Edge { cond, acts: Vec::new(), to }
}

impl Frag {
    /// The number of states.
    fn n(&self) -> u32 {
        self.nfa.accept.len() as u32
    }

    /// No tick, the empty match.
    fn empty() -> Frag {
        Frag { nfa: Nfa::default(), empty: true }
    }

    /// One tick whose leaves satisfy `cond`.
    fn tick(cond: Vec<Lit>) -> Frag {
        Frag { nfa: Nfa { start: vec![0], accept: vec![false, true], trans: vec![vec![edge(cond, 1)], vec![]] }, empty: false }
    }

    /// The transitions of the first tick, moved by `off` states.
    fn firsts(&self, off: u32) -> Vec<Edge> {
        self.nfa.start.iter().flat_map(|&s| self.nfa.trans[s as usize].iter().map(move |e| Edge { to: e.to + off, ..e.clone() })).collect()
    }

    /// `b`'s states after `a`'s: (a's automaton with room for b, the offset of b's states).
    fn joined(a: &Frag, b: &Frag) -> (Nfa, u32) {
        let off = a.n();
        let mut n = a.nfa.clone();
        n.accept.extend(b.nfa.accept.iter().copied());
        n.trans.extend(b.nfa.trans.iter().map(|ts| ts.iter().map(|e| Edge { to: e.to + off, ..e.clone() }).collect::<Vec<_>>()));
        (n, off)
    }

    /// `a or b`
    fn or(a: &Frag, b: &Frag) -> Frag {
        let (mut n, off) = Frag::joined(a, b);
        n.start.extend(b.nfa.start.iter().map(|s| s + off));
        Frag { nfa: n, empty: a.empty || b.empty }
    }

    /// `a ##1 b`
    fn concat(a: &Frag, b: &Frag) -> Frag {
        let (mut n, off) = Frag::joined(a, b);
        let firsts = b.firsts(off);
        for s in 0..a.n() as usize {
            if a.nfa.accept[s] {
                n.trans[s].extend(firsts.iter().cloned());
                n.accept[s] = b.empty;
            }
        }
        // (`empty ##1 b` is b)
        if a.empty {
            n.start.extend(b.nfa.start.iter().map(|s| s + off));
        }
        Frag { nfa: n, empty: a.empty && b.empty }
    }

    /// `a[*0:$]`
    fn star(a: &Frag) -> Frag {
        let mut n = a.nfa.clone();
        let firsts = a.firsts(0);
        for s in 0..a.n() as usize {
            if a.nfa.accept[s] {
                n.trans[s].extend(firsts.iter().cloned());
            }
        }
        Frag { nfa: n, empty: true }
    }

    /// `a intersect b`: both match, of the same length (the actions of both, a's first)
    fn intersect(a: &Frag, b: &Frag) -> Frag {
        let mut ids: HashMap<(u32, u32), u32> = HashMap::new();
        let mut q = VecDeque::new();
        let mut n = Nfa::default();
        let mut id = |p: (u32, u32), n: &mut Nfa, q: &mut VecDeque<(u32, u32)>| -> u32 {
            *ids.entry(p).or_insert_with(|| {
                n.accept.push(a.nfa.accept[p.0 as usize] && b.nfa.accept[p.1 as usize]);
                n.trans.push(Vec::new());
                q.push_back(p);
                n.accept.len() as u32 - 1
            })
        };
        for &x in &a.nfa.start {
            for &y in &b.nfa.start {
                let s = id((x, y), &mut n, &mut q);
                n.start.push(s);
            }
        }
        while let Some((x, y)) = q.pop_front() {
            let from = id((x, y), &mut n, &mut q);
            for e1 in &a.nfa.trans[x as usize] {
                for e2 in &b.nfa.trans[y as usize] {
                    if let Some(c) = and_cond(&e1.cond, &e2.cond) {
                        let to = id((e1.to, e2.to), &mut n, &mut q);
                        let acts = e1.acts.iter().chain(&e2.acts).copied().collect();
                        n.trans[from as usize].push(Edge { cond: c, acts, to });
                    }
                }
            }
        }
        Frag { nfa: n, empty: a.empty && b.empty }
    }

    /// Without the states that are not reachable or cannot reach a match (so that an attempt
    /// ends as soon as it cannot match any more).
    fn prune(self) -> Frag {
        let n = self.n() as usize;
        let mut fwd = vec![false; n];
        let mut q: VecDeque<u32> = self.nfa.start.iter().copied().collect();
        for &s in &self.nfa.start {
            fwd[s as usize] = true;
        }
        while let Some(s) = q.pop_front() {
            for e in &self.nfa.trans[s as usize] {
                if !fwd[e.to as usize] {
                    fwd[e.to as usize] = true;
                    q.push_back(e.to);
                }
            }
        }
        let mut back = self.nfa.accept.clone();
        loop {
            let mut changed = false;
            for s in 0..n {
                if !back[s] && self.nfa.trans[s].iter().any(|e| back[e.to as usize]) {
                    back[s] = true;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let keep: Vec<bool> = (0..n).map(|s| fwd[s] && back[s]).collect();
        let mut map = vec![u32::MAX; n];
        let mut k = 0;
        for s in 0..n {
            if keep[s] {
                map[s] = k;
                k += 1;
            }
        }
        let mut out = Nfa::default();
        for s in 0..n {
            if keep[s] {
                out.accept.push(self.nfa.accept[s]);
                out.trans.push(self.nfa.trans[s].iter().filter(|e| keep[e.to as usize]).map(|e| Edge { to: map[e.to as usize], ..e.clone() }).collect());
            }
        }
        out.start = self.nfa.start.iter().filter(|s| keep[**s as usize]).map(|s| map[*s as usize]).collect();
        Frag { nfa: out, empty: self.empty }
    }
}

/// The 1-bit constant `d`.
fn bit_expr(d: &str) -> Expr {
    ExprKind::Num(Number { size: Some(1), signed: false, base: 2, based: true, digits: d.into(), fill: false }).into()
}

/// The conjunction of two conditions (None: contradictory).
fn and_cond(a: &[Lit], b: &[Lit]) -> Option<Vec<Lit>> {
    let mut c = a.to_vec();
    for &(l, pos) in b {
        match c.iter().find(|x| x.0 == l) {
            Some(x) if x.1 != pos => return None,
            Some(_) => {}
            None => c.push((l, pos)),
        }
    }
    c.sort_unstable();
    Some(c)
}

/// A value that actions use (`AssertDef::values`).
struct Value {
    /// the expression (on values, before sampling)
    src: Expr,
    /// its hidden variable
    var: String,
    /// the expression on sampled values
    sampled: Expr,
}

/// An assertion being compiled: its leaves (on sampled values) and automata.
#[derive(Default)]
struct Build {
    /// the boolean leaves, evaluated at each tick
    leaves: Vec<Expr>,
    /// the expression of each leaf before sampling (None: a leaf of a clock), for leaves
    /// that read local variables assigned in the same tick (`subst_edge`)
    leaf_src: Vec<Option<Expr>>,
    /// the local variables: hidden variable names and signals
    locals: Vec<(String, u32)>,
    /// the values of actions, and their indexes by text
    values: Vec<Value>,
    /// the index of each value by its text
    value_keys: HashMap<String, u32>,
    /// the subroutine calls of match items: the statement (arguments not replaced yet) and
    /// per argument (`call_args`) its value, if it is replaced by one
    calls: Vec<(Stmt, Vec<Option<u32>>)>,
    /// the index of each leaf by its text (one leaf per distinct expression)
    keys: HashMap<String, u32>,
    /// `$past` registers shifted at each tick (several clocks: of the clock, an index into
    /// `clocks`): (value, registers newest first, clock)
    pasts: Vec<(Expr, Vec<String>, Option<usize>)>,
    /// `.matched` leaves: (the counter of the end points, the hidden variable with its value
    /// at the last tick of the clock, that clock as in `pasts`)
    matched: Vec<(String, String, Option<usize>)>,
    /// the leaves read values set at this tick (`.triggered`, `.matched`): the assertion
    /// steps in the Reactive region
    late: bool,
    /// the conditions of asynchronous aborts (`PropDef::Abort` keys), which a process of
    /// their own watches between the ticks
    aborts: Vec<Expr>,
    /// the assertion as the simulator steps it
    def: AssertDef,
    /// the assertion reads `$future` values: each tick evaluates the attempt of the tick
    /// before, signals reading their values of one tick ago (1) and `$future` the current
    /// ones (0)
    shift: u32,
    /// a multiclocked sequence: the clocks (by text) and the leaves telling that they ticked
    /// (the first is the assertion's clock)
    clocks: Vec<(String, EventCtl, u32)>,
    /// a multiclocked sequence: the leaf of the clock of the ticks being built
    cur: Option<u32>,
    /// the assertion's index in `Program::asserts`
    id: u32,
}

impl Build {
    /// The clock of the ticks being built, as an index into `clocks` (None: one clock).
    fn clock_index(&self) -> Option<usize> {
        let c = self.cur?;
        self.clocks.iter().position(|k| k.2 == c)
    }

    /// One tick whose leaves satisfy `cond`, on the current clock.
    fn tick(&self, mut cond: Vec<Lit>) -> Frag {
        if let Some(c) = self.cur {
            cond.push((c, true));
        }
        Frag::tick(cond)
    }
}

/// Sequence `s` has a clock of its own somewhere.
fn seq_clocked(s: &Sequence) -> bool {
    match s {
        Sequence::Clocked(..) => true,
        Sequence::Bool(_) | Sequence::Goto(..) | Sequence::NonCons(..) => false,
        Sequence::Delay(x, _, y) => x.as_deref().is_some_and(seq_clocked) || seq_clocked(y),
        Sequence::Repeat(x, _) | Sequence::Throughout(_, x) | Sequence::Match(x, _) | Sequence::Init(_, x) | Sequence::FirstMatch(x) => seq_clocked(x),
        Sequence::Or(x, y) | Sequence::And(x, y) | Sequence::Intersect(x, y) | Sequence::Within(x, y) => seq_clocked(x) || seq_clocked(y),
    }
}

/// Sequence `s` begins with a clock of its own.
fn seq_starts_clocked(s: &Sequence) -> bool {
    match s {
        Sequence::Clocked(..) => true,
        Sequence::Delay(Some(x), ..) | Sequence::Match(x, _) | Sequence::Init(_, x) => seq_starts_clocked(x),
        _ => false,
    }
}

/// Property `p` has a sequence with a clock of its own.
fn prop_clocked(p: &Property) -> bool {
    match p {
        Property::Seq(s) | Property::Strong(s) => seq_clocked(s),
        Property::Implies { ante, cons, .. } => seq_clocked(ante) || prop_clocked(cons),
        Property::Not(a) | Property::Init(_, a) | Property::Abort { prop: a, .. } => prop_clocked(a),
        Property::And(x, y) | Property::Or(x, y) => prop_clocked(x) || prop_clocked(y),
        Property::If(_, x, y) => prop_clocked(x) || y.as_deref().is_some_and(prop_clocked),
        Property::Clocked(..) => true,
    }
}

/// Whether property `p` (negated if `!pos`) can fail when simulation ends with an attempt
/// running (`rt::assert` `finish`): a strong sequence, a weak one negated, an implication
/// negated.
fn fails_at_end(p: &Property, pos: bool) -> bool {
    match p {
        Property::Seq(_) => !pos,
        Property::Strong(_) => pos,
        Property::Not(a) => fails_at_end(a, !pos),
        Property::And(x, y) | Property::Or(x, y) => fails_at_end(x, pos) || fails_at_end(y, pos),
        Property::Implies { cons, .. } => !pos || fails_at_end(cons, pos),
        Property::If(_, x, y) => fails_at_end(x, pos) || y.as_deref().is_some_and(|y| fails_at_end(y, pos)),
        Property::Clocked(_, a) | Property::Init(_, a) | Property::Abort { prop: a, .. } => fails_at_end(a, pos),
    }
}

/// `e` with the hidden variables of local variables in `m` replaced by their values.
fn subst(e: &Expr, m: &HashMap<String, Expr>) -> Expr {
    if let ExprKind::Ident(n) = &e.kind {
        if let Some(v) = m.get(n) {
            return v.clone();
        }
    }
    let mut out = e.clone();
    out.for_each_child_mut(&mut |c| *c = subst(c, m));
    out
}

/// Whether `e` names one of `names` (by `Ident`).
fn mentions(e: &Expr, names: &dyn Fn(&str) -> bool) -> bool {
    if let ExprKind::Ident(n) = &e.kind {
        if names(n) {
            return true;
        }
    }
    let mut found = false;
    e.for_each_child(&mut |c| found = found || mentions(c, names));
    found
}

/// The arguments of the subroutine call of statement `st` (a match item), the format
/// string of a system task not among them (None: not a call).
fn call_args(st: &mut Stmt) -> Option<Vec<&mut Expr>> {
    let v: Vec<&mut Expr> = match st {
        Stmt::SysTask { args, .. } => args.iter_mut().flatten().collect(),
        Stmt::TaskCall { args, .. } => args.iter_mut().collect(),
        Stmt::Discard { e, .. } => match &mut e.kind {
            ExprKind::Call(_, a) | ExprKind::SysCall(_, a) | ExprKind::MethodCall(_, _, a) => a.iter_mut().collect(),
            _ => return None,
        },
        _ => return None,
    };
    Some(v.into_iter().filter(|e| !matches!(e.kind, ExprKind::Str(_))).collect())
}

/// `first_match` of `f` as region `k` (`rt::assert`): a start state of its own whose
/// transitions enter the region, and the transitions that end a match copied to a final
/// state, leaving the region.
fn first_match_frag(f: Frag, k: u32) -> Frag {
    let mut n = f.nfa.clone();
    let old = n.states();
    let fin = old as u32;
    n.accept.push(true);
    n.trans.push(Vec::new());
    for s in 0..old {
        for e in &f.nfa.trans[s] {
            if f.nfa.accept[e.to as usize] {
                let mut acts = e.acts.clone();
                acts.push(Act::FmExit(k));
                n.trans[s].push(Edge { cond: e.cond.clone(), acts, to: fin });
            }
        }
    }
    n.accept[..old].fill(false);
    let s0 = n.states() as u32;
    let mut enter = Vec::new();
    for &st in &n.start {
        for e in &n.trans[st as usize] {
            let mut acts = vec![Act::FmEnter(k)];
            acts.extend(e.acts.iter().copied());
            enter.push(Edge { cond: e.cond.clone(), acts, to: e.to });
        }
    }
    n.accept.push(false);
    n.trans.push(enter);
    n.start = vec![s0];
    Frag { nfa: n, empty: false }.prune()
}

/// Automaton `n` of a multiclocked sequence (each transition needs a tick of its clock, a
/// leaf of `clocks`) stepped at every tick of any clock: a state waits for its clocks
/// (another state per clock where the state matches or has transitions of several clocks,
/// so that waiting matches no more).
fn wait_on_clocks(mut n: Nfa, clocks: &[u32]) -> Nfa {
    for s in 0..n.states() {
        let mut groups: Vec<(u32, Vec<Edge>)> = Vec::new();
        for e in &n.trans[s] {
            let k = e.cond.iter().find(|(l, pos)| *pos && clocks.contains(l)).map_or(u32::MAX, |x| x.0);
            match groups.iter_mut().find(|g| g.0 == k) {
                Some(g) => g.1.push(e.clone()),
                None => groups.push((k, vec![e.clone()])),
            }
        }
        let alone = groups.len() == 1 && !n.accept[s];
        for (k, ts) in groups {
            if k == u32::MAX {
                continue;
            }
            let w = if alone {
                s as u32
            } else {
                let w = n.states() as u32;
                n.accept.push(false);
                n.trans.push(ts);
                n.trans[w as usize].push(edge(vec![(k, false)], w));
                w
            };
            n.trans[s].push(edge(vec![(k, false)], w));
        }
    }
    n
}

impl<'a> Compiler<'a> {
    /// A concurrent assertion in scope `sid`: its definition and processes.
    pub(crate) fn assertion(&mut self, a: &ConcAssert, sid: usize) -> R<()> {
        self.line = a.line;
        // (a procedural assertion has its index already, and the variables it captures)
        let (id, captures) = match self.code.proc_asserts.remove(&(a as *const ConcAssert)) {
            Some(x) => x,
            None => {
                self.prog.asserts.push(AssertDef::default());
                (self.prog.asserts.len() as u32 - 1, Vec::new())
            }
        };
        let mut b = Build { shift: u32::from(format!("{:?}", a.prop).contains("\"$future\"")), id, ..Build::default() };
        let future = b.shift > 0;
        // the local variables (16.10): their hidden variables, of integral types
        for n in &a.locals {
            let Some(Sym::Sig(s)) = self.lookup(n, sid) else { return self.err(format!("local variable '{n}' not found")) };
            if !matches!(self.sig_type(s), types::Type::Vec { .. }) {
                return self.unsupported("a local variable of a type that is not integral");
            }
            b.locals.push((n.clone(), s));
        }
        // the captured automatic variables: local variables set when the attempt is queued
        for (n, s) in &captures {
            b.def.captures.push(b.locals.len() as u32);
            b.locals.push((n.clone(), *s));
        }
        // (several clocks: the assertion steps at each tick of any of them)
        let multi = prop_clocked(&a.prop);
        if multi {
            if future {
                return self.unsupported("$future_gclk in a multiclocked sequence");
            }
            b.cur = Some(self.clock_leaf(&a.clock, &mut b, sid)?);
        }
        let top = self.prop_def(&a.prop, &mut b, sid)?;
        debug_assert_eq!(top as usize, b.def.props.len() - 1);
        b.def.cover = a.kind == AssertKind::Cover;
        b.def.all_matches = a.kind == AssertKind::CoverSeq;
        b.def.queued = a.procedural;
        b.def.outcomes = !captures.is_empty() && !(matches!(a.pass, Stmt::Null) && matches!(a.fail, Stmt::Null));
        // the numbers of passes and failures of a tick (for the action blocks)
        let counter = |c: &mut Self, what: &str| -> R<(String, u32)> {
            let name = format!("$assert{id}{what}");
            let full = format!("{}.{name}", c.scopes[sid].name);
            let s = c.new_var(full, 32, false);
            c.prog.names.pop();
            c.scopes[sid].syms.insert(name.clone(), Sym::Sig(s));
            Ok((name, c.sig(s).slot))
        };
        let (pass_n, pass_slot) = counter(self, "pass")?;
        let (fail_n, fail_slot) = counter(self, "fail")?;
        let (calls_n, calls_slot) = if b.calls.is_empty() { (String::new(), NONE) } else { counter(self, "calls")? };
        b.def.counts = [pass_slot, fail_slot, calls_slot];
        // frames: the local variables' words; unassigned, the type's default (x, or 0 for
        // 2-state types); then the tokens of the `first_match` regions
        let mut off = 0;
        for &(_, s) in &b.locals {
            let (slot, w) = (self.sig(s).slot, self.sig(s).width);
            let n = rt::nw(w);
            let words = 2 * n as u32;
            b.def.locals.push(Part { slot, off, words });
            let two = self.sigs.two_state.contains(&s);
            let top = |i: usize| if i + 1 == n { rt::tmask(w) } else { !0 };
            b.def.init_frame.extend((0..n).map(|i| if two { 0 } else { top(i) }));
            b.def.init_frame.extend((0..n).map(|i| if two { 0 } else { top(i) }));
            off += words;
        }
        b.def.init_frame.extend((0..b.def.regions).map(|_| 0));
        let mut off = 0;
        for v in &b.values {
            let Some(Sym::Sig(s)) = self.lookup(&v.var, sid) else { unreachable!("declared by `value`") };
            let words = 2 * rt::nw(self.sig(s).width) as u32;
            b.def.values.push(Part { slot: self.sig(s).slot, off, words });
            off += words;
        }
        b.def.calls = b.calls.iter().map(|c| c.1.iter().flatten().copied().collect()).collect();
        b.def.make_instant();
        self.prog.asserts[id as usize] = std::mem::take(&mut b.def);
        let name = self.scopes[sid].name.clone();
        self.begin_proc(name.clone(), ProcClass::Normal);
        let top_pc = self.here();
        let clock = if multi {
            let mut all = Vec::new();
            for (_, ev, _) in &b.clocks {
                let EventCtl::List(items) = ev else { return self.unsupported("`@*` as a clock") };
                all.extend(items.iter().cloned());
            }
            EventCtl::List(all)
        } else {
            a.clock.clone()
        };
        self.stmt(&Stmt::Timed { timing: Timing::Event(clock), body: Box::new(Stmt::Null), line: a.line }, sid)?;
        // (in a procedure: after the procedure has run, on the sampled values; several
        // clocks: once all that tick in the time step have; reading end points of sequences:
        // after those were found)
        let late = a.procedural || multi || b.late;
        if late {
            self.emit(Instr::Assert(rt::AssertOp::Reactive));
        } else if a.endpoint.is_some() {
            self.emit(Instr::Assert(rt::AssertOp::Observed));
        }
        // (with `$future` values: no attempt at the first tick, it ends at the second)
        let mut first = None;
        if future {
            let (started, _) = counter(self, "started")?;
            let (c, cw) = self.truth(&ExprKind::Ident(started.clone()).into(), sid)?;
            first = Some((self.emit(Instr::Jz { c, w: cw, to: 0 }), started));
        }
        // `disable iff` true at the tick: no attempt starts, the running ones end (no
        // passes or failures; the sampled value functions go on)
        let mut skip = None;
        if let Some(d) = &a.disable {
            let named = self.named(d, sid);
            let d: &Expr = &named;
            let (c, cw) = self.truth(d, sid)?;
            let j = self.emit(Instr::Jz { c, w: cw, to: 0 });
            self.emit(Instr::Assert(rt::AssertOp::Disable { id }));
            let z = self.const_slot(&Const::zero(32));
            self.emit(Instr::Copy { d: pass_slot, s: z, w: 32 });
            self.emit(Instr::Copy { d: fail_slot, s: z, w: 32 });
            skip = Some(self.emit(Instr::Jmp { to: 0 }));
            let here = self.here();
            self.patch(j, here);
        }
        let flag = |k: usize| -> Expr { ExprKind::Ident(format!("$assert{id}clk{k}")).into() };
        let set = |l: Expr, r: Expr| Stmt::Assign { lhs: l, rhs: r, nonblocking: false, timing: None, line: a.line };
        let ident = |n: &str| -> Expr { ExprKind::Ident(n.to_string()).into() };
        // (several clocks: attempts start at the ticks of the first)
        let start = match (&a.start, multi) {
            (Some(v), true) => Some(ExprKind::Binary(BinOp::LAnd, Box::new(v.clone()), Box::new(flag(0))).into()),
            (Some(v), false) => Some(v.clone()),
            (None, true) => Some(flag(0)),
            (None, false) => None,
        };
        let start = match &start {
            Some(v) => self.expr(v, sid, 1, false)?,
            None => NONE,
        };
        let n = b.leaves.len() as u32;
        if b.locals.is_empty() {
            let leaves = self.assert_eval(&b, sid, a.line)?;
            self.emit(Instr::Assert(rt::AssertOp::Tick { id, leaves, n, start }));
        } else {
            // step; while it needs frames evaluated: evaluate them, step again
            let (done_n, done) = counter(self, "done")?;
            let (got_n, got) = counter(self, "got")?;
            self.emit(Instr::Assert(rt::AssertOp::Begin { id, start }));
            let again = self.here();
            self.emit(Instr::Assert(rt::AssertOp::Run { id, done }));
            let (c, cw) = self.truth(&ExprKind::Ident(done_n).into(), sid)?;
            let to_eval = self.emit(Instr::Jz { c, w: cw, to: 0 });
            let over = self.emit(Instr::Jmp { to: 0 });
            let eval = self.here();
            self.patch(to_eval, eval);
            self.emit(Instr::Assert(rt::AssertOp::Next { id, got }));
            let (c, cw) = self.truth(&ExprKind::Ident(got_n).into(), sid)?;
            self.emit(Instr::Jz { c, w: cw, to: again });
            let leaves = self.assert_eval(&b, sid, a.line)?;
            self.emit(Instr::Assert(rt::AssertOp::Feed { id, leaves, n }));
            self.emit(Instr::Jmp { to: eval });
            let here = self.here();
            self.patch(over, here);
        }
        // the end points of a sequence (`.triggered`, `.matched`): before the Reactive region
        if let Some(e) = &a.endpoint {
            let one = ExprKind::Num(Number { size: None, signed: false, base: 10, based: false, digits: "1".into(), fill: false });
            let count = format!("{e}c");
            let inc = set(ident(&count), ExprKind::Binary(BinOp::Add, Box::new(ident(&count)), Box::new(one.into())).into());
            let trig = Stmt::Trigger { target: ident(e), nonblocking: false, line: a.line };
            let body = Stmt::Block { name: None, decls: vec![], imports: vec![], params: vec![], typedefs: vec![], stmts: vec![trig, inc], fork: None };
            self.stmt(&Stmt::If { cond: ident(&pass_n), then_s: Box::new(body), else_s: None, line: a.line }, sid)?;
        }
        // (`expect`: its one attempt has started)
        if let Some(v) = &a.start {
            let zero = ExprKind::Num(Number { size: None, signed: false, base: 10, based: false, digits: "0".into(), fill: false });
            self.stmt(&set(v.clone(), zero.into()), sid)?;
        }
        if let Some((j, started)) = first {
            let over = self.emit(Instr::Jmp { to: 0 });
            let here = self.here();
            self.patch(j, here);
            let one = ExprKind::Num(Number { size: None, signed: false, base: 10, based: false, digits: "1".into(), fill: false });
            self.stmt(&set(ident(&started), one.into()), sid)?;
            let here = self.here();
            self.patch(over, here);
        }
        if let Some(j) = skip {
            let here = self.here();
            self.patch(j, here);
        }
        // `$past` in the action blocks (the arguments of subroutine calls of match items,
        // `svalocal.rs`): the tick's values, before the registers shift
        let (mut pass, mut fail) = (a.pass.clone(), a.fail.clone());
        let mut caps = Vec::new();
        self.action_pasts(&mut pass, &mut b, sid, id, &mut caps)?;
        self.action_pasts(&mut fail, &mut b, sid, id, &mut caps)?;
        for (name, v) in caps {
            self.stmt(&set(ident(&name), v), sid)?;
        }
        // several clocks: what shifts at the ticks of clock k
        let at_clock = |k: Option<usize>, st: Stmt| match k {
            Some(k) if multi => Stmt::If { cond: flag(k), then_s: Box::new(st), else_s: None, line: a.line },
            _ => st,
        };
        // `$past` registers: oldest first, those of later entries (which may read the
        // registers of earlier ones) first
        for (v, regs, k) in b.pasts.iter().rev() {
            let mut shift = Vec::new();
            for r in (0..regs.len()).rev() {
                let rhs = if r == 0 { v.clone() } else { ident(&regs[r - 1]) };
                shift.push(set(ident(&regs[r]), rhs));
            }
            let body = Stmt::Block { name: None, decls: vec![], imports: vec![], params: vec![], typedefs: vec![], stmts: shift, fork: None };
            self.stmt(&at_clock(*k, body), sid)?;
        }
        // `.matched`: the end points so far are seen
        for (count, prev, k) in &b.matched {
            self.stmt(&at_clock(*k, set(ident(prev), ident(count))), sid)?;
        }
        // the clocks' ticks and the abort conditions between the ticks are seen
        for k in 0..b.clocks.len() {
            self.stmt(&set(flag(k), bit_expr("0")), sid)?;
        }
        // the action blocks, in the Reactive region: one run per failure and per success
        // (with captured values: per outcome, with its attempt's values)
        let has_actions = !matches!(fail, Stmt::Null) || !matches!(pass, Stmt::Null);
        let (pass_act, fail_act) = (pass.clone(), fail.clone());
        if has_actions || !b.calls.is_empty() {
            let count = |n: &str| -> Expr { ExprKind::Ident(n.to_string()).into() };
            let mut any: Expr = ExprKind::Binary(BinOp::Or, Box::new(count(&pass_n)), Box::new(count(&fail_n))).into();
            if !b.calls.is_empty() {
                any = ExprKind::Binary(BinOp::Or, Box::new(any), Box::new(count(&calls_n))).into();
            }
            let (c, cw) = self.truth(&any, sid)?;
            self.emit(Instr::Jz { c, w: cw, to: top_pc });
            if !late {
                self.emit(Instr::Assert(rt::AssertOp::Reactive));
            }
            if !b.calls.is_empty() {
                self.match_calls(&b, id, sid, a.line)?;
            }
            self.action_blocks(a, id, &pass, &fail, &pass_n, &fail_n, !captures.is_empty(), sid)?;
        }
        self.emit(Instr::Jmp { to: top_pc });
        self.end_proc();
        // several clocks: a process per clock telling that it ticked
        for (k, (_, ev, _)) in b.clocks.iter().enumerate() {
            self.begin_proc(name.clone(), ProcClass::Normal);
            let top = self.here();
            let st = set(flag(k), bit_expr("1"));
            self.stmt(&Stmt::Timed { timing: Timing::Event(ev.clone()), body: Box::new(st), line: a.line }, sid)?;
            self.emit(Instr::Jmp { to: top });
            self.end_proc();
        }
        // `disable iff` between ticks
        if let Some(d) = &a.disable {
            let named = self.named(d, sid);
            self.watch_proc(&name, &named, sid, &|c: &mut Self| {
                c.emit(Instr::Assert(rt::AssertOp::Disable { id }));
                Ok(())
            })?;
        }
        // asynchronous aborts (16.12.14): when the condition becomes true, the attempts it
        // decides end, their action blocks run
        for (k, cond) in b.aborts.iter().enumerate() {
            let named = self.named(cond, sid);
            let (ap_n, pass) = counter(self, &format!("ab{k}pass"))?;
            let (af_n, fail) = counter(self, &format!("ab{k}fail"))?;
            let outcomes = !captures.is_empty();
            self.watch_proc(&name, &named, sid, &|c: &mut Self| {
                c.emit(Instr::Assert(rt::AssertOp::Abort { id, k: k as u32, pass, fail }));
                if !has_actions {
                    return Ok(());
                }
                let any: Expr = ExprKind::Binary(BinOp::Or, Box::new(ident(&ap_n)), Box::new(ident(&af_n))).into();
                let (x, xw) = c.truth(&any, sid)?;
                let j = c.emit(Instr::Jz { c: x, w: xw, to: 0 });
                c.emit(Instr::Assert(rt::AssertOp::Reactive));
                c.action_blocks(a, id, &pass_act, &fail_act, &ap_n, &af_n, outcomes, sid)?;
                let here = c.here();
                c.patch(j, here);
                Ok(())
            })?;
        }
        // the end of simulation: running attempts end, strong sequences fail
        if !matches!(a.kind, AssertKind::Cover | AssertKind::CoverSeq) && fails_at_end(&a.prop, true) {
            self.begin_proc(name, ProcClass::Final);
            self.emit(Instr::Assert(rt::AssertOp::Finish { id }));
            if !matches!(fail, Stmt::Null) {
                let (c, cw) = self.truth(&ExprKind::Ident(fail_n.clone()).into(), sid)?;
                let j = self.emit(Instr::Jz { c, w: cw, to: 0 });
                self.action_blocks(a, id, &Stmt::Null, &fail, &pass_n, &fail_n, !captures.is_empty(), sid)?;
                let here = self.here();
                self.patch(j, here);
            }
            self.emit(Instr::Halt);
            self.end_proc();
        }
        Ok(())
    }

    /// A process that, whenever what `cond` reads changes and `cond` is true, does `then`
    /// (`disable iff`, asynchronous abort conditions between the ticks).
    fn watch_proc(&mut self, name: &str, cond: &Expr, sid: usize, then: &dyn Fn(&mut Self) -> R<()>) -> R<()> {
        self.begin_proc(name.to_string(), ProcClass::Normal);
        let ctl = self.make_ctl(Vec::new());
        let top = self.here();
        self.emit(Instr::Wait { ctl });
        let (c, cw) = self.truth(cond, sid)?;
        self.emit(Instr::Jz { c, w: cw, to: top });
        then(self)?;
        self.emit(Instr::Jmp { to: top });
        let mut reads = Vec::new();
        self.reads_expr(cond, sid, &mut reads);
        let mut trig: Vec<(u32, rt::Edge, u32)> = reads.into_iter().map(|(s, e)| (s, rt::Edge::Any, e)).collect();
        trig.sort_by_key(|t| (t.0, t.2, t.1 as u8));
        trig.dedup();
        self.prog.ctls[ctl as usize].triggers = trig;
        self.end_proc();
        Ok(())
    }

    /// The action blocks of assertion `a` (`id`): the fail action once per failure, the pass
    /// action once per success (the counts in `fail_n`, `pass_n`); with captured values
    /// (`outcomes`), per outcome, its attempt's values in the captured variables.
    #[allow(clippy::too_many_arguments)]
    fn action_blocks(&mut self, a: &ConcAssert, id: u32, pass: &Stmt, fail: &Stmt, pass_n: &str, fail_n: &str, outcomes: bool, sid: usize) -> R<()> {
        // (the assertion's label is a scope around them, made once: they may be compiled in
        // several processes)
        let sid = match &a.label {
            Some(l) => match self.scopes[sid].children.get(l) {
                Some(&c) => c,
                None => {
                    self.scope_name_free(l, l, sid)?;
                    let file = self.file.clone();
                    let c = self.new_scope(format!("{}.{l}", self.scopes[sid].name), Some(sid), file);
                    self.scopes[sid].children.insert(l.clone(), c);
                    c
                }
            },
            None => sid,
        };
        let block = |stmts: Vec<Stmt>| Stmt::Block { name: None, decls: vec![], imports: vec![], params: vec![], typedefs: vec![], stmts, fork: None };
        let count = |n: &str| -> Expr { ExprKind::Ident(n.to_string()).into() };
        if !outcomes {
            let mut actions = Vec::new();
            if !matches!(fail, Stmt::Null) {
                actions.push(Stmt::Repeat { count: count(fail_n), body: Box::new(fail.clone()), line: a.line });
            }
            if !matches!(pass, Stmt::Null) {
                actions.push(Stmt::Repeat { count: count(pass_n), body: Box::new(pass.clone()), line: a.line });
            }
            if !actions.is_empty() {
                self.stmt(&block(actions), sid)?;
            }
            return Ok(());
        }
        let name = format!("$assert{id}out");
        let which = match self.scopes[sid].syms.get(&name) {
            Some(Sym::Sig(s)) => self.sig(*s).slot,
            _ => {
                let full = format!("{}.{name}", self.scopes[sid].name);
                let s = self.new_var(full, 32, false);
                self.prog.names.pop();
                self.scopes[sid].syms.insert(name.clone(), Sym::Sig(s));
                self.sig(s).slot
            }
        };
        let top = self.here();
        self.emit(Instr::Assert(rt::AssertOp::Outcome { id, which }));
        let (c, cw) = self.truth(&count(&name), sid)?;
        let done = self.emit(Instr::Jz { c, w: cw, to: 0 });
        let one = ExprKind::Num(Number { size: None, signed: false, base: 10, based: false, digits: "1".into(), fill: false });
        let cond: Expr = ExprKind::Binary(BinOp::Eq, Box::new(count(&name)), Box::new(one.into())).into();
        let st = Stmt::If { cond, then_s: Box::new(block(vec![pass.clone()])), else_s: Some(Box::new(block(vec![fail.clone()]))), line: a.line };
        self.stmt(&st, sid)?;
        self.emit(Instr::Jmp { to: top });
        let here = self.here();
        self.patch(done, here);
        Ok(())
    }

    /// A concurrent assertion in a procedure (IEEE 1800-2017 16.14.6) reached in scope
    /// `sid`: an attempt is queued with the values of the automatic variables it reads (the
    /// assertion, compiled later, reads them as local variables of a scope of its own).
    pub(crate) fn proc_assert(&mut self, a: &ConcAssert, sid: usize) -> R<()> {
        self.line = a.line;
        let a: &'a ConcAssert = Box::leak(Box::new(a.clone()));
        // the automatic variables of the procedure that it names
        let text = format!("{:?} {:?} {:?} {:?}", a.prop, a.pass, a.fail, a.disable);
        let mut autos: Vec<(String, u32)> = Vec::new();
        let mut sc = Some(sid);
        while let Some(k) = sc {
            for (n, sym) in &self.scopes[k].syms {
                if let Sym::Sig(s) = sym {
                    if self.sigs.automatic.contains(s) && text.contains(&format!("Ident({n:?})")) && !autos.iter().any(|x| &x.0 == n) && matches!(self.lookup(n, sid), Some(Sym::Sig(x)) if x == *s) {
                        autos.push((n.clone(), *s));
                    }
                }
            }
            sc = self.scopes[k].parent;
        }
        autos.sort();
        self.prog.asserts.push(AssertDef::default());
        let id = self.prog.asserts.len() as u32 - 1;
        let mut scope = sid;
        let mut caps = Vec::new();
        if !autos.is_empty() {
            let file = self.file.clone();
            scope = self.new_scope(self.scopes[sid].name.clone(), Some(sid), file);
            for (n, s) in autos {
                let (w, signed) = match self.sig_type(s) {
                    types::Type::Vec { w, signed } => (w, signed),
                    _ => return self.unsupported("an automatic variable of a type that is not integral in a procedural concurrent assertion"),
                };
                let full = format!("{}.$assert{id}cap.{n}", self.scopes[sid].name);
                let c = self.new_var(full, w, signed);
                self.prog.names.pop();
                if self.sigs.two_state.contains(&s) {
                    self.sigs.two_state.insert(c);
                }
                self.scopes[scope].syms.insert(n.clone(), Sym::Sig(c));
                let (d, from) = (self.sig(c).slot, self.sig(self.canon(s)).slot);
                self.emit(Instr::Copy { d, s: from, w });
                caps.push((n, c));
            }
        }
        self.emit(Instr::Assert(rt::AssertOp::Queue { id }));
        if let Some(g) = self.code.flush_group {
            self.prog.flushes[g as usize].push(id);
        }
        self.code.proc_asserts.insert(a as *const ConcAssert, (id, caps));
        self.code.jobs.push(Job::Assert { a, scope });
        Ok(())
    }

    /// Evaluate the values (into their variables) and the leaves of assertion `b` in the
    /// frame in the local variables; the slot of the leaf bits.
    fn assert_eval(&mut self, b: &Build, sid: usize, line: Loc) -> R<u32> {
        for v in &b.values {
            let st = Stmt::Assign { lhs: ExprKind::Ident(v.var.clone()).into(), rhs: v.sampled.clone(), nonblocking: false, timing: None, line };
            self.stmt(&st, sid)?;
        }
        let n = b.leaves.len() as u32;
        if n == 0 {
            return Ok(NONE);
        }
        // leaf i is bit i
        let v: Expr = ExprKind::Concat(b.leaves.iter().rev().cloned().collect()).into();
        self.expr(&v, sid, n, false)
    }

    /// Run the subroutine calls of match items of assertion `id` that its ticks made, each
    /// with its arguments' values.
    fn match_calls(&mut self, b: &Build, id: u32, sid: usize, line: Loc) -> R<()> {
        let name = format!("$assert{id}which");
        let full = format!("{}.{name}", self.scopes[sid].name);
        let s = self.new_var(full, 32, false);
        self.prog.names.pop();
        self.scopes[sid].syms.insert(name.clone(), Sym::Sig(s));
        let which = self.sig(s).slot;
        let top = self.here();
        self.emit(Instr::Assert(rt::AssertOp::Call { id, which }));
        let (c, cw) = self.truth(&ExprKind::Ident(name.clone()).into(), sid)?;
        let done = self.emit(Instr::Jz { c, w: cw, to: 0 });
        for (k, (st, args)) in b.calls.iter().enumerate() {
            let mut st = st.clone();
            for (e, v) in call_args(&mut st).unwrap().into_iter().zip(args) {
                if let Some(v) = v {
                    *e = Expr::new(ExprKind::Ident(b.values[*v as usize].var.clone()), e.line);
                }
            }
            let k = ExprKind::Num(Number { size: None, signed: false, base: 10, based: false, digits: (k + 1).to_string(), fill: false });
            let cond: Expr = ExprKind::Binary(BinOp::Eq, Box::new(ExprKind::Ident(name.clone()).into()), Box::new(k.into())).into();
            self.stmt(&Stmt::If { cond, then_s: Box::new(st), else_s: None, line }, sid)?;
        }
        self.emit(Instr::Jmp { to: top });
        let here = self.here();
        self.patch(done, here);
        Ok(())
    }

    /// Each `$past` call in action statement `s` replaced by a hidden variable of the
    /// assertion, with the expression giving its value at the tick added to `caps`; calls
    /// and blocks only (`$past` elsewhere in an action is not supported).
    fn action_pasts(&mut self, s: &mut Stmt, b: &mut Build, sid: usize, id: u32, caps: &mut Vec<(String, Expr)>) -> R<()> {
        if !format!("{s:?}").contains("\"$past\"") {
            return Ok(());
        }
        let mut exprs: Vec<&mut Expr> = Vec::new();
        match s {
            Stmt::Block { stmts, .. } => {
                for x in stmts {
                    self.action_pasts(x, b, sid, id, caps)?;
                }
                return Ok(());
            }
            Stmt::SysTask { args, .. } => exprs.extend(args.iter_mut().flatten()),
            Stmt::TaskCall { args, .. } => exprs.extend(args.iter_mut()),
            Stmt::Discard { e, .. } => exprs.push(e),
            _ => return self.unsupported("$past in an action block"),
        }
        for e in exprs {
            self.replace_pasts(e, b, sid, id, caps)?;
        }
        Ok(())
    }

    /// `e` with its `$past` calls replaced (see `action_pasts`).
    fn replace_pasts(&mut self, e: &mut Expr, b: &mut Build, sid: usize, id: u32, caps: &mut Vec<(String, Expr)>) -> R<()> {
        if matches!(&e.kind, ExprKind::SysCall(f, _) if f == "$past") {
            let v = self.sampled(e, b, sid)?;
            let (w, signed) = match self.type_of(&v, sid)? {
                types::Type::Vec { w, signed } => (w, signed),
                _ => return self.unsupported("$past of this type in an action block"),
            };
            let name = format!("$assert{id}past{}", caps.len());
            let full = format!("{}.{name}", self.scopes[sid].name);
            let sg = self.new_var(full, w, signed);
            self.prog.names.pop();
            self.scopes[sid].syms.insert(name.clone(), Sym::Sig(sg));
            caps.push((name.clone(), v));
            *e = Expr::new(ExprKind::Ident(name), e.line);
            return Ok(());
        }
        let mut err = None;
        e.for_each_child_mut(&mut |c| {
            if err.is_none() {
                if let Err(x) = self.replace_pasts(c, b, sid, id, caps) {
                    err = Some(x);
                }
            }
        });
        err.map_or(Ok(()), Err)
    }

    /// Property `p` as `PropDef`s; returns the index of its top. Under several clocks the
    /// clock flows from left to right into what follows (an implication's consequent), but
    /// not out of `p` (16.13.3: not out of an operand of `and`, `or`, `not`).
    fn prop_def(&mut self, p: &Property, b: &mut Build, sid: usize) -> R<u32> {
        let saved = b.cur;
        let r = self.prop_def_here(p, b, sid);
        b.cur = saved;
        r
    }

    /// (`prop_def`, the clock flowing out of `p`)
    fn prop_def_here(&mut self, p: &Property, b: &mut Build, sid: usize) -> R<u32> {
        let d = match p {
            Property::Seq(s) | Property::Strong(s) => {
                let f = self.seq_frag(s, b, sid)?.prune();
                if f.empty {
                    return self.err("a sequence used as a property must not match the empty sequence");
                }
                PropDef::Seq { nfa: self.add_nfa(f, b)?, strong: matches!(p, Property::Strong(_)) }
            }
            Property::Abort { accept, sync, cond, prop } => {
                let c = self.leaf(cond, b, sid)?;
                let key = if *sync {
                    None
                } else {
                    b.aborts.push(cond.clone());
                    Some(b.aborts.len() as u32 - 1)
                };
                PropDef::Abort { cond: c, accept: *accept, key, p: self.prop_def(prop, b, sid)? }
            }
            Property::Not(a) => PropDef::Not(self.prop_def(a, b, sid)?),
            Property::And(x, y) => PropDef::And(self.prop_def(x, b, sid)?, self.prop_def(y, b, sid)?),
            Property::Or(x, y) => PropDef::Or(self.prop_def(x, b, sid)?, self.prop_def(y, b, sid)?),
            Property::Implies { ante, next, cons } => {
                let f = self.seq_frag(ante, b, sid)?.prune();
                if f.empty {
                    return self.unsupported("an implication whose antecedent can match the empty sequence");
                }
                let ante = self.add_nfa(f, b)?;
                PropDef::Implies { ante, next: *next, cons: self.prop_def(cons, b, sid)? }
            }
            Property::Clocked(ev, x) => {
                b.cur = Some(self.clock_leaf(ev, b, sid)?);
                return self.prop_def_here(x, b, sid);
            }
            Property::Init(v, x) => {
                let acts = self.init_acts(v, b, sid)?;
                PropDef::Init(acts, self.prop_def(x, b, sid)?)
            }
            // several clocks: the condition waits for a tick of its clock, as the antecedents
            // of `(c |-> x) and (!c |-> y)` do (16.12.8)
            Property::If(c, x, y) if !b.clocks.is_empty() => {
                // (else: `c` not known true, x and z included)
                let known = ExprKind::Binary(BinOp::CaseEq, Box::new(ExprKind::Unary(UnOp::RedOr, Box::new(c.clone())).into()), Box::new(bit_expr("1")));
                let not_c = Expr::new(ExprKind::Unary(UnOp::LNot, Box::new(Expr::new(known, c.line))), c.line);
                let yes = Property::Implies { ante: Sequence::Bool(c.clone()), next: false, cons: x.clone() };
                let p = match y {
                    Some(y) => Property::And(Box::new(yes), Box::new(Property::Implies { ante: Sequence::Bool(not_c), next: false, cons: y.clone() })),
                    None => yes,
                };
                return self.prop_def_here(&p, b, sid);
            }
            Property::If(c, x, y) => {
                let c = self.leaf(c, b, sid)?;
                let x = self.prop_def(x, b, sid)?;
                let y = match y {
                    Some(y) => Some(self.prop_def(y, b, sid)?),
                    None => None,
                };
                PropDef::If(c, x, y)
            }
        };
        b.def.props.push(d);
        Ok(b.def.props.len() as u32 - 1)
    }

    /// "`what` is not supported" at the current location.
    pub(crate) fn unsupported<T>(&self, what: &str) -> R<T> {
        self.err(format!("{what} is not supported"))
    }

    /// Add a sequence's automaton to the assertion; its index.
    fn add_nfa(&mut self, mut f: Frag, b: &mut Build) -> R<u32> {
        if !b.clocks.is_empty() {
            let clocks: Vec<u32> = b.clocks.iter().map(|c| c.2).collect();
            f.nfa = wait_on_clocks(f.nfa, &clocks);
        }
        let total: usize = b.def.nfas.iter().map(|n| n.states()).sum::<usize>() + f.nfa.states();
        if total > MAX_STATES {
            return self.err("this property is too large (its automata have too many states)");
        }
        b.def.nfas.push(f.nfa);
        Ok(b.def.nfas.len() as u32 - 1)
    }

    /// The values of local variables (hidden variable names) for `subst`, after `acts`.
    fn bind_map(b: &Build, acts: &[Act]) -> HashMap<String, Expr> {
        let mut m = HashMap::new();
        for a in acts {
            if let Act::Assign { local, value } = *a {
                m.insert(b.locals[local as usize].0.clone(), b.values[value as usize].src.clone());
            }
        }
        m
    }

    /// The index of the local variable whose hidden variable is `n`.
    fn local_index(&self, n: &str, b: &Build) -> R<u32> {
        match b.locals.iter().position(|l| l.0 == n) {
            Some(k) => Ok(k as u32),
            None => self.err(format!("'{n}' is not a local variable of this assertion")),
        }
    }

    /// The index of the value of `e` (on values, not sampled; evaluated in a frame).
    fn value(&mut self, e: &Expr, b: &mut Build, sid: usize) -> R<u32> {
        let named = self.named(e, sid);
        let key = format!("{:?}", *named);
        if let Some(&k) = b.value_keys.get(&key) {
            return Ok(k);
        }
        let src: Expr = (*named).clone();
        let sampled = self.at(e.line, |c| c.sampled(&src, b, sid))?;
        let (w, signed) = match self.type_of(&sampled, sid)? {
            types::Type::Vec { w, signed } => (w, signed),
            _ => return self.unsupported("a value of this type in a match item"),
        };
        let k = b.values.len() as u32;
        let name = format!("$assert{}val{k}", b.id);
        let full = format!("{}.{name}", self.scopes[sid].name);
        let sg = self.new_var(full, w, signed);
        self.prog.names.pop();
        self.scopes[sid].syms.insert(name.clone(), Sym::Sig(sg));
        b.values.push(Value { src, var: name, sampled });
        b.value_keys.insert(key, k);
        Ok(k)
    }

    /// Edge `e` done after actions `binds` in the same tick: its leaves and values that read
    /// local variables those assign read the assigned values instead. None: its condition
    /// cannot hold.
    fn subst_edge(&mut self, binds: &[Act], e: &Edge, b: &mut Build, sid: usize) -> R<Option<Edge>> {
        let m = Self::bind_map(b, binds);
        if m.is_empty() {
            return Ok(Some(e.clone()));
        }
        let bound = |n: &str| m.contains_key(n);
        let mut cond = Vec::new();
        for &(l, pos) in &e.cond {
            let l = match b.leaf_src[l as usize].clone() {
                Some(src) if mentions(&src, &bound) => self.leaf(&subst(&src, &m), b, sid)?,
                _ => l,
            };
            cond.push((l, pos));
        }
        let Some(cond) = and_cond(&[], &cond) else { return Ok(None) };
        let mut acts = Vec::new();
        for a in &e.acts {
            acts.push(match *a {
                Act::Assign { local, value } => {
                    let src = b.values[value as usize].src.clone();
                    let value = if mentions(&src, &bound) { self.value(&subst(&src, &m), b, sid)? } else { value };
                    Act::Assign { local, value }
                }
                Act::Call(k) => {
                    let (st, args) = b.calls[k as usize].clone();
                    if !args.iter().flatten().any(|&v| mentions(&b.values[v as usize].src, &bound)) {
                        Act::Call(k)
                    } else {
                        let mut out = Vec::new();
                        for v in args {
                            out.push(match v {
                                Some(v) => {
                                    let src = b.values[v as usize].src.clone();
                                    Some(self.value(&subst(&src, &m), b, sid)?)
                                }
                                None => None,
                            });
                        }
                        b.calls.push((st, out));
                        Act::Call(b.calls.len() as u32 - 1)
                    }
                }
                Act::FmEnter(_) | Act::FmExit(_) => *a,
            });
        }
        Ok(Some(Edge { cond, acts, to: e.to }))
    }

    /// `a ##0 b`: b's first tick is a's last (no match with an empty side); b's first tick
    /// sees the local variables a's last assigns.
    fn fuse(&mut self, a: &Frag, bf: &Frag, b: &mut Build, sid: usize) -> R<Frag> {
        let (mut n, off) = Frag::joined(a, bf);
        let firsts = bf.firsts(off);
        for s in 0..a.n() as usize {
            let mut add = Vec::new();
            for e in &a.nfa.trans[s] {
                if !a.nfa.accept[e.to as usize] {
                    continue;
                }
                for f in &firsts {
                    let Some(f) = self.subst_edge(&e.acts, f, b, sid)? else { continue };
                    if let Some(c) = and_cond(&e.cond, &f.cond) {
                        add.push(Edge { cond: c, acts: e.acts.iter().chain(&f.acts).copied().collect(), to: f.to });
                    }
                }
            }
            n.trans[s].extend(add);
        }
        for s in 0..a.n() as usize {
            n.accept[s] = false;
        }
        Ok(Frag { nfa: n, empty: false })
    }

    /// `(f, items)`: the match items as actions of the transitions that end a match (on
    /// copies of them that lead to a state of their own, the original ones going on).
    fn match_frag(&mut self, f: Frag, items: &[SeqItem], b: &mut Build, sid: usize) -> R<Frag> {
        if f.empty {
            return self.unsupported("match items of a sequence that can match the empty sequence");
        }
        let mut n = f.nfa.clone();
        let old = n.states();
        for s in 0..old {
            for e in &f.nfa.trans[s] {
                if !f.nfa.accept[e.to as usize] {
                    continue;
                }
                let mut acts = e.acts.clone();
                for it in items {
                    let m = Self::bind_map(b, &acts);
                    match it {
                        SeqItem::Assign(name, v) => {
                            let local = self.local_index(name, b)?;
                            let value = self.value(&subst(v, &m), b, sid)?;
                            acts.push(Act::Assign { local, value });
                        }
                        SeqItem::Call(st) => {
                            let k = self.match_call(st, &m, b, sid)?;
                            acts.push(Act::Call(k));
                        }
                    }
                }
                let t = n.states() as u32;
                n.accept.push(true);
                n.trans.push(Vec::new());
                n.trans[s].push(Edge { cond: e.cond.clone(), acts, to: t });
            }
        }
        n.accept[..old].fill(false);
        Ok(Frag { nfa: n, empty: false }.prune())
    }

    /// A subroutine call of a match item (`m`: the local variables assigned before it in
    /// its tick): its index in `Build::calls`. Its arguments of integral types are values
    /// of the tick; others are evaluated when it runs.
    fn match_call(&mut self, st: &Stmt, m: &HashMap<String, Expr>, b: &mut Build, sid: usize) -> R<u32> {
        let mut copy = st.clone();
        let Some(args) = call_args(&mut copy) else { return self.unsupported("this match item") };
        let mut out = Vec::new();
        for a in args {
            let src = subst(a, m);
            let integral = matches!(self.type_of(&src, sid), Ok(types::Type::Vec { .. }));
            if integral {
                out.push(Some(self.value(&src, b, sid)?));
            } else if mentions(&src, &|n| b.locals.iter().any(|l| l.0 == n)) {
                return self.unsupported("a local variable in an argument of this type of a match item's call");
            } else {
                out.push(None);
            }
        }
        b.calls.push((st.clone(), out));
        Ok(b.calls.len() as u32 - 1)
    }

    /// The actions of initializers `v` of local variables (at a sequence's or property's
    /// first tick, before it).
    fn init_acts(&mut self, v: &[(String, Expr)], b: &mut Build, sid: usize) -> R<Vec<Act>> {
        let mut acts = Vec::new();
        for (n, e) in v {
            let m = Self::bind_map(b, &acts);
            let local = self.local_index(n, b)?;
            let value = self.value(&subst(e, &m), b, sid)?;
            acts.push(Act::Assign { local, value });
        }
        Ok(acts)
    }

    /// `f` after actions `acts` (initializers) at its first tick: a start state of its own
    /// whose transitions do them first.
    fn init_frag(&mut self, f: Frag, acts: &[Act], b: &mut Build, sid: usize) -> R<Frag> {
        let mut n = f.nfa.clone();
        let s0 = n.states() as u32;
        let mut es = Vec::new();
        for e in f.firsts(0) {
            if let Some(e) = self.subst_edge(acts, &e, b, sid)? {
                es.push(Edge { cond: e.cond, acts: acts.iter().chain(&e.acts).copied().collect(), to: e.to });
            }
        }
        n.accept.push(false);
        n.trans.push(es);
        n.start = vec![s0];
        Ok(Frag { nfa: n, empty: f.empty }.prune())
    }

    /// The tick counts of `c`: (lo, hi; None: unbounded).
    fn cycles(&mut self, c: &Cycles, sid: usize) -> R<(u32, Option<u32>)> {
        let lo = self.const_int(&c.lo, sid)?;
        let hi = match (&c.hi, c.unbounded) {
            (_, true) => None,
            (Some(h), false) if self.is_unbounded(h, sid) => None,
            (Some(h), false) => Some(self.const_int(h, sid)?),
            (None, false) => Some(lo),
        };
        if lo < 0 || hi.is_some_and(|h| h < lo) {
            return self.err("a cycle range must be nonnegative and not decreasing");
        }
        if hi.unwrap_or(lo) > 4096 {
            return self.unsupported("a cycle count above 4096");
        }
        Ok((lo as u32, hi.map(|h| h as u32)))
    }

    /// `f[*lo:hi]` (hi None: unbounded)
    fn repeat(&mut self, f: &Frag, lo: u32, hi: Option<u32>) -> R<Frag> {
        let mut r = Frag::empty();
        for _ in 0..lo {
            r = Frag::concat(&r, f);
            self.check_size(&r)?;
        }
        let tail = match hi {
            None => Frag::star(f),
            Some(h) => {
                // empty, f, f f, ... (h - lo times)
                let mut t = Frag::empty();
                for _ in lo..h {
                    t = Frag::or(&Frag::empty(), &Frag::concat(f, &t)).prune();
                    self.check_size(&t)?;
                }
                t
            }
        };
        Ok(Frag::concat(&r, &tail).prune())
    }

    /// Fail when an automaton grows past `MAX_STATES`.
    fn check_size(&self, f: &Frag) -> R<()> {
        if f.nfa.states() > MAX_STATES {
            return self.err("this property is too large (its automata have too many states)");
        }
        Ok(())
    }

    /// Sequence `s` as an automaton.
    fn seq_frag(&mut self, s: &Sequence, b: &mut Build, sid: usize) -> R<Frag> {
        Ok(match s {
            Sequence::Bool(e) => {
                let l = self.leaf(e, b, sid)?;
                b.tick(vec![(l, true)])
            }
            Sequence::Clocked(ev, x) => {
                // (the clock goes on to what follows, 16.13.1)
                b.cur = Some(self.clock_leaf(ev, b, sid)?);
                self.seq_frag(x, b, sid)?
            }
            Sequence::Delay(x, c, y) => {
                // (a leading `##n s` counts from a tick of `1`)
                let x = match x {
                    Some(x) => self.seq_frag(x, b, sid)?,
                    None => b.tick(vec![]),
                };
                let (lo, hi) = self.cycles(c, sid)?;
                // `x ##1 @(c) y`: y from the first tick of c strictly after x's match
                if seq_starts_clocked(y) {
                    if (lo, hi) != (1, Some(1)) {
                        return self.unsupported("a delay other than `##1` before another clock");
                    }
                    let y = self.seq_frag(y, b, sid)?;
                    return Ok(Frag::concat(&x, &y).prune());
                }
                let t = b.tick(vec![]);
                let y = self.seq_frag(y, b, sid)?;
                // x ##k y (k >= 1) is x ##1 (1[*k-1] ##1 y)
                let late = if hi.is_none_or(|h| h >= 1) {
                    let gap = self.repeat(&t, lo.max(1) - 1, hi.map(|h| h - 1))?;
                    Some(Frag::concat(&x, &Frag::concat(&gap, &y)))
                } else {
                    None
                };
                let f = match (lo, late) {
                    (0, Some(l)) => Frag::or(&self.fuse(&x, &y, b, sid)?, &l),
                    (0, None) => self.fuse(&x, &y, b, sid)?,
                    (_, Some(l)) => l,
                    (_, None) => unreachable!(),
                };
                f.prune()
            }
            Sequence::Repeat(..) | Sequence::Or(..) | Sequence::And(..) | Sequence::Intersect(..) | Sequence::Throughout(..) | Sequence::Within(..) if seq_clocked(s) => {
                return self.unsupported("a clock inside a repetition or an operand of `or`, `and`, `intersect`, `throughout` or `within`");
            }
            Sequence::Repeat(x, c) => {
                let x = self.seq_frag(x, b, sid)?;
                let (lo, hi) = self.cycles(c, sid)?;
                self.repeat(&x, lo, hi)?
            }
            Sequence::Goto(e, c) | Sequence::NonCons(e, c) => {
                // b[->n]: (!b[*0:$] ##1 b)[*n]; b[=n]: b[->n] ##1 !b[*0:$]
                let l = self.leaf(e, b, sid)?;
                let one = Frag::concat(&Frag::star(&b.tick(vec![(l, false)])), &b.tick(vec![(l, true)]));
                let (lo, hi) = self.cycles(c, sid)?;
                let g = self.repeat(&one, lo, hi)?;
                if matches!(s, Sequence::NonCons(..)) {
                    Frag::concat(&g, &Frag::star(&b.tick(vec![(l, false)]))).prune()
                } else {
                    g
                }
            }
            Sequence::Or(x, y) => Frag::or(&self.seq_frag(x, b, sid)?, &self.seq_frag(y, b, sid)?),
            Sequence::Intersect(x, y) => Frag::intersect(&self.seq_frag(x, b, sid)?, &self.seq_frag(y, b, sid)?).prune(),
            Sequence::And(x, y) => {
                // both match; the composite ends with the later one
                let (x, y) = (self.seq_frag(x, b, sid)?, self.seq_frag(y, b, sid)?);
                let any = Frag::star(&b.tick(vec![]));
                let a = Frag::intersect(&Frag::concat(&x, &any), &y);
                let c = Frag::intersect(&x, &Frag::concat(&y, &any));
                Frag::or(&a, &c).prune()
            }
            Sequence::Throughout(e, y) => {
                let l = self.leaf(e, b, sid)?;
                let y = self.seq_frag(y, b, sid)?;
                Frag::intersect(&Frag::star(&b.tick(vec![(l, true)])), &y).prune()
            }
            Sequence::Within(x, y) => {
                let (x, y) = (self.seq_frag(x, b, sid)?, self.seq_frag(y, b, sid)?);
                let any = Frag::star(&b.tick(vec![]));
                Frag::intersect(&Frag::concat(&Frag::concat(&any, &x), &any), &y).prune()
            }
            Sequence::Match(x, items) => {
                let x = self.seq_frag(x, b, sid)?;
                self.match_frag(x, items, b, sid)?
            }
            Sequence::Init(v, x) => {
                let x = self.seq_frag(x, b, sid)?;
                let acts = self.init_acts(v, b, sid)?;
                self.init_frag(x, &acts, b, sid)?
            }
            Sequence::FirstMatch(x) => {
                let x = self.seq_frag(x, b, sid)?.prune();
                if x.empty {
                    return self.unsupported("first_match of a sequence that can match the empty sequence");
                }
                let k = b.def.regions;
                b.def.regions += 1;
                first_match_frag(x, k)
            }
        })
        .and_then(|f| {
            self.check_size(&f)?;
            Ok(f)
        })
    }

    /// The leaf telling that clock `ev` ticked (a multiclocked sequence): a variable its own
    /// process sets, the assertion's process clears.
    fn clock_leaf(&mut self, ev: &EventCtl, b: &mut Build, sid: usize) -> R<u32> {
        let key = ferrooxide_front::dump::event_ctl(ev);
        if let Some(c) = b.clocks.iter().find(|c| c.0 == key) {
            return Ok(c.2);
        }
        let name = format!("$assert{}clk{}", b.id, b.clocks.len());
        let full = format!("{}.{name}", self.scopes[sid].name);
        let v = self.new_var(full, 1, false);
        self.prog.names.pop();
        self.scopes[sid].syms.insert(name.clone(), Sym::Sig(v));
        let one = bit_expr("1");
        let t: Expr = ExprKind::Binary(BinOp::CaseEq, Box::new(ExprKind::Ident(name).into()), Box::new(one)).into();
        let k = b.leaves.len() as u32;
        b.leaves.push(t);
        b.leaf_src.push(None);
        b.clocks.push((key, ev.clone(), k));
        Ok(k)
    }

    /// The leaf for boolean expression `e`: true when its sampled value is known nonzero.
    fn leaf(&mut self, e: &Expr, b: &mut Build, sid: usize) -> R<u32> {
        let named = self.named(e, sid);
        let e: &Expr = &named;
        let s = self.at(e.line, |c| c.sampled(e, b, sid))?;
        let one = ExprKind::Num(Number { size: Some(1), signed: false, base: 2, based: true, digits: "1".into(), fill: false });
        let t: Expr = ExprKind::Binary(BinOp::CaseEq, Box::new(ExprKind::Unary(UnOp::RedOr, Box::new(s)).into()), Box::new(one.into())).into();
        let key = format!("{t:?}");
        if let Some(&k) = b.keys.get(&key) {
            return Ok(k);
        }
        let k = b.leaves.len() as u32;
        b.leaves.push(t);
        b.leaf_src.push(Some(e.clone()));
        b.keys.insert(key, k);
        Ok(k)
    }

    /// `e` reading sampled values: signals as their copies, sampled value functions as
    /// registers of past values.
    fn sampled(&mut self, e: &Expr, b: &mut Build, sid: usize) -> R<Expr> {
        let line = e.line;
        let at = |k: ExprKind| Expr::new(k, line);
        match &e.kind {
            // `s.matched` (16.13.5): the end points of `s` counted since the last tick of the
            // clock (current values: the assertion steps in the Reactive region)
            ExprKind::Matched(n) => {
                let k = b.matched.len();
                let name = format!("$assert{}m{k}", b.id);
                let full = format!("{}.{name}", self.scopes[sid].name);
                let v = self.new_var(full, 32, true);
                self.prog.names.pop();
                self.zero_init(v);
                self.scopes[sid].syms.insert(name.clone(), Sym::Sig(v));
                let count = format!("{n}c");
                b.matched.push((count.clone(), name.clone(), b.clock_index()));
                b.late = true;
                Ok(at(ExprKind::Binary(BinOp::Ne, Box::new(at(ExprKind::Ident(count))), Box::new(at(ExprKind::Ident(name))))))
            }
            // `ev.triggered`, `s.triggered`: its current value (16.13.6)
            ExprKind::Hier(p) if p.last().is_some_and(|x| x == "triggered") && !matches!(self.lookup_hier(p, sid), Some(Sym::Sig(_))) => {
                b.late = true;
                Ok(e.clone())
            }
            ExprKind::Ident(_) | ExprKind::Hier(_) => {
                let sym = match &e.kind {
                    ExprKind::Ident(n) => self.lookup(n, sid),
                    ExprKind::Hier(p) => self.lookup_hier(p, sid),
                    _ => unreachable!(),
                };
                let Some(Sym::Sig(s)) = sym else { return Ok(e.clone()) };
                // (a local variable: the value of the thread's frame)
                if b.locals.iter().any(|l| l.1 == s) {
                    return Ok(e.clone());
                }
                let v = at(ExprKind::Ident(self.sample_sig(s, sid)?));
                if b.shift == 0 {
                    return Ok(v);
                }
                let n = b.shift;
                Ok(at(self.past_regs(&v, n, b, sid)?.kind))
            }
            // the sampled value at the next tick (16.9.4): the current one, the attempt being
            // that of the tick before
            ExprKind::SysCall(f, args) if f == "$future" => {
                let [x] = args.as_slice() else { return self.err("$future_gclk takes one argument") };
                if b.shift == 0 {
                    return self.err("$future_gclk inside $future_gclk");
                }
                let saved = std::mem::replace(&mut b.shift, 0);
                let r = self.sampled(x, b, sid);
                b.shift = saved;
                r
            }
            ExprKind::SysCall(f, args) if matches!(f.as_str(), "$past" | "$rose" | "$fell" | "$stable" | "$changed" | "$sampled") => {
                let Some(x) = args.first() else { return self.err(format!("{f} needs an argument")) };
                let max = if f == "$past" { 2 } else { 1 };
                if args.len() > max {
                    return self.unsupported(&format!("{f} with a gating expression or a clocking event"));
                }
                let v = self.sampled(x, b, sid)?;
                if f == "$sampled" {
                    return Ok(v);
                }
                if mentions(&v, &|n| b.locals.iter().any(|l| l.0 == n)) {
                    return self.unsupported(&format!("{f} of a local variable"));
                }
                let n = match args.get(1) {
                    Some(k) => self.const_int(k, sid)?,
                    None => 1,
                };
                if !(1..=4096).contains(&n) {
                    return self.err(format!("the number of ticks of $past must be from 1 to 4096, not {n}"));
                }
                let past = self.past_regs(&v, n as u32, b, sid)?;
                if f == "$past" {
                    return Ok(at(past.kind));
                }
                let lsb = |v: Expr| -> Expr { ExprKind::Binary(BinOp::And, Box::new(v), Box::new(ExprKind::Num(Number { size: Some(1), signed: false, base: 2, based: true, digits: "1".into(), fill: false }).into())).into() };
                let bit = |d: &str| -> Expr { ExprKind::Num(Number { size: Some(1), signed: false, base: 2, based: true, digits: d.into(), fill: false }).into() };
                let cmp = |op, a: Expr, b: Expr| -> Expr { ExprKind::Binary(op, Box::new(a), Box::new(b)).into() };
                Ok(match f.as_str() {
                    // (on the least significant bit: from not 1 to 1, from not 0 to 0)
                    "$rose" | "$fell" => {
                        let d = if f == "$rose" { "1" } else { "0" };
                        let now = cmp(BinOp::CaseEq, lsb(v), bit(d));
                        let before = cmp(BinOp::CaseNe, lsb(past), bit(d));
                        at(ExprKind::Binary(BinOp::LAnd, Box::new(now), Box::new(before)))
                    }
                    "$stable" => at(ExprKind::Binary(BinOp::CaseEq, Box::new(v), Box::new(past))),
                    _ => at(ExprKind::Binary(BinOp::CaseNe, Box::new(v), Box::new(past))),
                })
            }
            _ => {
                let mut out = e.clone();
                let mut err = None;
                out.for_each_child_mut(&mut |c| {
                    if err.is_none() {
                        match self.sampled(c, b, sid) {
                            Ok(x) => *c = x,
                            Err(x) => err = Some(x),
                        }
                    }
                });
                match err {
                    Some(x) => Err(x),
                    None => Ok(out),
                }
            }
        }
    }

    /// `$sampled(e)` outside a concurrent assertion (an action block, procedural code): `e`
    /// reading the values of the signals in the Preponed region of the time step (IEEE
    /// 1800-2017 16.9.3). None for any other expression.
    pub(crate) fn sampled_call(&mut self, e: &Expr, sid: usize) -> R<Option<Expr>> {
        let ExprKind::SysCall(f, args) = &e.kind else { return Ok(None) };
        if f != "$sampled" {
            return Ok(None);
        }
        let [x] = args.as_slice() else { return self.err("$sampled takes one argument") };
        Ok(Some(self.sampled_plain(x, sid)?))
    }

    /// An expression on sampled values: names and selects of signals read their sampled copies.
    fn sampled_plain(&mut self, e: &Expr, sid: usize) -> R<Expr> {
        let sym = match &e.kind {
            ExprKind::Ident(n) => self.lookup(n, sid),
            ExprKind::Hier(p) => self.lookup_hier(p, sid),
            ExprKind::SysCall(f, _) if matches!(f.as_str(), "$past" | "$rose" | "$fell" | "$stable" | "$changed" | "$sampled") => {
                return self.unsupported(&format!("{f} inside $sampled outside a concurrent assertion"));
            }
            ExprKind::Call(..) | ExprKind::MethodCall(..) => return self.unsupported("$sampled of a function call outside a concurrent assertion"),
            _ => None,
        };
        if let Some(Sym::Sig(s)) = sym {
            return Ok(Expr::new(ExprKind::Ident(self.sample_sig(s, sid)?), e.line));
        }
        let mut out = e.clone();
        let mut err = None;
        out.for_each_child_mut(&mut |c| {
            if err.is_none() {
                match self.sampled_plain(c, sid) {
                    Ok(x) => *c = x,
                    Err(x) => err = Some(x),
                }
            }
        });
        match err {
            Some(x) => Err(x),
            None => Ok(out),
        }
    }

    /// The sampled copy of signal `s`, by its name in scope `sid` (`$smp<s>`).
    fn sample_sig(&mut self, s: u32, sid: usize) -> R<String> {
        let name = format!("$smp{s}");
        if self.scopes[sid].syms.contains_key(&name) {
            return Ok(name);
        }
        if matches!(self.sig_type(s), types::Type::Dyn { .. } | types::Type::Class(_) | types::Type::Str) {
            return self.unsupported("a queue, dynamic or associative array, string or class handle in a concurrent assertion");
        }
        let c = match self.sigs.sampled.get(&s) {
            Some(&c) => c,
            None => {
                let i = self.sig(s).clone();
                let words = 2 * rt::nw(i.width) as u64 * i.depth.max(1) as u64;
                if words > 1 << 20 {
                    return self.unsupported(&format!("a concurrent assertion reading '{}' (more than 8 MB)", i.name));
                }
                let c = self.new_signal(format!("{}$sampled", i.name), i.width, i.signed, i.depth, i.msb, i.lsb, i.arr_lo, i.kind);
                self.prog.names.pop();
                let ty = self.sig_type(s);
                self.sigs.types[c as usize] = ty;
                if i.real {
                    self.mark_real(c);
                }
                if self.sigs.two_state.contains(&s) {
                    self.sigs.two_state.insert(c);
                }
                if let Some(d) = self.sigs.md_dims.get(&s).cloned() {
                    self.sigs.md_dims.insert(c, d);
                }
                if let Some(d) = self.sigs.packed_dims.get(&s).cloned() {
                    self.sigs.packed_dims.insert(c, d);
                }
                if let Some(l) = self.sigs.layout.get(&s).cloned() {
                    self.sigs.layout.insert(c, l);
                }
                if self.sigs.desc_arrays.contains(&s) {
                    self.sigs.desc_arrays.insert(c);
                }
                let (from, to) = (self.sig(self.canon(s)).slot, self.sig(c).slot);
                self.prog.samples.push((from, to, words as u32, c));
                self.sigs.sampled.insert(s, c);
                c
            }
        };
        self.scopes[sid].syms.insert(name.clone(), Sym::Sig(c));
        if self.sigs.md_dims.contains_key(&c) || self.sigs.packed_dims.contains_key(&c) || self.layout(c).is_some_and(|l| l.fields.is_some()) {
            self.scopes[sid].syms.insert(format!("$flat:{name}"), Sym::Sig(c));
        }
        Ok(name)
    }

    /// `n` registers of the past values of `v` (sampled), shifted at each tick; returns the
    /// oldest (the value `n` ticks ago). They start as the type's default value.
    fn past_regs(&mut self, v: &Expr, n: u32, b: &mut Build, sid: usize) -> R<Expr> {
        let key = format!("{v:?}");
        let ty = self.type_of(v, sid)?;
        let (w, signed) = match ty {
            types::Type::Vec { w, signed } => (w, signed),
            types::Type::Real => return self.unsupported("a sampled value function of a real value"),
            _ => return self.unsupported("a sampled value function of this type"),
        };
        let clock = b.clock_index();
        if let Some((_, regs, _)) = b.pasts.iter().find(|(x, r, c)| format!("{x:?}") == key && r.len() >= n as usize && *c == clock) {
            return Ok(ExprKind::Ident(regs[n as usize - 1].clone()).into());
        }
        let two_state = self.is_two_state_expr(v, sid);
        let k = b.pasts.len();
        let id = b.id;
        let mut regs = Vec::new();
        for i in 0..n {
            let name = format!("$past{id}_{k}_{i}");
            let full = format!("{}.{name}", self.scopes[sid].name);
            let s = self.new_var(full, w, signed);
            self.prog.names.pop();
            if two_state {
                self.zero_init(s);
            }
            self.scopes[sid].syms.insert(name.clone(), Sym::Sig(s));
            regs.push(name);
        }
        let last = regs[n as usize - 1].clone();
        b.pasts.push((v.clone(), regs, clock));
        Ok(ExprKind::Ident(last).into())
    }

    /// Whether `e` reads only 2-state variables (its default value is 0, else x).
    fn is_two_state_expr(&self, e: &Expr, sid: usize) -> bool {
        let mut reads = Vec::new();
        self.reads_expr(e, sid, &mut reads);
        !reads.is_empty() && reads.iter().all(|(s, _)| self.sigs.two_state.contains(s))
    }
}

impl<'a> Compiler<'a> {
    /// A deferred immediate assertion (IEEE 1800-2017 16.4): the outcome goes to a hidden bit
    /// and an action process of its own is scheduled for the Reactive (`#0`) or Postponed
    /// (`final`) region; scheduled again before it runs, it reports the latest outcome only
    /// (16.4.2: an earlier report is flushed).
    pub(crate) fn deferred(&mut self, final_: bool, cover: bool, cond: &Expr, pass: &Stmt, fail: &Stmt, sid: usize) -> R<()> {
        let k = self.prog.procs.len();
        let name = format!("$deferred{k}");
        let full = format!("{}.{name}", self.scopes[sid].name);
        let s = self.new_var(full, 1, false);
        self.prog.names.pop();
        self.scopes[sid].syms.insert(name.clone(), Sym::Sig(s));
        let one = || -> Expr { ExprKind::Num(Number { size: Some(1), signed: false, base: 2, based: true, digits: "1".into(), fill: false }).into() };
        // (x or z is false)
        let ok: Expr = ExprKind::Binary(BinOp::CaseEq, Box::new(ExprKind::Unary(UnOp::RedOr, Box::new(cond.clone())).into()), Box::new(one())).into();
        let line = self.line;
        self.stmt(&Stmt::Assign { lhs: ExprKind::Ident(name.clone()).into(), rhs: ok, nonblocking: false, timing: None, line }, sid)?;
        // `cover`: only a success reports
        if cover && matches!(pass, Stmt::Null) {
            return Ok(());
        }
        let scope = self.scopes[sid].name.clone();
        // (not started at time 0; `Defer` schedules it)
        let p = self.begin_proc(scope, ProcClass::Postponed);
        let act = Stmt::If { cond: ExprKind::Ident(name).into(), then_s: Box::new(pass.clone()), else_s: Some(Box::new(fail.clone())), line };
        let r = self.stmt(&act, sid);
        self.emit(Instr::Halt);
        self.end_proc();
        r?;
        self.emit(Instr::Assert(rt::AssertOp::Defer { proc: p, postponed: final_ }));
        Ok(())
    }
}
