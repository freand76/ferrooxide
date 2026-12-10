//! Concurrent assertions (IEEE 1800-2017 16): sequences as automata over the ticks of the
//! assertion's clock, properties built from them, and the attempts of each assertion.
//!
//! A sequence is an automaton without empty transitions: each transition consumes one tick
//! whose leaves (boolean expressions on sampled values) satisfy its condition, and then does
//! its actions (match items: assignments to local variables, subroutine calls). An attempt
//! of a property is a tree of instances that ends true or false (or runs on); the running
//! parts of a sequence are threads, each with its own values of the local variables (its
//! frame, 16.10).
//!
//! The leaves and the values the actions assign depend on the frame they are evaluated in.
//! The compiled code evaluates them for the frames the attempts need (`Evals`): at a tick,
//! the attempts are stepped on a copy; if the step needed a frame not evaluated yet (a
//! frame made by an assignment at this tick), the compiled code evaluates the missing
//! frames and the step runs again, until one completes. An assertion without local
//! variables has one frame, the empty one, evaluated before the step.
//!
//! `first_match` (16.9.8) is a region of an automaton: entering it gives the thread a token
//! (in a hidden word of its frame, after the local variables), the same for the threads of
//! one instance; leaving it by a match ends, at the end of the tick, the threads still in
//! the region with that token.
//!
//! At the end of simulation (`finish`), running attempts end: a strong sequence that has
//! not matched fails, a weak one holds (16.12.2), `not` turning one into the other.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::rc::Rc;

/// A literal of a transition's condition: leaf `.0` is true (`.1`) or not true.
pub type Lit = (u32, bool);

/// An action of a transition (a match item), done in order after its tick matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Act {
    /// local variable `local` (`AssertDef::locals`) takes value `value` (`AssertDef::values`)
    Assign {
        /// the local variable
        local: u32,
        /// the value, evaluated in the frame at the start of the tick
        value: u32,
    },
    /// subroutine call `.0` (`AssertDef::calls`) runs in the Reactive region, its arguments
    /// the values of the tick
    Call(u32),
    /// the thread enters `first_match` region `.0`: it gets the token of its instance
    FmEnter(u32),
    /// the thread leaves `first_match` region `.0` by a match: at the end of the tick, the
    /// threads of its instance still in the region end
    FmExit(u32),
}

/// A transition of a sequence's automaton.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Edge {
    /// its condition: a conjunction of literals
    pub cond: Vec<Lit>,
    /// what it does when taken
    pub acts: Vec<Act>,
    /// the next state
    pub to: u32,
}

/// A sequence as an automaton over ticks.
#[derive(Clone, Debug, Default)]
pub struct Nfa {
    /// the states an attempt starts in (before its first tick)
    pub start: Vec<u32>,
    /// per state: an attempt that reaches it has matched
    pub accept: Vec<bool>,
    /// per state: its transitions
    pub trans: Vec<Vec<Edge>>,
}

impl Nfa {
    /// The number of states.
    pub fn states(&self) -> usize {
        self.accept.len()
    }
}

/// A property of an assertion; children are indexes into `AssertDef::props`.
#[derive(Clone, Debug)]
pub enum PropDef {
    /// holds when the sequence (`AssertDef::nfas` index) matches, fails when it cannot; at
    /// the end of simulation, one still running fails if `strong`
    Seq {
        /// the sequence
        nfa: u32,
        /// `strong(s)` (else weak)
        strong: bool,
    },
    /// holds when the property fails, fails when it holds
    Not(u32),
    /// both hold
    And(u32, u32),
    /// either holds
    Or(u32, u32),
    /// `ante |-> cons` (`next`: `|=>`): for each match of the antecedent sequence, the
    /// consequent property from the tick of the match (or the next one) must hold, with
    /// the local variables of the match
    Implies {
        /// the antecedent sequence (`AssertDef::nfas` index)
        ante: u32,
        /// `|=>`: the consequent starts at the tick after the match
        next: bool,
        /// the consequent property
        cons: u32,
    },
    /// `if (leaf) a else b` (no `else`: true)
    If(u32, u32, Option<u32>),
    /// the property after the assignments (initializers of local variables, evaluated at
    /// its first tick)
    Init(Vec<Act>, u32),
    /// `accept_on`/`reject_on` (16.12.14): the property, ended as a (vacuous) success if
    /// `accept`, else as a failure, at a tick where the abort condition (leaf `cond`) holds,
    /// and (asynchronous ones) when `AssertState::abort` tells that it became true between
    /// the ticks
    Abort {
        /// the leaf of the condition
        cond: u32,
        /// `accept_on` (else `reject_on`)
        accept: bool,
        /// an asynchronous one: its index (`AssertOp::Abort`)
        key: Option<u32>,
        /// the property
        p: u32,
    },
}

/// A part of memory read or written by an assertion: `words` words at `slot`, at `off` in
/// the frame or the evaluated values.
#[derive(Clone, Copy, Debug, Default)]
pub struct Part {
    /// the slot (value words, then unknown words)
    pub slot: u32,
    /// its offset in the frame or values
    pub off: u32,
    /// its number of words
    pub words: u32,
}

/// An assertion: its property (the last of `props`), sequences and kind.
#[derive(Clone, Debug, Default)]
pub struct AssertDef {
    /// the sequences
    pub nfas: Vec<Nfa>,
    /// the properties (children before their parents)
    pub props: Vec<PropDef>,
    /// `cover`: only non-vacuous successes count as passes
    pub cover: bool,
    /// `cover sequence`: every match of the sequence of an attempt counts
    pub all_matches: bool,
    /// the local variables: their hidden variables and places in a frame
    pub locals: Vec<Part>,
    /// the frame of an attempt's start (local variables not assigned yet)
    pub init_frame: Vec<u64>,
    /// the values that actions use (assigned values, call arguments): their hidden
    /// variables, evaluated in a frame with the leaves
    pub values: Vec<Part>,
    /// per subroutine call of a match item: the values that are its arguments
    pub calls: Vec<Vec<u32>>,
    /// the 32-bit variables of the counts of a tick: passes, failures, calls to run
    pub counts: [u32; 3],
    /// the number of `first_match` regions (their tokens follow the local variables in a
    /// frame)
    pub regions: u32,
    /// a procedural assertion (16.14.6): attempts start from the queue (`queue`), each with
    /// its frame
    pub queued: bool,
    /// the local variables (indexes into `locals`) whose values a queued attempt takes from
    /// memory when it is queued (the automatic variables of the procedure)
    pub captures: Vec<u32>,
    /// the outcomes are kept, with their attempts' frames, for the action blocks
    /// (`AssertState::next_outcome`)
    pub outcomes: bool,
    /// every attempt is decided at the tick it starts (`make_instant`): its outcome comes
    /// from the leaves alone (`instant_outcome`), no attempt runs on
    pub instant: bool,
    /// an instant assertion's sequences: per automaton, its matches at the first tick as the
    /// range of `firsts` holding them, each a range of `lits` (one conjunction a match)
    pub matches: Vec<(u32, u32)>,
    /// see `matches`
    pub firsts: Vec<(u32, u32)>,
    /// see `matches`
    pub lits: Vec<Lit>,
}

impl AssertDef {
    /// The number of words of the evaluated values.
    pub fn value_words(&self) -> usize {
        self.values.last().map_or(0, |p| (p.off + p.words) as usize)
    }

    /// The number of words of a frame that evaluations depend on (the local variables).
    pub fn local_words(&self) -> usize {
        self.locals.last().map_or(0, |p| (p.off + p.words) as usize)
    }

    /// Mark the assertion `instant` if every attempt is decided at the tick it starts, with
    /// the tables of its sequences' matches (`matches`).
    pub fn make_instant(&mut self) {
        self.instant = self.is_instant();
        if !self.instant {
            return;
        }
        for a in &self.nfas {
            let from = self.firsts.len() as u32;
            for &s in &a.start {
                for e in a.trans[s as usize].iter().filter(|e| a.accept[e.to as usize]) {
                    self.firsts.push((self.lits.len() as u32, (self.lits.len() + e.cond.len()) as u32));
                    self.lits.extend_from_slice(&e.cond);
                }
            }
            self.matches.push((from, self.firsts.len() as u32));
        }
    }

    /// Every attempt is decided at the tick it starts: no local variables, match items or
    /// `first_match` regions; each sequence (an antecedent's of `|->`, not `|=>`) matches or
    /// fails at its first tick.
    fn is_instant(&self) -> bool {
        if !self.locals.is_empty() || self.regions > 0 || !self.calls.is_empty() || self.queued || self.all_matches || self.outcomes {
            return false;
        }
        let one_tick = |n: u32| {
            let a = &self.nfas[n as usize];
            a.start.iter().all(|&s| a.trans[s as usize].iter().all(|e| e.acts.is_empty() && a.trans[e.to as usize].is_empty()))
        };
        self.props.iter().all(|p| match p {
            PropDef::Seq { nfa, .. } => one_tick(*nfa),
            PropDef::Implies { ante, next, .. } => !next && one_tick(*ante),
            PropDef::Init(acts, _) => acts.is_empty(),
            PropDef::Not(_) | PropDef::And(..) | PropDef::Or(..) | PropDef::If(..) | PropDef::Abort { .. } => true,
        })
    }

    /// The outcome of an attempt of an instant assertion (`make_instant`) at its tick, where
    /// `leaf` tells which leaves are true: as `Inst::step` would decide it.
    pub fn instant_outcome(&self, leaf: &dyn Fn(u32) -> bool) -> Outcome {
        self.instant_prop(self.props.len() as u32 - 1, leaf)
    }

    /// `instant_outcome` of property `p`.
    fn instant_prop(&self, p: u32, leaf: &dyn Fn(u32) -> bool) -> Outcome {
        let matched = |n: u32| {
            let (a, b) = self.matches[n as usize];
            self.firsts[a as usize..b as usize].iter().any(|&(x, y)| self.lits[x as usize..y as usize].iter().all(|&(l, pos)| leaf(l) == pos))
        };
        match self.props[p as usize] {
            PropDef::Seq { nfa, .. } => {
                if matched(nfa) {
                    Outcome::Pass { vacuous: false }
                } else {
                    Outcome::Fail
                }
            }
            PropDef::Not(a) => negate(self.instant_prop(a, leaf)),
            PropDef::And(a, b) => and_of(Some(self.instant_prop(a, leaf)), Some(self.instant_prop(b, leaf))).unwrap(),
            PropDef::Or(a, b) => or_of(Some(self.instant_prop(a, leaf)), Some(self.instant_prop(b, leaf))).unwrap(),
            // (the consequent of a match: its outcome; no match: a vacuous success)
            PropDef::Implies { ante, cons, .. } => {
                if matched(ante) {
                    self.instant_prop(cons, leaf)
                } else {
                    Outcome::Pass { vacuous: true }
                }
            }
            PropDef::If(c, a, b) => match if leaf(c) { Some(a) } else { b } {
                Some(q) => self.instant_prop(q, leaf),
                None => Outcome::Pass { vacuous: true },
            },
            PropDef::Init(_, q) => self.instant_prop(q, leaf),
            PropDef::Abort { cond, accept, p, .. } => {
                if leaf(cond) {
                    Inst::aborted(accept)
                } else {
                    self.instant_prop(p, leaf)
                }
            }
        }
    }

    /// The numbers of passes and of failures outcome `o` of an attempt counts for.
    pub fn tally(&self, o: Outcome) -> (u32, u32) {
        match o {
            Outcome::Pass { vacuous } if !(vacuous && self.cover) => (1, 0),
            Outcome::Fail if !self.cover => (0, 1),
            _ => (0, 0),
        }
    }
}

/// The states of an automaton a thread is in.
#[derive(Clone, Debug, Default)]
struct Bits(Vec<u64>);

impl Bits {
    /// An empty set for `n` states.
    fn new(n: usize) -> Bits {
        Bits(vec![0; n.div_ceil(64)])
    }
    /// Add state `i`.
    fn set(&mut self, i: u32) {
        self.0[i as usize >> 6] |= 1 << (i & 63);
    }
    /// The states in the set, ascending.
    fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        self.0.iter().enumerate().flat_map(|(k, &w)| {
            let mut w = w;
            std::iter::from_fn(move || {
                if w == 0 {
                    return None;
                }
                let b = w.trailing_zeros();
                w &= w - 1;
                Some(k as u32 * 64 + b)
            })
        })
    }
}

/// The values of local variables (`AssertDef::locals`, words as in memory).
pub type Frame = Vec<u64>;

/// The threads of a sequence: the states reached, by frame.
type Threads = BTreeMap<Frame, Bits>;

/// The leaves and values evaluated in a frame.
#[derive(Clone, Debug, Default)]
pub struct Ev {
    /// bit i: leaf i is true
    pub leaves: Vec<u64>,
    /// the values (`AssertDef::values`), words as in memory
    pub values: Vec<u64>,
}

impl Ev {
    /// Leaf `l` is true.
    fn leaf(&self, l: u32) -> bool {
        self.leaves.get(l as usize / 64).is_some_and(|w| (w >> (l % 64)) & 1 == 1)
    }
}

/// The evaluations of a tick and what a step of the attempts asked for.
#[derive(Clone, Debug, Default)]
struct Evals {
    /// the frames evaluated at this tick
    cache: HashMap<Frame, Rc<Ev>>,
    /// frames to evaluate, oldest first
    missing: VecDeque<Frame>,
    /// the frames asked for at this tick (evaluated or in `missing`)
    asked: HashSet<Frame>,
    /// the step being made needed a frame not evaluated
    incomplete: bool,
    /// the subroutine calls of the step: (call, its arguments' words)
    fired: Vec<(u32, Vec<u64>)>,
    /// stands for a frame not evaluated: no leaf true, values zero
    none: Rc<Ev>,
    /// the words of a frame that evaluations depend on (`AssertDef::local_words`)
    key: usize,
    /// the tokens given at this step: by region and frame entering it
    tokens: HashMap<(u32, Frame), u64>,
    /// the next token to give
    serial: u64,
    /// the instances (region, token) whose threads end at the end of the tick
    killed: Vec<(u32, u64)>,
}

impl Evals {
    /// The evaluation of frame `f`; one that stands for it if it is not evaluated (the
    /// step is incomplete, the frame is asked for).
    fn get(&mut self, f: &[u64]) -> Rc<Ev> {
        let f = &f[..self.key];
        if let Some(e) = self.cache.get(f) {
            return e.clone();
        }
        self.incomplete = true;
        if self.asked.insert(f.to_vec()) {
            self.missing.push_back(f.to_vec());
        }
        self.none.clone()
    }
}

/// Frame `f` after actions `acts` with the values of `ev` (calls go to `cx`).
fn apply(def: &AssertDef, f: &[u64], ev: &Ev, acts: &[Act], cx: &mut Evals) -> Frame {
    let mut out = f.to_vec();
    for a in acts {
        match *a {
            Act::Assign { local, value } => {
                let (l, v) = (def.locals[local as usize], def.values[value as usize]);
                let n = l.words.min(v.words) as usize;
                out[l.off as usize..l.off as usize + n].copy_from_slice(&ev.values[v.off as usize..v.off as usize + n]);
            }
            Act::Call(k) => {
                let mut args = Vec::new();
                for &v in &def.calls[k as usize] {
                    let p = def.values[v as usize];
                    args.extend_from_slice(&ev.values[p.off as usize..(p.off + p.words) as usize]);
                }
                cx.fired.push((k, args));
            }
            Act::FmEnter(k) => {
                let at = def.local_words() + k as usize;
                let n = cx.tokens.len() as u64;
                let t = *cx.tokens.entry((k, f.to_vec())).or_insert(cx.serial + n + 1);
                out[at] = t;
            }
            Act::FmExit(k) => {
                let at = def.local_words() + k as usize;
                if !cx.killed.contains(&(k, out[at])) {
                    cx.killed.push((k, out[at]));
                }
                out[at] = 0;
            }
        }
    }
    out
}

/// One tick of automaton `nfa` from threads `cur` (None: from its start, in frame `frame`):
/// the threads after it and the frames of the matches at this tick.
fn advance(def: &AssertDef, nfa: &Nfa, cur: Option<&Threads>, frame: &[u64], cx: &mut Evals) -> (Threads, Vec<Frame>) {
    let mut next = Threads::new();
    let mut matches: Vec<Frame> = Vec::new();
    let mut from = |f: &[u64], states: &mut dyn Iterator<Item = u32>, cx: &mut Evals| {
        let ev = cx.get(f);
        for s in states {
            for e in &nfa.trans[s as usize] {
                if !e.cond.iter().all(|&(l, pos)| ev.leaf(l) == pos) {
                    continue;
                }
                let nf = if e.acts.is_empty() { f.to_vec() } else { apply(def, f, &ev, &e.acts, cx) };
                let to = e.to as usize;
                if nfa.accept[to] && !matches.contains(&nf) {
                    matches.push(nf.clone());
                }
                // (a state without transitions only matters for its match, now)
                if !nfa.trans[to].is_empty() {
                    next.entry(nf).or_insert_with(|| Bits::new(nfa.states())).set(e.to);
                }
            }
        }
    };
    let killed = std::mem::take(&mut cx.killed);
    match cur {
        Some(t) => {
            for (f, bits) in t {
                from(f, &mut bits.iter(), cx);
            }
        }
        None => from(frame, &mut nfa.start.iter().copied(), cx),
    }
    // (first_match: the instances that matched end)
    let done = std::mem::replace(&mut cx.killed, killed);
    if !done.is_empty() {
        let base = def.local_words();
        next.retain(|f, _| !done.iter().any(|&(k, t)| f[base + k as usize] == t));
    }
    (next, matches)
}

/// The result of an instance after a tick: None while it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// the property held
    Pass {
        /// without a match of an implication's antecedent
        vacuous: bool,
    },
    /// the property failed
    Fail,
}

/// A running instance of a property.
#[derive(Clone, Debug)]
enum Inst {
    /// a sequence: its threads (None before its first tick, which starts in `frame`)
    Seq {
        /// the sequence
        nfa: u32,
        /// its threads
        cur: Option<Threads>,
        /// the frame it starts in
        frame: Frame,
        /// `strong(s)`
        strong: bool,
    },
    /// the negation of an instance
    Not(Box<Inst>),
    /// both: the instances and their outcomes so far
    And(Box<Inst>, Box<Inst>, Option<Outcome>, Option<Outcome>),
    /// either: the instances and their outcomes so far
    Or(Box<Inst>, Box<Inst>, Option<Outcome>, Option<Outcome>),
    /// an implication
    Implies {
        /// the antecedent sequence
        ante: u32,
        /// the antecedent's threads (None before its first tick); empty: it can match no
        /// more
        cur: Option<Threads>,
        /// the frame the antecedent starts in
        frame: Frame,
        /// `|=>`
        next: bool,
        /// the consequent property
        cons: u32,
        /// running consequents
        obl: Vec<Inst>,
        /// the frames of the antecedent's matches at the last tick (`|=>`: consequents
        /// start now)
        pending: Vec<Frame>,
        /// a consequent passed non-vacuously (else a success is vacuous, IEEE 1800-2017
        /// 16.14.8)
        started: bool,
    },
    /// a property before its first tick (`if`, `Init`), with its frame
    Fresh(u32, Frame),
    /// `accept_on`/`reject_on`
    Abort {
        /// the property
        inner: Box<Inst>,
        /// the frame the condition is evaluated in
        frame: Frame,
        /// the leaf of the condition
        cond: u32,
        /// `accept_on`
        accept: bool,
        /// an asynchronous one: its index
        key: Option<u32>,
    },
}

/// A new instance of property `p` in frame `f`.
fn inst(def: &AssertDef, p: u32, f: Frame) -> Inst {
    match def.props[p as usize] {
        PropDef::Seq { nfa, strong } => Inst::Seq { nfa, cur: None, frame: f, strong },
        PropDef::Not(a) => Inst::Not(Box::new(inst(def, a, f))),
        PropDef::And(a, b) => Inst::And(Box::new(inst(def, a, f.clone())), Box::new(inst(def, b, f)), None, None),
        PropDef::Or(a, b) => Inst::Or(Box::new(inst(def, a, f.clone())), Box::new(inst(def, b, f)), None, None),
        PropDef::Implies { ante, next, cons } => Inst::Implies { ante, cur: None, frame: f, next, cons, obl: Vec::new(), pending: Vec::new(), started: false },
        PropDef::If(..) | PropDef::Init(..) => Inst::Fresh(p, f),
        PropDef::Abort { cond, accept, key, p } => Inst::Abort { inner: Box::new(inst(def, p, f.clone())), frame: f, cond, accept, key },
    }
}

/// `o` negated.
fn negate(o: Outcome) -> Outcome {
    match o {
        Outcome::Pass { .. } => Outcome::Fail,
        Outcome::Fail => Outcome::Pass { vacuous: false },
    }
}

/// The outcome of `and` from its sides' outcomes (None: not decided).
fn and_of(ra: Option<Outcome>, rb: Option<Outcome>) -> Option<Outcome> {
    match (ra, rb) {
        (Some(Outcome::Fail), _) | (_, Some(Outcome::Fail)) => Some(Outcome::Fail),
        (Some(Outcome::Pass { vacuous: va }), Some(Outcome::Pass { vacuous: vb })) => Some(Outcome::Pass { vacuous: va && vb }),
        _ => None,
    }
}

/// The outcome of `or` from its sides' outcomes (None: not decided): non-vacuous if either
/// side passes non-vacuously (IEEE 1800-2017 16.14.8); a vacuous pass waits for a side still
/// running.
fn or_of(ra: Option<Outcome>, rb: Option<Outcome>) -> Option<Outcome> {
    let pass = |r: Option<Outcome>, vac: bool| matches!(r, Some(Outcome::Pass { vacuous }) if vacuous == vac);
    if pass(ra, false) || pass(rb, false) {
        return Some(Outcome::Pass { vacuous: false });
    }
    match (ra, rb) {
        (Some(Outcome::Fail), Some(Outcome::Fail)) => Some(Outcome::Fail),
        (None, _) | (_, None) => None,
        _ => Some(Outcome::Pass { vacuous: true }),
    }
}

impl Inst {
    /// Advance by one tick: the outcome once it is decided.
    fn step(&mut self, def: &AssertDef, cx: &mut Evals) -> Option<Outcome> {
        match self {
            Inst::Seq { nfa, cur, frame, .. } => {
                let (next, acc) = advance(def, &def.nfas[*nfa as usize], cur.as_ref(), frame, cx);
                if !acc.is_empty() {
                    return Some(Outcome::Pass { vacuous: false });
                }
                if next.is_empty() {
                    return Some(Outcome::Fail);
                }
                *cur = Some(next);
                None
            }
            Inst::Not(a) => a.step(def, cx).map(negate),
            Inst::And(a, b, ra, rb) => {
                if ra.is_none() {
                    *ra = a.step(def, cx);
                }
                if rb.is_none() {
                    *rb = b.step(def, cx);
                }
                and_of(*ra, *rb)
            }
            Inst::Or(a, b, ra, rb) => {
                if ra.is_none() {
                    *ra = a.step(def, cx);
                }
                if rb.is_none() {
                    *rb = b.step(def, cx);
                }
                or_of(*ra, *rb)
            }
            Inst::Abort { inner, frame, cond, accept, .. } => {
                let ev = cx.get(frame);
                if ev.leaf(*cond) {
                    return Some(Self::aborted(*accept));
                }
                inner.step(def, cx)
            }
            Inst::Fresh(p, f) => {
                let ev = cx.get(f);
                match &def.props[*p as usize] {
                    PropDef::If(c, a, b) => match if ev.leaf(*c) { Some(*a) } else { *b } {
                        Some(q) => *self = inst(def, q, std::mem::take(f)),
                        None => return Some(Outcome::Pass { vacuous: true }),
                    },
                    PropDef::Init(acts, q) => {
                        let nf = apply(def, f, &ev, acts, cx);
                        *self = inst(def, *q, nf);
                    }
                    _ => unreachable!("only `if` and `Init` start fresh"),
                }
                self.step(def, cx)
            }
            Inst::Implies { ante, cur, frame, next, cons, obl, pending, started } => {
                // the consequents started before, then those of matches at the last tick
                let mut failed = false;
                let mut nonvac = false;
                obl.retain_mut(|o| match o.step(def, cx) {
                    None => true,
                    Some(Outcome::Pass { vacuous }) => {
                        nonvac |= !vacuous;
                        false
                    }
                    Some(Outcome::Fail) => {
                        failed = true;
                        false
                    }
                });
                let mut start = |f: Frame, obl: &mut Vec<Inst>, cx: &mut Evals| {
                    let mut o = inst(def, *cons, f);
                    match o.step(def, cx) {
                        None => obl.push(o),
                        Some(Outcome::Fail) => failed = true,
                        Some(Outcome::Pass { vacuous }) => nonvac |= !vacuous,
                    }
                };
                for f in std::mem::take(pending) {
                    start(f, obl, cx);
                }
                // the antecedent; a match starts a consequent now (`|->`) or at the next tick
                if cur.as_ref().is_none_or(|c| !c.is_empty()) {
                    let (n, acc) = advance(def, &def.nfas[*ante as usize], cur.as_ref(), frame, cx);
                    *cur = Some(n);
                    if *next {
                        *pending = acc;
                    } else {
                        for f in acc {
                            start(f, obl, cx);
                        }
                    }
                }
                *started |= nonvac;
                if failed {
                    return Some(Outcome::Fail);
                }
                let ante_done = cur.as_ref().is_some_and(|c| c.is_empty());
                (ante_done && obl.is_empty() && pending.is_empty()).then_some(Outcome::Pass { vacuous: !*started })
            }
        }
    }

    /// The outcome of an aborted property.
    fn aborted(accept: bool) -> Outcome {
        if accept {
            Outcome::Pass { vacuous: true }
        } else {
            Outcome::Fail
        }
    }

    /// The condition of asynchronous abort `k` became true between the ticks: the instance's
    /// outcome, once decided (the parts aborted end).
    fn abort(&mut self, k: u32) -> Option<Outcome> {
        match self {
            Inst::Abort { accept, key: Some(x), .. } if *x == k => Some(Self::aborted(*accept)),
            Inst::Abort { inner, .. } => inner.abort(k),
            Inst::Not(a) => a.abort(k).map(negate),
            Inst::And(a, b, ra, rb) => {
                if ra.is_none() {
                    *ra = a.abort(k);
                }
                if rb.is_none() {
                    *rb = b.abort(k);
                }
                and_of(*ra, *rb)
            }
            Inst::Or(a, b, ra, rb) => {
                if ra.is_none() {
                    *ra = a.abort(k);
                }
                if rb.is_none() {
                    *rb = b.abort(k);
                }
                or_of(*ra, *rb)
            }
            Inst::Implies { cur, obl, pending, started, .. } => {
                let mut failed = false;
                obl.retain_mut(|o| match o.abort(k) {
                    None => true,
                    Some(Outcome::Pass { vacuous }) => {
                        *started |= !vacuous;
                        false
                    }
                    Some(Outcome::Fail) => {
                        failed = true;
                        false
                    }
                });
                if failed {
                    return Some(Outcome::Fail);
                }
                let ante_done = cur.as_ref().is_some_and(|c| c.is_empty());
                (ante_done && obl.is_empty() && pending.is_empty()).then_some(Outcome::Pass { vacuous: !*started })
            }
            Inst::Seq { .. } | Inst::Fresh(..) => None,
        }
    }

    /// The outcome when simulation ends with the instance running (no more ticks): a strong
    /// sequence that has not matched fails, a weak one holds; a consequent that would start
    /// at the next tick never starts.
    fn finish(&self) -> Outcome {
        match self {
            Inst::Seq { strong, .. } => {
                if *strong {
                    Outcome::Fail
                } else {
                    Outcome::Pass { vacuous: false }
                }
            }
            Inst::Not(a) => negate(a.finish()),
            Inst::And(a, b, ra, rb) => and_of(Some(ra.unwrap_or_else(|| a.finish())), Some(rb.unwrap_or_else(|| b.finish()))).unwrap(),
            Inst::Or(a, b, ra, rb) => or_of(Some(ra.unwrap_or_else(|| a.finish())), Some(rb.unwrap_or_else(|| b.finish()))).unwrap(),
            Inst::Implies { obl, started, .. } => {
                let mut nonvac = *started;
                for o in obl {
                    match o.finish() {
                        Outcome::Fail => return Outcome::Fail,
                        Outcome::Pass { vacuous } => nonvac |= !vacuous,
                    }
                }
                Outcome::Pass { vacuous: !nonvac }
            }
            Inst::Fresh(..) => Outcome::Pass { vacuous: true },
            Inst::Abort { inner, .. } => inner.finish(),
        }
    }
}

/// An attempt: its instance and the frame it started in.
type Attempt = (Inst, Frame);

/// The running attempts of one assertion.
#[derive(Clone, Debug, Default)]
pub struct AssertState {
    /// the running attempts
    attempts: Vec<Attempt>,
    /// `cover sequence`: the threads of each attempt
    seqs: Vec<Threads>,
    /// the evaluations of the tick
    evals: Evals,
    /// the frames of the attempts that start at this tick
    start: Vec<Frame>,
    /// the frame being evaluated (`next_frame`)
    cur: Frame,
    /// the subroutine calls of match items to run, oldest first
    calls: VecDeque<(u32, Vec<u64>)>,
    /// the steps tried at this tick
    rounds: u32,
    /// a procedural assertion: the attempts queued, with the time they were queued at
    queue: Vec<(u64, Frame)>,
    /// with captured values (`AssertDef::captures`): the outcomes whose action blocks are to
    /// run, oldest first (passed, the attempt's frame)
    outcomes: VecDeque<(bool, Frame)>,
}

/// The result of a step: passes, failures, outcomes (with captured values).
type Stepped = (u32, u32, Vec<(bool, Frame)>);

impl AssertState {
    /// A tick begins: nothing evaluated; attempts start in frames `start`.
    pub fn begin(&mut self, def: &AssertDef, start: Vec<Frame>) {
        let e = &mut self.evals;
        e.cache.clear();
        e.missing.clear();
        e.asked.clear();
        e.key = def.local_words();
        if e.none.values.len() != def.value_words() {
            e.none = Rc::new(Ev { leaves: Vec::new(), values: vec![0; def.value_words()] });
        }
        self.start = start;
        self.rounds = 0;
    }

    /// Queue an attempt of a procedural assertion at time `now`, with the values `mem` has
    /// for the captured local variables.
    pub fn enqueue(&mut self, def: &AssertDef, now: u64, mem: &[u64]) {
        let mut f = def.init_frame.clone();
        for &c in &def.captures {
            let p = def.locals[c as usize];
            f[p.off as usize..(p.off + p.words) as usize].copy_from_slice(&mem[p.slot as usize..(p.slot + p.words) as usize]);
        }
        self.queue.push((now, f));
    }

    /// The procedure of a procedural assertion runs again at time `now`: the attempts it
    /// queued in this time step are dropped (16.14.6.2).
    pub fn flush(&mut self, now: u64) {
        self.queue.retain(|q| q.0 != now);
    }

    /// The queued attempts (they start at this tick).
    pub fn take_queue(&mut self) -> Vec<Frame> {
        std::mem::take(&mut self.queue).into_iter().map(|q| q.1).collect()
    }

    /// The next frame to evaluate (it becomes the one `feed` gives the evaluation of), if
    /// any.
    pub fn next_frame(&mut self) -> Option<&Frame> {
        self.cur = self.evals.missing.pop_front()?;
        Some(&self.cur)
    }

    /// The evaluation of the frame `next_frame` gave (or of the empty frame, without local
    /// variables).
    pub fn feed(&mut self, ev: Ev) {
        let f = std::mem::take(&mut self.cur);
        let f = f[..self.evals.key.min(f.len())].to_vec();
        self.evals.asked.insert(f.clone());
        self.evals.cache.insert(f, Rc::new(ev));
    }

    /// Step the attempts by the tick (the new ones first started). Returns the numbers of
    /// passes and of failures, or None if a frame is to be evaluated first (`next_frame`)
    /// and the step is to be made again.
    pub fn run(&mut self, def: &AssertDef) -> Option<(u32, u32)> {
        self.evals.incomplete = false;
        self.evals.fired.clear();
        self.evals.tokens.clear();
        self.rounds += 1;
        // (without local variables, the one frame is evaluated: the step completes)
        if def.locals.is_empty() {
            let r = Self::step(&mut self.attempts, &mut self.seqs, def, &mut self.evals, &self.start);
            debug_assert!(!self.evals.incomplete);
            return Some(self.commit(r));
        }
        let (mut attempts, mut seqs) = (self.attempts.clone(), self.seqs.clone());
        let r = Self::step(&mut attempts, &mut seqs, def, &mut self.evals, &self.start);
        // (a step that keeps asking: given up on, as it is)
        if self.evals.incomplete && !self.evals.missing.is_empty() && self.rounds < 10_000 {
            return None;
        }
        self.attempts = attempts;
        self.seqs = seqs;
        Some(self.commit(r))
    }

    /// Keep what a completed step made: calls, outcomes, tokens given.
    fn commit(&mut self, (pass, fail, outs): Stepped) -> (u32, u32) {
        self.calls.extend(self.evals.fired.drain(..));
        self.outcomes.extend(outs);
        self.evals.serial += self.evals.tokens.len() as u64;
        (pass, fail)
    }

    /// The step of `run` on `attempts` and `seqs`.
    fn step(attempts: &mut Vec<Attempt>, seqs: &mut Vec<Threads>, def: &AssertDef, cx: &mut Evals, start: &[Frame]) -> Stepped {
        let (mut pass, mut fail) = (0, 0);
        let mut outs = Vec::new();
        let top = def.props.len() as u32 - 1;
        if def.all_matches {
            // every match of every attempt
            let PropDef::Seq { nfa: n, .. } = def.props[top as usize] else { unreachable!() };
            let nfa = &def.nfas[n as usize];
            let mut out = Vec::with_capacity(seqs.len() + 1);
            for s in std::mem::take(seqs) {
                let (next, acc) = advance(def, nfa, Some(&s), &[], cx);
                pass += !acc.is_empty() as u32;
                if !next.is_empty() {
                    out.push(next);
                }
            }
            for f in start {
                let (first, acc) = advance(def, nfa, None, f, cx);
                pass += !acc.is_empty() as u32;
                if !first.is_empty() {
                    out.push(first);
                }
            }
            *seqs = out;
            return (pass, 0, outs);
        }
        for f in start {
            attempts.push((inst(def, top, f.clone()), f.clone()));
        }
        let captures = def.outcomes;
        attempts.retain_mut(|(a, f)| match a.step(def, cx) {
            None => true,
            Some(o) => {
                Self::count(def, o, &mut pass, &mut fail, captures.then_some((&mut outs, &*f)));
                false
            }
        });
        (pass, fail, outs)
    }

    /// Count outcome `o` of an attempt (and keep it with its frame, with captured values).
    fn count(def: &AssertDef, o: Outcome, pass: &mut u32, fail: &mut u32, outs: Option<(&mut Vec<(bool, Frame)>, &Frame)>) {
        let (p, x) = def.tally(o);
        if p + x == 0 {
            return;
        }
        *pass += p;
        *fail += x;
        let ok = p > 0;
        if let Some((v, f)) = outs {
            v.push((ok, f.clone()));
        }
    }

    /// Simulation ends: the running attempts end (`Inst::finish`); returns the number of
    /// failures (successes are not counted: they would be reported after the end).
    pub fn finish(&mut self, def: &AssertDef) -> u32 {
        let mut fail = 0;
        let mut outs = Vec::new();
        let captures = def.outcomes;
        for (a, f) in std::mem::take(&mut self.attempts) {
            if a.finish() == Outcome::Fail {
                let mut pass = 0;
                Self::count(def, Outcome::Fail, &mut pass, &mut fail, captures.then_some((&mut outs, &f)));
            }
        }
        self.seqs.clear();
        self.outcomes.extend(outs);
        fail
    }

    /// The condition of asynchronous abort `k` became true: the attempts it decides end;
    /// returns the numbers of passes and of failures.
    pub fn abort(&mut self, def: &AssertDef, k: u32) -> (u32, u32) {
        let (mut pass, mut fail) = (0, 0);
        let mut outs = Vec::new();
        let captures = def.outcomes;
        self.attempts.retain_mut(|(a, f)| match a.abort(k) {
            None => true,
            Some(o) => {
                Self::count(def, o, &mut pass, &mut fail, captures.then_some((&mut outs, &*f)));
                false
            }
        });
        self.outcomes.extend(outs);
        (pass, fail)
    }

    /// The number of subroutine calls of match items to run.
    pub fn pending_calls(&self) -> usize {
        self.calls.len()
    }

    /// The next subroutine call of a match item to run: the call and its arguments' words
    /// (`AssertDef::calls`).
    pub fn next_call(&mut self) -> Option<(u32, Vec<u64>)> {
        self.calls.pop_front()
    }

    /// The next outcome whose action block is to run (with captured values): passed, and
    /// the frame of its attempt.
    pub fn next_outcome(&mut self) -> Option<(bool, Frame)> {
        self.outcomes.pop_front()
    }

    /// `disable iff`: the running attempts end without a result.
    pub fn disable(&mut self) {
        self.attempts.clear();
        self.seqs.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An edge without actions.
    fn edge(cond: Vec<Lit>, to: u32) -> Edge {
        Edge { cond, acts: vec![], to }
    }

    /// a sequence of one leaf per tick: leaf 0, then leaf 1 at the next tick
    fn two_ticks() -> Nfa {
        Nfa { start: vec![0], accept: vec![false, false, true], trans: vec![vec![edge(vec![(0, true)], 1)], vec![edge(vec![(1, true)], 2)], vec![]] }
    }

    fn run(def: &AssertDef, ticks: &[&[bool]]) -> Vec<(u32, u32)> {
        let mut st = AssertState::default();
        ticks
            .iter()
            .map(|t| {
                st.begin(def, vec![def.init_frame.clone()]);
                let mut leaves = vec![0u64];
                for (i, &b) in t.iter().enumerate() {
                    leaves[0] |= (b as u64) << i;
                }
                st.feed(Ev { leaves, values: vec![] });
                st.run(def).unwrap()
            })
            .collect()
    }

    #[test]
    fn sequence_property() {
        let def = AssertDef { nfas: vec![two_ticks()], props: vec![PropDef::Seq { nfa: 0, strong: false }], ..Default::default() };
        // the attempt of tick 0 passes at tick 1; those of ticks 1 and 2 fail at tick 2
        let r = run(&def, &[&[true, false], &[true, true], &[false, false], &[false, false]]);
        assert_eq!(r, vec![(0, 0), (1, 0), (0, 2), (0, 1)]);
    }

    #[test]
    fn implication() {
        // leaf0 |=> leaf1
        let one = |l| Nfa { start: vec![0], accept: vec![false, true], trans: vec![vec![edge(vec![(l, true)], 1)], vec![]] };
        let def = AssertDef { nfas: vec![one(0), one(1)], props: vec![PropDef::Seq { nfa: 1, strong: false }, PropDef::Implies { ante: 0, next: true, cons: 0 }], ..Default::default() };
        let r = run(&def, &[&[false, false], &[true, false], &[false, true], &[true, false], &[false, false]]);
        // tick 0: vacuous pass; 1: a, pending; 2: b holds -> pass, and !a vacuous -> pass;
        // 3: a; 4: b missing -> fail, !a vacuous pass
        assert_eq!(r, vec![(1, 0), (0, 0), (2, 0), (0, 0), (1, 1)]);
    }

    #[test]
    fn local_variable() {
        // (1, x = v) |-> ##[1:2] (leaf: w == x), one local of one word (no unknown word in
        // this test's frames); the leaf is evaluated per frame by the "compiled code" below
        let ante = Nfa { start: vec![0], accept: vec![false, true], trans: vec![vec![Edge { cond: vec![], acts: vec![Act::Assign { local: 0, value: 0 }], to: 1 }], vec![]] };
        let cons = Nfa {
            start: vec![0],
            accept: vec![false, false, true],
            trans: vec![vec![edge(vec![], 1)], vec![edge(vec![(0, true)], 2), edge(vec![(0, false)], 3)], vec![], vec![edge(vec![(0, true)], 2)]],
        };
        let mut cons = cons;
        cons.accept.push(false);
        let def = AssertDef {
            nfas: vec![ante, cons],
            props: vec![PropDef::Seq { nfa: 1, strong: false }, PropDef::Implies { ante: 0, next: false, cons: 0 }],
            locals: vec![Part { slot: 0, off: 0, words: 1 }],
            init_frame: vec![0],
            values: vec![Part { slot: 0, off: 0, words: 1 }],
            ..Default::default()
        };
        let mut st = AssertState::default();
        // (v, w) per tick: x = v at each tick; w must equal it one or two ticks later
        let ticks = [(1, 0), (2, 0), (3, 1), (4, 9), (5, 9)];
        let mut out = Vec::new();
        for &(v, w) in &ticks {
            st.begin(&def, vec![def.init_frame.clone()]);
            loop {
                if let Some(r) = st.run(&def) {
                    out.push(r);
                    break;
                }
                while let Some(f) = st.next_frame() {
                    let x = f[0];
                    st.feed(Ev { leaves: vec![(w == x) as u64], values: vec![v] });
                }
            }
        }
        // the attempt of tick 0 (x=1) passes at tick 2; that of tick 1 (x=2) fails at tick 3
        assert_eq!(out, vec![(0, 0), (0, 0), (1, 0), (0, 1), (0, 1)]);
    }
}
