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
    /// holds when the sequence (`AssertDef::nfas` index) matches, fails when it cannot
    Seq(u32),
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
}

impl AssertDef {
    /// The number of words of the evaluated values.
    pub fn value_words(&self) -> usize {
        self.values.last().map_or(0, |p| (p.off + p.words) as usize)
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
}

impl Evals {
    /// The evaluation of frame `f`; one that stands for it if it is not evaluated (the
    /// step is incomplete, the frame is asked for).
    fn get(&mut self, f: &[u64]) -> Rc<Ev> {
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
    match cur {
        Some(t) => {
            for (f, bits) in t {
                from(f, &mut bits.iter(), cx);
            }
        }
        None => from(frame, &mut nfa.start.iter().copied(), cx),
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
}

/// A new instance of property `p` in frame `f`.
fn inst(def: &AssertDef, p: u32, f: Frame) -> Inst {
    match def.props[p as usize] {
        PropDef::Seq(n) => Inst::Seq { nfa: n, cur: None, frame: f },
        PropDef::Not(a) => Inst::Not(Box::new(inst(def, a, f))),
        PropDef::And(a, b) => Inst::And(Box::new(inst(def, a, f.clone())), Box::new(inst(def, b, f)), None, None),
        PropDef::Or(a, b) => Inst::Or(Box::new(inst(def, a, f.clone())), Box::new(inst(def, b, f)), None, None),
        PropDef::Implies { ante, next, cons } => Inst::Implies { ante, cur: None, frame: f, next, cons, obl: Vec::new(), pending: Vec::new(), started: false },
        PropDef::If(..) | PropDef::Init(..) => Inst::Fresh(p, f),
    }
}

impl Inst {
    /// Advance by one tick: the outcome once it is decided.
    fn step(&mut self, def: &AssertDef, cx: &mut Evals) -> Option<Outcome> {
        match self {
            Inst::Seq { nfa, cur, frame } => {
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
            Inst::Not(a) => a.step(def, cx).map(|o| match o {
                Outcome::Pass { .. } => Outcome::Fail,
                Outcome::Fail => Outcome::Pass { vacuous: false },
            }),
            Inst::And(a, b, ra, rb) => {
                if ra.is_none() {
                    *ra = a.step(def, cx);
                }
                if rb.is_none() {
                    *rb = b.step(def, cx);
                }
                match (*ra, *rb) {
                    (Some(Outcome::Fail), _) | (_, Some(Outcome::Fail)) => Some(Outcome::Fail),
                    (Some(Outcome::Pass { vacuous: va }), Some(Outcome::Pass { vacuous: vb })) => Some(Outcome::Pass { vacuous: va && vb }),
                    _ => None,
                }
            }
            Inst::Or(a, b, ra, rb) => {
                if ra.is_none() {
                    *ra = a.step(def, cx);
                }
                if rb.is_none() {
                    *rb = b.step(def, cx);
                }
                // non-vacuous if either side passes non-vacuously (IEEE 1800-2017 16.14.8): a
                // vacuous pass waits for a side still running
                let pass = |r: &Option<Outcome>, vac: bool| matches!(r, Some(Outcome::Pass { vacuous }) if *vacuous == vac);
                if pass(ra, false) || pass(rb, false) {
                    return Some(Outcome::Pass { vacuous: false });
                }
                match (*ra, *rb) {
                    (Some(Outcome::Fail), Some(Outcome::Fail)) => Some(Outcome::Fail),
                    (None, _) | (_, None) => None,
                    _ => Some(Outcome::Pass { vacuous: true }),
                }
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
}

/// The running attempts of one assertion.
#[derive(Clone, Debug, Default)]
pub struct AssertState {
    /// the running attempts
    attempts: Vec<Inst>,
    /// `cover sequence`: the threads of each attempt
    seqs: Vec<Threads>,
    /// the evaluations of the tick
    evals: Evals,
    /// a new attempt starts at this tick
    start: bool,
    /// the frame being evaluated (`next_frame`)
    cur: Frame,
    /// the subroutine calls of match items to run, oldest first
    calls: VecDeque<(u32, Vec<u64>)>,
    /// the steps tried at this tick
    rounds: u32,
}

impl AssertState {
    /// A tick begins: nothing evaluated; a new attempt starts if `start`.
    pub fn begin(&mut self, def: &AssertDef, start: bool) {
        let e = &mut self.evals;
        e.cache.clear();
        e.missing.clear();
        e.asked.clear();
        if e.none.values.len() != def.value_words() {
            e.none = Rc::new(Ev { leaves: Vec::new(), values: vec![0; def.value_words()] });
        }
        self.start = start;
        self.rounds = 0;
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
        self.evals.asked.insert(f.clone());
        self.evals.cache.insert(f, Rc::new(ev));
    }

    /// Step the attempts by the tick (the new one first started). Returns the numbers of
    /// passes and of failures, or None if a frame is to be evaluated first (`next_frame`)
    /// and the step is to be made again.
    pub fn run(&mut self, def: &AssertDef) -> Option<(u32, u32)> {
        self.evals.incomplete = false;
        self.evals.fired.clear();
        self.rounds += 1;
        // (without local variables, the one frame is evaluated: the step completes)
        if def.locals.is_empty() {
            let r = Self::step(&mut self.attempts, &mut self.seqs, def, &mut self.evals, self.start);
            debug_assert!(!self.evals.incomplete);
            self.calls.extend(self.evals.fired.drain(..));
            return Some(r);
        }
        let (mut attempts, mut seqs) = (self.attempts.clone(), self.seqs.clone());
        let r = Self::step(&mut attempts, &mut seqs, def, &mut self.evals, self.start);
        // (a step that keeps asking: given up on, as it is)
        if self.evals.incomplete && !self.evals.missing.is_empty() && self.rounds < 10_000 {
            return None;
        }
        self.attempts = attempts;
        self.seqs = seqs;
        self.calls.extend(self.evals.fired.drain(..));
        Some(r)
    }

    /// The step of `run` on `attempts` and `seqs`.
    fn step(attempts: &mut Vec<Inst>, seqs: &mut Vec<Threads>, def: &AssertDef, cx: &mut Evals, start: bool) -> (u32, u32) {
        let (mut pass, mut fail) = (0, 0);
        let top = def.props.len() as u32 - 1;
        if def.all_matches {
            // every match of every attempt
            let PropDef::Seq(n) = def.props[top as usize] else { unreachable!() };
            let nfa = &def.nfas[n as usize];
            let mut out = Vec::with_capacity(seqs.len() + 1);
            for s in std::mem::take(seqs) {
                let (next, acc) = advance(def, nfa, Some(&s), &[], cx);
                pass += !acc.is_empty() as u32;
                if !next.is_empty() {
                    out.push(next);
                }
            }
            if start {
                let (first, acc) = advance(def, nfa, None, &def.init_frame, cx);
                pass += !acc.is_empty() as u32;
                if !first.is_empty() {
                    out.push(first);
                }
            }
            *seqs = out;
            return (pass, 0);
        }
        if start {
            attempts.push(inst(def, top, def.init_frame.clone()));
        }
        attempts.retain_mut(|a| match a.step(def, cx) {
            None => true,
            Some(Outcome::Pass { vacuous }) => {
                if !(vacuous && def.cover) {
                    pass += 1;
                }
                false
            }
            Some(Outcome::Fail) => {
                if !def.cover {
                    fail += 1;
                }
                false
            }
        });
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
                st.begin(def, true);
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
        let def = AssertDef { nfas: vec![two_ticks()], props: vec![PropDef::Seq(0)], ..Default::default() };
        // the attempt of tick 0 passes at tick 1; those of ticks 1 and 2 fail at tick 2
        let r = run(&def, &[&[true, false], &[true, true], &[false, false], &[false, false]]);
        assert_eq!(r, vec![(0, 0), (1, 0), (0, 2), (0, 1)]);
    }

    #[test]
    fn implication() {
        // leaf0 |=> leaf1
        let one = |l| Nfa { start: vec![0], accept: vec![false, true], trans: vec![vec![edge(vec![(l, true)], 1)], vec![]] };
        let def = AssertDef { nfas: vec![one(0), one(1)], props: vec![PropDef::Seq(1), PropDef::Implies { ante: 0, next: true, cons: 0 }], ..Default::default() };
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
            props: vec![PropDef::Seq(1), PropDef::Implies { ante: 0, next: false, cons: 0 }],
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
            st.begin(&def, true);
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
