//! The event scheduler (IEEE 1364 stratified regions) and the bytecode interpreter.

use crate::fast::{self, Op};
use crate::ops;
use crate::history::History;
use crate::vcd::Vcd;
use crate::*;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::{BufWriter, Write};
use std::rc::Rc;

/// Run-time facts of a signal (real, or a virtual signal of one array element).
#[derive(Clone, Copy, Debug)]
struct SigRt {
    /// first word of its value in `Sim::mem`
    slot: u32,
    /// width in bits (of one element for an array)
    width: u32,
    /// number of array elements (0: not an array)
    depth: u32,
    /// event fan-out (non-combinational waiters) in `fan`
    fan_lo: u32,
    /// end of its range in `fan`
    fan_hi: u32,
    /// combinational readers (comb indices) in `cfan`
    cfan_lo: u32,
    /// end of its range in `cfan`
    cfan_hi: u32,
    /// for a virtual array-element signal: the array (whose listeners are notified too)
    parent: u32,
}

/// A non-combinational waiter of a signal: which process, through which event control, on which
/// edge.
#[derive(Clone, Copy)]
struct Fan {
    /// the waiting process (or an edge group's pseudo process, or `UNIT_PROC`)
    proc: u32,
    /// the event control it waits through
    ctl: u32,
    /// the edge it waits for
    edge: Edge,
}

/// Process state. `pc`, `wait` and `wseq` are written directly by JIT code (offsets 0, 4, 8).
#[derive(Clone, Copy)]
#[repr(C)]
struct ProcRt {
    /// next instruction to run
    pc: u32,
    /// the event control waited on (NONE: not waiting)
    wait: u32,
    /// when the process started waiting (Hot::wseq): waiters woken together run newest first,
    /// like Icarus (whose waiting lists are LIFO)
    wseq: u64,
    /// how and when it is started
    class: ProcClass,
    /// it has been started (a branch: by its fork)
    started: bool,
    /// position in rank order in the combinational settle set, NONE if scheduled normally
    rank: u32,
    /// incremented when the process is disabled or restarted: older wake-ups are ignored
    gen: u32,
    /// fork branches still to finish before this process continues (join)
    joining: u32,
    /// which branches count for `joining`: those started by the fork with this number, or
    /// all of them (NONE, `wait fork`)
    join_fork: u32,
    /// forks this process has started (numbers them)
    forks: u32,
    /// the forking process of a branch, NONE otherwise
    parent: u32,
    /// the number of the parent's fork that started this branch
    fork_no: u32,
    /// a fork branch that has finished (or was disabled)
    done: bool,
}

/// The code all processes run: the fast ops and the bytecode they were lowered from.
struct Code {
    /// per process definition: its fast ops (`fast::lower`)
    ops: Vec<Vec<Op>>,
    /// per process definition: its bytecode (the generic path runs it)
    orig: Vec<Vec<Instr>>,
    /// the code of the shared subroutines (`Program::units`)
    units: Vec<Vec<Instr>>,
}

/// A resolved store destination inside a signal.
#[derive(Clone, Copy, Debug)]
enum Res {
    /// the whole signal
    Whole,
    /// bits `[lsb, lsb+w)`, taken from bit `soff` of the stored value
    Bits {
        /// the lowest bit written
        lsb: u32,
        /// the number of bits
        w: u32,
        /// the bit of the value they come from
        soff: u32,
    },
    /// one array element
    Elem(u32),
    /// bits `[lsb, lsb+w)` of array element `e`, from bit `soff` of the value
    ElemBits {
        /// the element
        e: u32,
        /// the lowest bit written
        lsb: u32,
        /// the number of bits
        w: u32,
        /// the bit of the value they come from
        soff: u32,
    },
}

/// A generic entry of the NBA queue: a store that is not a ≤64-bit whole store.
#[derive(Clone, Copy)]
struct Nba {
    /// the destination signal
    sig: u32,
    /// where in the signal
    res: Res,
    /// offset of the value in nba_vals
    off: u32,
    /// the width of the value stored
    sw: u32,
}

/// An entry of the NBA queue, in scheduling order: a ≤64-bit whole store (`sig`, destination
/// `slot`, value `a`/`b`), or, when `sig == NONE`, a marker for generic entry `slot` of `nba`.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct NbaE {
    /// the destination signal (NONE: a marker of a generic entry)
    sig: u32,
    /// the destination's first word, or the index of the generic entry in `nba`
    slot: u32,
    /// the value plane
    a: u64,
    /// the unknown plane
    b: u64,
}

/// State that JIT-compiled code reads and writes directly (field offsets are part of the ABI).
#[repr(C)]
pub struct Hot {
    /// the NBA queue's buffer (`Sim::nbaq`)
    pub nba_ptr: *mut NbaE,
    /// its length
    pub nba_len: u64,
    /// its capacity
    pub nba_cap: u64,
    /// the process table (`Sim::procs`)
    pub procs: *mut u8,
    /// counter for ProcRt::wseq (offset 32)
    pub wseq: u64,
}

/// An event scheduled for a later time step (`Sim::future`).
enum Fut {
    /// (process, generation)
    Wake(u32, u32),
    /// a nonblocking store with an intra-assignment delay
    Nba {
        /// the destination signal
        sig: u32,
        /// where in the signal
        res: Res,
        /// the width of the value
        sw: u32,
        /// the value
        val: Box<[u64]>,
    },
    /// a delayed continuous-assignment update, valid while its generation is current
    Inertial {
        /// the target: (signal, lsb)
        key: (u32, u32),
        /// its generation (stale when another update came since)
        gen: u32,
        /// the destination signal
        sig: u32,
        /// where in the signal
        res: Res,
        /// the width of the value
        sw: u32,
        /// the value
        val: Box<[u64]>,
    },
}

/// A branch's view of the variables of the call that forked it (`Instr::Bind`): the `n` words
/// at `dst` are `home`'s (incarnation `gen`) words at `src`; with `home` NONE, the copy
/// `Sim::snaps[src]`.
#[derive(Clone, Copy)]
struct Bind {
    /// the first word of the branch's copy
    dst: u32,
    /// the number of words
    n: u32,
    /// the process whose words they are (NONE: a copy in `Sim::snaps`)
    home: u32,
    /// the incarnation of `home` the binding is valid for
    gen: u32,
    /// the first word of `home`'s words, or the index of the copy in `Sim::snaps`
    src: u32,
}

/// An active call of a shared subroutine: its unit, where it continues (after the call it
/// makes, or where it suspended), its activation and the activation of the unit that was in
/// memory when it began (restored at its end).
#[derive(Clone, Copy)]
struct UAct {
    /// the shared subroutine (`Program::units`)
    unit: u32,
    /// where it continues in the unit's code
    pc: u32,
    /// its activation (its frame's key)
    act: u64,
    /// the activation of the unit that was in memory when it began
    prev: u64,
}

/// A subroutine call of a recursive function (`Instr::CallSub`): the memory it saved, where to
/// return to and where its results go.
struct Frame {
    /// the saved memory ranges: (first word, the words)
    saved: Vec<(u32, Vec<u64>)>,
    /// the pc to return to
    ret: u32,
    /// where `RetSub` copies the results (one destination per source)
    dsts: Box<[u32]>,
}

/// Why `advance` returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunState {
    /// the requested time was reached; more events are scheduled
    Paused,
    /// nothing is scheduled any more
    Idle,
    /// $finish
    Finished,
}

/// Counters of the work the simulation did (`--stats`).
#[derive(Default, Debug, Clone)]
pub struct Stats {
    /// process activations
    pub activations: u64,
    /// NBA updates applied
    pub nba_updates: u64,
    /// time steps run
    pub time_steps: u64,
}

/// The simulator: the program's memory, the scheduler's state and everything the system tasks keep.
pub struct Sim {
    /// the code all processes run (shared with the JIT tables)
    code: Rc<Code>,
    /// combinational settle set: bit c = combinational process `comb_order[c]` is pending.
    /// Processes are numbered in rank order, so the lowest set bit is the next to evaluate.
    comb_bits: Vec<u64>,
    /// the combinational processes in rank order (comb index -> process)
    comb_order: Vec<u32>,
    /// combinational readers per signal (comb indices; ranges in `SigRt::cfan_lo/hi`)
    cfan: Vec<u32>,
    /// edge groups: members (process ids); group g is pseudo process nprocs + g
    groups: Vec<Vec<u32>>,
    /// number of real processes
    nprocs: u32,
    /// fork branch instances (a branch started again while it still runs) have ids from
    /// `inst_base` on; `inst_def[q - inst_base]` is the branch they run
    inst_base: u32,
    /// per instance (id - `inst_base`): the branch definition it runs
    inst_def: Vec<u32>,
    /// free instance ids
    inst_free: Vec<u32>,
    /// per process definition: its running extra instances
    insts: Vec<Vec<u32>>,
    /// some definition has extra instances (notify checks them)
    any_insts: bool,
    /// per definition: which instance holds its frame (`ProcDef::frame`) in memory;
    /// FRAME_OFF while it is not shared, FRAME_FREE when nobody's data is there
    resident: Vec<u32>,
    /// some process captures automatic variables of a loop pass (frames are swapped)
    any_swap: bool,
    /// `std::process` handles were made: how each process (process, incarnation) ended
    /// (0 finished, 4 killed), and the processes awaiting one (target, its incarnation,
    /// waiter, the waiter's incarnation)
    proc_handles: bool,
    /// how each process incarnation ended (see `proc_handles`)
    proc_ends: HashMap<(u32, u32), u8>,
    /// processes awaiting another one's end (see `proc_handles`)
    awaiters: Vec<(u32, u32, u32, u32)>,
    /// frames of instances that are not resident
    saved_frames: HashMap<u32, Vec<u64>>,
    /// branches started by a fork that a recursive call reached again (`Instr::Bind`): the
    /// words they share with the process that forked them, and the binding the next fork
    /// gives its branches
    binds: HashMap<u32, Bind>,
    /// the binding the next fork gives its branches (`Instr::Bind`)
    pending_bind: Option<Bind>,
    /// copies of a call's variables that branches share after the call returned
    snaps: Vec<Vec<u64>>,
    /// per copy in `snaps`: the branches that still share it (freed at 0)
    snap_refs: Vec<u32>,
    /// JIT entries of instances (by id - inst_base); their tables carry their own id
    #[cfg(feature = "jit")]
    inst_entries: Vec<(Option<crate::jit::ProcFn>, *const u32)>,
    /// JIT tables of instances (kept alive: `inst_entries` points into them)
    #[cfg(feature = "jit")]
    inst_tables: Vec<Box<[u32]>>,
    /// signal -> processes that store to it (for Kick)
    writers: HashMap<u32, Vec<u32>>,
    /// forced bits per signal (value-plane words); stores keep these bits
    force_mask: HashMap<u32, Vec<u64>>,
    /// recursion: per process, the saved frames of active subroutine calls
    frames: HashMap<u32, Vec<Frame>>,
    /// shared subroutines (`Program::units`): each call is an activation (numbered from 1);
    /// per unit, the activation whose frame is in memory (0: none)
    unit_res: Vec<u64>,
    /// the frames of activations that are not in memory, and their total size in words
    unit_saved: HashMap<u64, Vec<u64>>,
    /// the total size of `unit_saved` in words
    unit_saved_words: usize,
    /// the last activation number given out
    unit_next: u64,
    /// calls `SaveUnit` began whose `CallUnit` has not run yet: (unit, activation, the
    /// activation in memory before)
    unit_pending: Vec<(u32, u64, u64)>,
    /// the running process's active calls of shared subroutines, outermost first
    unit_chain: Vec<UAct>,
    /// processes suspended inside a shared subroutine: (generation, pc of the `CallUnit`,
    /// active calls)
    unit_susp: HashMap<u32, (u32, u32, Vec<UAct>)>,
    /// per event control of a shared subroutine (`UNIT_PROC`): the processes waiting on it
    unit_waiters: HashMap<u32, Vec<u32>>,
    /// fork branches started inside a shared subroutine: the unit and activation whose
    /// frame they use (in memory while they run)
    ubinds: HashMap<u32, (u32, u64)>,
    /// per activation with bound branches: their number, and whether the call has ended
    /// (its frame is dropped when the last of them ends)
    unit_refs: HashMap<u64, (u32, bool)>,
    /// pending inertial (continuous-assignment delay) updates: target -> current generation
    /// and the pending value
    inertial: HashMap<(u32, u32), PendingInertial>,
    /// generations of inertial updates (never reused: a stale update must not match)
    inertial_seq: u32,
    /// a $dumpvars block is due at the end of the current time step
    dump_pending: bool,
    /// a force store is writing (the mask does not apply)
    force_bypass: bool,
    /// for the next `apply`: the bits that keep their value (instead of the forced ones)
    keep_override: Option<Vec<u64>>,
    /// forced nets: the value their drivers give the forced bits (planes), which a release
    /// restores at once (as the reference)
    driven_shadow: HashMap<u32, Vec<u64>>,
    /// per group: run the members last to first next time
    group_rev: Vec<bool>,
    /// (array, element) -> virtual signal of that element
    elem_sig: HashMap<(u32, u32), u32>,
    /// per signal: some element of this array has its own (virtual or alias) signal
    has_elem: Vec<bool>,
    /// number of real signals (virtual element signals follow)
    nreal: u32,
    /// comb index of the combinational process being executed, NONE otherwise
    cur_comb: u32,
    /// no bits are set below word `comb_lo`
    comb_lo: usize,
    /// the compiled program
    prog: Program,
    /// the flat memory: all values
    pub mem: Vec<u64>,
    /// per signal: its run-time facts (real signals, then virtual element signals)
    sigs: Vec<SigRt>,
    /// non-combinational waiters of all signals (ranges in `SigRt::fan_lo/hi`)
    fan: Vec<Fan>,
    /// per process (and edge group pseudo process, and instance): its state
    procs: Vec<ProcRt>,
    /// active processes with their wake sequence number and process generation
    active: VecDeque<(u32, u64, u32)>,
    /// wake sequence counter (FIFO order between active wakes and the combinational settle)
    seq: u64,
    /// sequence number of the first pending combinational wake, u64::MAX if none is pending
    comb_seq: u64,
    /// processes for the Inactive region (`#0`): (process, generation)
    inactive: Vec<(u32, u32)>,
    /// processes waiting for the Reactive region (assertion action blocks): (process, gen)
    reactive: Vec<(u32, u32)>,
    /// the running attempts of each concurrent assertion
    asserts: Vec<assert::AssertState>,
    /// always_comb / always_latch processes still to be woken for their time-0 run
    kicks: Vec<u32>,
    /// the generic entries of the NBA queue
    nba: Vec<Nba>,
    /// the values of the generic NBA entries
    nba_vals: Vec<u64>,
    /// the NBA queue (length in `hot.nba_len`); `nba` holds the generic entries it refers to
    nbaq: Vec<NbaE>,
    /// the state JIT code reads and writes directly
    hot: Hot,
    /// processes woken by one change, before they are queued (newest waiter first)
    wake_buf: Vec<(u64, u32)>,
    /// events of later time steps, by time
    future: BTreeMap<u64, Vec<Fut>>,
    /// processes to run in the Postponed region (`$strobe`, `$monitor`)
    postponed: Vec<u32>,
    /// the sampled copies that changed at the end of the last time step (with the code of
    /// their old bit 0): their readers wake at the start of the next one
    sample_changed: Vec<(u32, u8)>,
    /// the current simulation time in ticks
    pub time: u64,
    /// `$finish` was called
    finished: bool,
    /// a `$fatal` ended the simulation: the process exit status is 1
    pub fatal: bool,
    /// where the simulation's output goes
    out: BufWriter<Box<dyn Write>>,
    /// the `$monitor` process (NONE: none)
    monitor: u32,
    /// `$monitoron` / `$monitoroff`
    monitor_on: bool,
    /// the seed of `$random` without a seed argument
    seed: i32,
    /// per process: the state of its random number generator ($urandom & co., IEEE
    /// 1800-2017 18.14: each process has its own, a fork branch's seeded from its parent's)
    rngs: Vec<i32>,
    /// the process executing a heap operation (whose generator `shuffle` uses)
    cur_proc: u32,
    /// the VCD file name (`$dumpfile`)
    vcd_path: String,
    /// the VCD writer once `$dumpvars` ran
    vcd: Option<Vcd>,
    /// VCD dumping is on (`$dumpon` / `$dumpoff`)
    dumping: bool,
    /// signal changes are collected in `dirty` (dumping or recording history)
    track: bool,
    /// value history for the debug server
    history: Option<History>,
    /// all values are recorded at the end of the current time step
    history_pending: bool,
    /// the signals changed in this time step (with `track`)
    dirty: Vec<u32>,
    /// per signal: it is in `dirty`
    is_dirty: Vec<bool>,
    /// interned strings: a string value is the index of its text (0: "")
    strs: Vec<Rc<[u8]>>,
    /// the handle of each interned string text
    str_ids: HashMap<Rc<[u8]>, u64>,
    /// queues and dynamic arrays (`Instr::Heap`): handle h is `heap[h - 1]`
    heap: Vec<Option<HObj>>,
    /// event objects (`Instr::Ev`): handle h is `events[h - 1]`
    events: Vec<EvObj>,
    /// free entries of `heap` (reused)
    heap_free: Vec<usize>,
    /// the values the current cycle of each static `randc` property has given
    randc: HashMap<u32, HashSet<u64>>,
    /// run-time warnings start with "file:line: "
    fileline: bool,
    /// open files
    files: HashMap<u32, FileH>,
    /// the next file descriptor to give out
    next_fd: u32,
    /// the OS error code of the last file operation that failed (0: none since), for $ferror
    file_err: i32,
    /// the stochastic queues by id ($q_initialize & co.)
    stoch: HashMap<i32, StochQueue>,
    /// a reusable buffer for values copied out of memory
    scratch: Vec<u64>,
    /// the plusargs of the command line
    plusargs: Vec<String>,
    /// FX_GENSTATS: count generic-path instructions by kind, printed at the end (debugging)
    genstats: Option<HashMap<String, u64>>,
    /// FX_TRACE=<time>: print every process activation from that time on to stderr (debugging)
    trace: u64,
    /// activation, NBA and time step counts (`--stats`)
    pub stats: Stats,
    /// the Cranelift compiler (None: JIT off)
    #[cfg(feature = "jit")]
    jit: Option<crate::jit::Jit>,
    /// per process: its compiled function (None: interpreted) and table
    #[cfg(feature = "jit")]
    entries: Vec<(Option<crate::jit::ProcFn>, *const u32)>,
}

/// `Sim::resident`: the frame is not shared / holds no instance's data
const FRAME_OFF: u32 = NONE;
/// (see `FRAME_OFF`)
const FRAME_FREE: u32 = NONE - 1;
/// at most this many fork branch instances run at once: the process table must not move
/// while JIT code runs (it holds a pointer to its record)
const MAX_INSTANCES: usize = 1 << 16;

/// The two-bit code (value, unknown) of bit 0 of a signal: for edge detection.
#[inline(always)]
fn lsb_code(mem: &[u64], slot: u32, width: u32) -> u8 {
    let s = slot as usize;
    let n = nw(width);
    ((mem[s] & 1) | ((mem[s + n] & 1) << 1)) as u8
}

/// codes: 0=0, 1=1, 2=z, 3=x
#[inline(always)]
fn edge_fires(edge: Edge, old: u8, new: u8) -> bool {
    match edge {
        Edge::Any => true,
        Edge::Pos => (old == 0 && new != 0) || (old >= 2 && new == 1),
        Edge::Neg => (old == 1 && new != 1) || (old >= 2 && new == 0),
    }
}

impl Sim {
    /// A simulator for `prog`: fuses combinational processes, builds the fan-out tables and the
    /// edge groups, and lowers (and JIT-compiles) the code.
    pub fn new(mut prog: Program) -> Sim {
        if !prog.no_fuse {
            crate::fuse::fuse(&mut prog);
        }
        let nsig = prog.signals.len();
        // build fanout table
        let ranks = comb_ranks(&prog);
        // number the ranked processes in rank order
        let mut comb_order: Vec<u32> = (0..ranks.len() as u32).filter(|&i| ranks[i as usize] != NONE).collect();
        comb_order.sort_by_key(|&i| (ranks[i as usize], i));
        let mut ranks = vec![NONE; ranks.len()];
        for (c, &p) in comb_order.iter().enumerate() {
            ranks[p as usize] = c as u32;
        }
        let comb_words = comb_order.len().div_ceil(64);
        // virtual signals for array elements that something is sensitive to
        let mut elem_sig: HashMap<(u32, u32), u32> = HashMap::new();
        let mut vsig_of: Vec<(u32, u32)> = Vec::new();
        // port aliases of array elements are the elements' signals
        for (i, s) in prog.signals.iter().enumerate() {
            if let Some(ae) = s.alias_of {
                elem_sig.insert(ae, i as u32);
            }
        }
        for c in &prog.ctls {
            for &(sig, _, e) in &c.triggers {
                if e != NONE && !elem_sig.contains_key(&(sig, e)) {
                    elem_sig.insert((sig, e), (nsig + vsig_of.len()) as u32);
                    vsig_of.push((sig, e));
                }
            }
        }
        if std::env::var_os("FX_GENSTATS").is_some() {
            report_fanout(&prog);
        }
        let ntot = nsig + vsig_of.len();
        // edge groups: clocked processes with the same triggers run as one activation
        let (groups, group_of) = edge_groups(&prog, &ranks);
        let nprocs = prog.procs.len() as u32;
        let ngroups = groups.len() as u32;
        // fan-out tables: combinational readers by comb index, everything else as events
        let mut per_sig: Vec<Vec<Fan>> = vec![Vec::new(); ntot];
        let mut per_sig_c: Vec<Vec<u32>> = vec![Vec::new(); ntot];
        for (ci, c) in prog.ctls.iter().enumerate() {
            // a group member's wait is represented by its group's (one entry, at the first member)
            let (proc, ctl) = match c.proc {
                NONE | UNIT_PROC => (c.proc, ci as u32),
                p => match group_of[p as usize] {
                    NONE => (p, ci as u32),
                    g if groups[g as usize][0] == p => (nprocs + g, NONE - 1 - g),
                    _ => continue,
                },
            };
            for &(sig, edge, e) in &c.triggers {
                let sig = if e != NONE { elem_sig[&(sig, e)] } else { sig };
                if proc != NONE && proc < nprocs && ranks[proc as usize] != NONE {
                    per_sig_c[sig as usize].push(ranks[proc as usize]);
                } else {
                    per_sig[sig as usize].push(Fan { proc, ctl, edge });
                }
            }
        }
        let mut fan = Vec::new();
        let mut cfan = Vec::new();
        let mut sigs = Vec::with_capacity(ntot);
        for i in 0..ntot {
            let (slot, width, depth, parent) = if i < nsig {
                let s = &prog.signals[i];
                (s.slot, s.width, s.depth, s.alias_of.map(|a| a.0).unwrap_or(NONE))
            } else {
                let (a, e) = vsig_of[i - nsig];
                let s = &prog.signals[a as usize];
                (s.slot + e * words(s.width), s.width, 0, a)
            };
            let lo = fan.len() as u32;
            fan.extend_from_slice(&per_sig[i]);
            let clo = cfan.len() as u32;
            per_sig_c[i].sort_unstable();
            per_sig_c[i].dedup();
            cfan.extend_from_slice(&per_sig_c[i]);
            sigs.push(SigRt {
                slot,
                width,
                depth,
                fan_lo: lo,
                fan_hi: fan.len() as u32,
                cfan_lo: clo,
                cfan_hi: cfan.len() as u32,
                parent,
            });
        }
        let mut procs: Vec<ProcRt> = prog
            .procs
            .iter()
            .enumerate()
            .map(|(i, p)| ProcRt {
                pc: 0,
                wait: NONE,
                wseq: 0,
                class: p.class,
                started: false,
                rank: ranks[i],
                gen: 0,
                joining: 0,
                join_fork: NONE,
                forks: 0,
                parent: p.parent,
                fork_no: 0,
                done: p.class == ProcClass::Spawned,
            })
            .collect();
        // one pseudo process per edge group, waiting on its group control from the start
        for g in 0..ngroups {
            procs.push(ProcRt {
                pc: 0,
                wait: NONE - 1 - g,
                wseq: 0,
                class: ProcClass::Normal,
                started: true,
                rank: NONE,
                gen: 0,
                joining: 0,
                join_fork: NONE,
                forks: 0,
                parent: NONE,
                fork_no: 0,
                done: false,
            });
        }
        // the static processes' generators, seeded in turn from one initialization generator
        // (IEEE 1800-2017 18.14.1); a fork branch's when it starts
        let mut init_rng: i32 = 1;
        let rngs: Vec<i32> = (0..prog.procs.len() + ngroups as usize).map(|_| urandom(&mut init_rng, 0, u32::MAX) as i32).collect();
        procs.reserve(MAX_INSTANCES);
        let code = Rc::new(Code {
            ops: prog.procs.iter().map(|p| fast::lower(&p.code, &prog.signals, &elem_sig)).collect(),
            orig: prog.procs.iter().map(|p| p.code.clone()).collect(),
            units: prog.units.iter().map(|u| u.code.clone()).collect(),
        });
        let mut sim = Sim {
            code,
            comb_bits: vec![0; comb_words],
            comb_order,
            comb_lo: comb_words,
            cfan,
            group_rev: vec![true; groups.len()],
            force_mask: HashMap::new(),
            inertial: HashMap::new(),
            inertial_seq: 0,
            frames: HashMap::new(),
            unit_res: vec![0; prog.units.len()],
            unit_saved: HashMap::new(),
            unit_saved_words: 0,
            unit_next: 0,
            unit_pending: Vec::new(),
            unit_chain: Vec::new(),
            unit_susp: HashMap::new(),
            unit_waiters: HashMap::new(),
            ubinds: HashMap::new(),
            unit_refs: HashMap::new(),
            dump_pending: false,
            force_bypass: false,
            keep_override: None,
            driven_shadow: HashMap::new(),
            writers: {
                let mut m: HashMap<u32, Vec<u32>> = HashMap::new();
                for (p, pd) in prog.procs.iter().enumerate() {
                    for ins in &pd.code {
                        if let Instr::Store { t, .. } = ins {
                            let sig = match *t {
                                Target::Whole { sig }
                                | Target::Part { sig, .. }
                                | Target::DynPart { sig, .. }
                                | Target::Elem { sig, .. }
                                | Target::ElemK { sig, .. }
                                | Target::ElemPart { sig, .. }
                    | Target::ElemDynPart { sig, .. } => sig,
                            };
                            let v = m.entry(sig).or_default();
                            if !v.contains(&(p as u32)) {
                                v.push(p as u32);
                            }
                        }
                    }
                }
                m
            },
            groups,
            nprocs,
            inst_base: nprocs + ngroups,
            inst_def: Vec::new(),
            inst_free: Vec::new(),
            insts: vec![Vec::new(); nprocs as usize],
            any_insts: false,
            // (branches with fork-block variables share their frame from the start)
            resident: prog.procs.iter().map(|p| if p.capture { FRAME_FREE } else { FRAME_OFF }).collect(),
            any_swap: prog.procs.iter().any(|p| p.capture),
            proc_handles: false,
            proc_ends: HashMap::new(),
            awaiters: Vec::new(),
            saved_frames: HashMap::new(),
            binds: HashMap::new(),
            pending_bind: None,
            snaps: Vec::new(),
            snap_refs: Vec::new(),
            #[cfg(feature = "jit")]
            inst_entries: Vec::new(),
            #[cfg(feature = "jit")]
            inst_tables: Vec::new(),
            cur_comb: NONE,
            has_elem: {
                let mut v = vec![false; nsig];
                for &(a, _) in elem_sig.keys() {
                    v[a as usize] = true;
                }
                v
            },
            elem_sig,
            nreal: nsig as u32,
            mem: prog.mem.clone(),
            sigs,
            fan,
            procs,
            active: VecDeque::new(),
            seq: 0,
            comb_seq: u64::MAX,
            inactive: Vec::new(),
            reactive: Vec::new(),
            asserts: vec![assert::AssertState::default(); prog.asserts.len()],
            kicks: Vec::new(),
            nba: Vec::new(),
            nba_vals: Vec::new(),
            nbaq: Vec::new(),
            hot: Hot { nba_ptr: std::ptr::null_mut(), nba_len: 0, nba_cap: 0, procs: std::ptr::null_mut(), wseq: 0 },
            wake_buf: Vec::new(),
            future: BTreeMap::new(),
            postponed: Vec::new(),
            sample_changed: Vec::new(),
            time: 0,
            finished: false,
            fatal: false,
            out: BufWriter::with_capacity(1 << 16, Box::new(std::io::stdout())),
            monitor: NONE,
            monitor_on: true,
            seed: 0,
            rngs,
            cur_proc: 0,
            vcd_path: "dump.vcd".into(),
            vcd: None,
            dumping: false,
            track: false,
            history: None,
            history_pending: false,
            dirty: Vec::new(),
            is_dirty: vec![false; nsig],
            strs: Vec::new(),
            str_ids: HashMap::new(),
            heap: Vec::new(),
            events: Vec::new(),
            heap_free: Vec::new(),
            randc: HashMap::new(),
            fileline: false,
            files: HashMap::new(),
            next_fd: 3,
            file_err: 0,
            stoch: HashMap::new(),
            scratch: Vec::new(),
            plusargs: Vec::new(),
            genstats: std::env::var_os("FX_GENSTATS").map(|_| HashMap::new()),
            trace: std::env::var("FX_TRACE").ok().and_then(|v| v.parse().ok()).unwrap_or(u64::MAX),
            stats: Stats::default(),
            #[cfg(feature = "jit")]
            jit: None,
            #[cfg(feature = "jit")]
            entries: Vec::new(),
            prog,
        };
        // the sampled values at time 0: the values before it
        sim.sample();
        sim.sample_changed.clear();
        sim
    }

    /// Run until no events remain, $finish, or `max_time` is passed.
    /// Run until no events remain, $finish, or `max_time` is passed.
    pub fn run(&mut self, max_time: Option<u64>) {
        self.start();
        self.advance(max_time);
        self.finish();
    }

    /// Start every process (time 0); then `advance` runs the simulation.
    pub fn start(&mut self) {
        fmt::set_precision(self.prog.precision);
        fmt::set_time_format(None);
        // combinational processes first: they evaluate (assigns) or reach their first wait
        // (always @*) before any other process can change their inputs at time 0
        for i in 0..self.nprocs as usize {
            let p = &mut self.procs[i];
            if p.class == ProcClass::Normal && p.rank != NONE {
                p.started = true;
                let c = p.rank as usize;
                self.comb_bits[c >> 6] |= 1 << (c & 63);
                self.comb_lo = self.comb_lo.min(c >> 6);
                self.comb_wake();
            }
        }
        let order: Vec<u32> =
            if self.prog.start_order.is_empty() { (0..self.nprocs).collect() } else { self.prog.start_order.clone() };
        for i in order {
            let p = &mut self.procs[i as usize];
            if p.class == ProcClass::Normal && p.rank == NONE {
                p.started = true;
                self.push_active(i);
            }
        }
        // always_comb / always_latch: once more after everything has started (see `timestep`)
        self.kicks = (0..self.nprocs)
            .filter(|&i| self.prog.procs[i as usize].kick0 && self.procs[i as usize].class == ProcClass::Normal)
            .collect();
    }

    /// Run the current time step and the following ones up to and including `until`.
    pub fn advance(&mut self, until: Option<u64>) -> RunState {
        self.advance_steps(until, u64::MAX)
    }

    /// `advance`, but stop (Paused) after `max_steps` time steps; the time is then that of the
    /// last step run.
    pub fn advance_steps(&mut self, until: Option<u64>, max_steps: u64) -> RunState {
        let mut steps = 0;
        loop {
            self.stats.time_steps += 1;
            self.timestep();
            if self.finished {
                return RunState::Finished;
            }
            let Some(&t) = self.future.keys().next() else { return RunState::Idle };
            steps += 1;
            if steps >= max_steps {
                return RunState::Paused;
            }
            if let Some(mt) = until {
                if t > mt {
                    self.time = mt.max(self.time);
                    return RunState::Paused;
                }
            }
            let (t, evs) = self.future.pop_first().unwrap();
            self.time = t;
            // (the readers of sampled copies that changed: their values are this step's)
            for (s, old) in std::mem::take(&mut self.sample_changed) {
                self.notify(s, old);
            }
            for ev in evs {
                match ev {
                    Fut::Wake(p, g) => {
                        if self.procs[p as usize].gen == g {
                            self.push_active(p);
                        }
                    }
                    Fut::Nba { sig, res, sw, val } => {
                        let off = self.nba_vals.len() as u32;
                        self.nba_vals.extend_from_slice(&val);
                        self.push_generic(Nba { sig, res, off, sw });
                    }
                    Fut::Inertial { key, gen, sig, res, sw, val } => {
                        if self.inertial.get(&key).is_some_and(|p| p.gen == gen) {
                            self.inertial.remove(&key);
                            self.apply(sig, res, &val, sw);
                        }
                    }
                }
            }
        }
    }

    /// The time of the next scheduled event, if any.
    pub fn next_event_time(&self) -> Option<u64> {
        self.future.keys().next().copied()
    }

    /// Run the final blocks and flush the outputs.
    pub fn finish(&mut self) {
        if let (Some(v), true) = (&mut self.vcd, self.dumping) {
            v.end(self.time);
        }
        let finals: Vec<u32> =
            (0..self.procs.len() as u32).filter(|&p| self.procs[p as usize].class == ProcClass::Final).collect();
        self.finished = false;
        for p in finals {
            self.exec(p);
            // `$finish` in a final block: the others do not run (as in the reference)
            if self.finished {
                break;
            }
        }
        self.flush();
    }

    // ---------------------------------------------------------------- interactive access

    /// Send the simulation's output ($display & co.) to `w` instead of stdout.
    pub fn set_output(&mut self, w: Box<dyn Write>) {
        let _ = self.out.flush();
        self.out = BufWriter::with_capacity(1 << 16, w);
    }

    /// The simulation time.
    pub fn now(&self) -> u64 {
        self.time
    }

    /// Whether $finish has been called.
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Signal names (hierarchical) and ids.
    pub fn signal_names(&self) -> &[(String, u32)] {
        &self.prog.names
    }

    /// Width and array depth (0: not an array) of a signal.
    pub fn signal_shape(&self, sig: u32) -> (u32, u32) {
        let r = self.sigs[sig as usize];
        (r.width, r.depth)
    }

    /// The value of a (non-array) signal formatted in `radix` ('b', 'h', 'o', 'd').
    pub fn format_signal(&self, sig: u32, radix: char) -> String {
        let r = self.sigs[sig as usize];
        let n = nw(r.width);
        let s = r.slot as usize;
        let info = &self.prog.signals[sig as usize];
        if info.real {
            return fmt::fmt_real(f64::from_bits(self.mem[s]), 'g', 6);
        }
        let v = fmt::Val { a: &self.mem[s..s + n], b: &self.mem[s + n..s + 2 * n], w: r.width, signed: info.signed };
        match radix {
            'b' => fmt::fmt_radix(&v, 1, true),
            'o' => fmt::fmt_radix(&v, 3, true),
            'd' => fmt::fmt_dec(&v, false),
            _ => fmt::fmt_radix(&v, 4, true),
        }
    }

    /// Start a VCD of the signals whose name `keep` accepts (replacing an open one); the current
    /// values are written at the current time.
    pub fn trace_start(&mut self, path: &str, keep: &dyn Fn(&str) -> bool) -> std::io::Result<()> {
        if let Some(v) = &mut self.vcd {
            v.flush();
        }
        let v = Vcd::create_filtered(path, &self.prog, keep).inspect_err(|e| {
            eprintln!("warning: cannot create VCD file {path}: {e}");
        })?;
        // the initial values are written at the end of the current time step
        self.vcd = Some(v);
        self.dumping = true;
        self.track = true;
        self.dump_pending = true;
        Ok(())
    }

    /// Pause (false) or resume (true) dumping; resuming writes all traced values.
    pub fn trace_enable(&mut self, on: bool) {
        if self.vcd.is_none() || self.dumping == on {
            return;
        }
        if on {
            let v = self.vcd.as_mut().unwrap();
            v.time(self.time);
            v.reset_values();
            for (i, r) in self.sigs.iter().enumerate() {
                if r.depth == 0 {
                    v.write_value(i as u32, &self.mem, r.slot, r.width);
                }
            }
        }
        self.dumping = on;
        self.track = on || self.history.is_some();
    }

    /// The number of traced signals (0: no trace).
    pub fn traced_signals(&self) -> usize {
        self.vcd.as_ref().map_or(0, |v| v.ids.iter().filter(|c| !c.is_empty()).count())
    }

    /// Whether a (non-array) signal has exactly this value (value and unknown planes).
    pub fn signal_equals(&self, sig: u32, planes: &[u64]) -> bool {
        let r = self.sigs[sig as usize];
        let n = 2 * nw(r.width);
        self.mem[r.slot as usize..r.slot as usize + n] == planes[..n]
    }

    /// Set a signal (value and unknown planes, `width` bits) as a blocking assignment would;
    /// processes it wakes run at the next `advance`.
    pub fn deposit(&mut self, sig: u32, planes: &[u64]) {
        let w = self.sigs[sig as usize].width;
        self.apply(sig, Res::Whole, planes, w);
    }

    /// Force a signal to a value until `release`.
    pub fn force(&mut self, sig: u32, planes: &[u64]) {
        let w = self.sigs[sig as usize].width;
        // the value goes through a scratch slot (no process is running)
        let n = 2 * nw(w);
        self.mem[..n].copy_from_slice(&planes[..n]);
        self.store(&Target::Whole { sig }, 0, StoreMode::Force);
    }

    /// Release a forced signal: a net takes its drivers' value again, a variable keeps it.
    pub fn release(&mut self, sig: u32) {
        self.force_mask.remove(&sig);
        self.kick(sig);
    }

    /// Re-evaluate the waiting processes that write `sig`.
    /// The heap index of the object whose handle is in slot `obj` (None: NONE, null or an
    /// unknown handle), whose generator `randomize` uses.
    fn rand_obj(&self, obj: u32) -> Option<usize> {
        (obj != NONE && self.mem[obj as usize + 1] == 0)
            .then(|| self.mem[obj as usize] as usize)
            .filter(|&h| h != 0 && self.heap.get(h - 1).is_some_and(|o| o.is_some()))
            .map(|h| h - 1)
    }

    /// 64 random bits from the generator of object `oi`, or of process `p`.
    fn rand64(&mut self, oi: Option<usize>, p: u32) -> u64 {
        let r = match oi {
            Some(i) => &mut self.heap[i].as_mut().unwrap().rng,
            None => &mut self.rngs[p as usize],
        };
        ((urandom(r, 0, u32::MAX) as u64) << 32) | urandom(r, 0, u32::MAX) as u64
    }

    /// The values the current cycle of `randc` variable `key` of object `oi` has given (a
    /// static one's, keys from 1 << 31, are the simulation's).
    fn randc_set(&self, oi: Option<usize>, key: u32) -> Option<&HashSet<u64>> {
        match oi.filter(|_| key >> 31 == 0) {
            Some(i) => self.heap[i].as_ref().unwrap().randc.get(&key),
            None => self.randc.get(&key),
        }
    }

    /// (as `randc_set`, created when missing)
    fn randc_set_mut(&mut self, oi: Option<usize>, key: u32) -> &mut HashSet<u64> {
        match oi.filter(|_| key >> 31 == 0) {
            Some(i) => self.heap[i].as_mut().unwrap().randc.entry(key).or_default(),
            None => self.randc.entry(key).or_default(),
        }
    }

    /// A released signal takes its drivers' value again: re-run the waiting processes that drive
    /// `sig`, or let it float (z) when nothing drives it.
    fn kick(&mut self, sig: u32) {
        let ws = self.writers.get(&sig).cloned().unwrap_or_default();
        // a net no continuous assignment drives (only forces write it) floats again: z
        let target_sig = |t: &Target| match *t {
            Target::Whole { sig }
            | Target::Part { sig, .. }
            | Target::DynPart { sig, .. }
            | Target::Elem { sig, .. }
            | Target::ElemK { sig, .. }
            | Target::ElemPart { sig, .. }
            | Target::ElemDynPart { sig, .. } => sig,
        };
        // the drivers: writers with a store that is not a force (a process that only forces
        // the signal is procedural: it must not run again, see below)
        let ws: Vec<u32> = ws
            .into_iter()
            .filter(|&w| {
                self.prog.procs[w as usize]
                    .code
                    .iter()
                    .any(|i| matches!(i, Instr::Store { t, mode, .. } if target_sig(t) == sig && !matches!(mode, StoreMode::Force | StoreMode::Reforce)))
            })
            .collect();
        let driven = !ws.is_empty();
        let r = self.sigs[sig as usize];
        if !driven && r.depth == 0 && self.prog.signals[sig as usize].kind == SigKind::Wire {
            let old = lsb_code(&self.mem, r.slot, r.width);
            let n = nw(r.width);
            let mask = self.force_mask.get(&sig).cloned();
            let mut changed = false;
            for i in 0..n {
                let full = if i + 1 == n { crate::tmask(r.width) } else { !0 };
                let free = full & !mask.as_ref().map_or(0, |m| m[i]);
                let (a, b) = (r.slot as usize + i, r.slot as usize + n + i);
                let (na, nb) = (self.mem[a] & !free, self.mem[b] | free);
                changed |= (na, nb) != (self.mem[a], self.mem[b]);
                self.mem[a] = na;
                self.mem[b] = nb;
            }
            if changed {
                self.notify(sig, old);
            }
        }
        for w in ws {
            // a continuous assignment of a constant: it ran once and ended; it runs again
            let code = &self.prog.procs[w as usize].code;
            let pr = &self.procs[w as usize];
            if pr.class == ProcClass::Normal
                && pr.wait == NONE
                && matches!(code.get(pr.pc as usize), Some(Instr::Halt))
                && code.iter().all(|i| match i {
                    Instr::Store { mode, .. } => *mode == StoreMode::Blocking,
                    Instr::Wait { .. } | Instr::Delay { .. } | Instr::Jmp { .. } | Instr::Jz { .. } | Instr::Fork { .. } => false,
                    _ => true,
                })
            {
                self.procs[w as usize].pc = 0;
                self.push_active(w);
                continue;
            }
            let pr = &mut self.procs[w as usize];
            if pr.wait != NONE && pr.class != ProcClass::Spawned {
                pr.wait = NONE;
                if pr.rank != NONE {
                    let c = pr.rank as usize;
                    self.comb_bits[c >> 6] |= 1 << (c & 63);
                    self.comb_lo = self.comb_lo.min(c >> 6);
                    self.comb_wake();
                } else {
                    self.push_active(w);
                }
            }
        }
    }

    /// Write out buffered output (and print `FX_GENSTATS` counts).
    pub fn flush(&mut self) {
        if let Some(st) = &self.genstats {
            let mut v: Vec<_> = st.iter().collect();
            v.sort_by_key(|x| std::cmp::Reverse(*x.1));
            for (k, n) in v.iter().take(25) {
                eprintln!("gen {n:>12} {k}");
            }
        }
        let _ = self.out.flush();
        if let Some(v) = &mut self.vcd {
            v.flush();
        }
        for f in self.files.values_mut() {
            if let FileH::W(f) = f {
                let _ = f.flush();
            }
        }
    }

    /// Run the current time step to its end: active, inactive, NBA, reactive and postponed regions,
    /// until nothing is left in them.
    fn timestep(&mut self) {
        loop {
            // Combinational processes settle before the next active process runs: continuous
            // assignments propagate "immediately", as with Icarus's FIFO order in the common
            // `data = x; clk = 1;` testbench race, and at time 0 every combinational process
            // reaches its first wait before initial blocks change its inputs.
            let front = self.active.front().map(|a| a.1).unwrap_or(u64::MAX);
            if self.comb_seq < front {
                if self.settle() {
                    return;
                }
                continue;
            }
            if let Some((p, _, g)) = self.active.pop_front() {
                if self.procs[p as usize].gen != g {
                    continue; // disabled or restarted since it was woken
                }
                self.exec(p);
                // (`$finish` ends the simulation at once, IEEE 1800-2017 20.2: the rest of
                // the time step, its NBAs and its Postponed region do not run)
                if self.finished {
                    return;
                }
                continue;
            }
            if !self.kicks.is_empty() {
                // the time-0 run of always_comb blocks: in the reference after the inactive
                // events the first active pass scheduled
                for p in std::mem::take(&mut self.kicks) {
                    self.delay(p, 0);
                }
            }
            if !self.inactive.is_empty() {
                for (p, g) in std::mem::take(&mut self.inactive) {
                    if self.procs[p as usize].gen == g {
                        self.push_active(p);
                    }
                }
                continue;
            }
            if self.hot.nba_len != 0 {
                self.apply_nba();
                continue;
            }
            // (IEEE 1800-2017 4.4.2.7: the Observed region has nothing here; the Reactive
            // region runs assertion action blocks, then the active regions again)
            if !self.reactive.is_empty() {
                for (p, g) in std::mem::take(&mut self.reactive) {
                    if self.procs[p as usize].gen == g {
                        self.push_active(p);
                    }
                }
                continue;
            }
            break;
        }
        if !self.prog.samples.is_empty() {
            self.sample();
        }
        if !self.postponed.is_empty() {
            let pp = std::mem::take(&mut self.postponed);
            for p in pp {
                self.exec(p);
            }
        }
        if self.history.is_some() {
            self.record_history();
        }
        if self.dump_pending {
            // $dumpvars / a trace started in this time step: the values at its end
            self.dump_pending = false;
            let v = self.vcd.as_mut().unwrap();
            v.time(self.time);
            v.begin_dumpvars();
            for (i, r) in self.sigs.iter().enumerate() {
                if r.depth == 0 {
                    v.write_value(i as u32, &self.mem, r.slot, r.width);
                }
            }
            v.end_dumpvars();
            for &s in &self.dirty {
                self.is_dirty[s as usize] = false;
            }
            self.dirty.clear();
        } else if self.dumping && !self.dirty.is_empty() {
            self.dump_dirty();
        } else if !self.dirty.is_empty() {
            for &s in &self.dirty {
                self.is_dirty[s as usize] = false;
            }
            self.dirty.clear();
        }
    }

    /// Append this time step's changes (all values after `history_start`) to the history.
    fn record_history(&mut self) {
        let h = self.history.as_mut().unwrap();
        let t = self.time;
        let mut rec = |s: u32, r: &SigRt| {
            let n = 2 * nw(r.width);
            h.record(s, t, &self.mem[r.slot as usize..r.slot as usize + n]);
        };
        if self.history_pending {
            self.history_pending = false;
            for s in 0..self.nreal {
                rec(s, &self.sigs[s as usize]);
            }
        } else {
            for &s in &self.dirty {
                rec(s, &self.sigs[s as usize]);
            }
        }
    }

    /// Record the value history of every non-array signal from the end of the current time
    /// step on, using at most `budget` bytes.
    pub fn history_start(&mut self, budget: usize) {
        let widths: Vec<u32> = (0..self.prog.signals.len())
            .map(|s| {
                let r = &self.sigs[s];
                if r.depth == 0 && (s as u32) < self.nreal { r.width } else { 0 }
            })
            .collect();
        self.history = Some(History::new(&widths, budget));
        self.history_pending = true;
        self.track = true;
    }

    /// The recorded value history.
    pub fn history(&self) -> Option<&History> {
        self.history.as_ref()
    }

    /// The recorded value history, to index it (`History::prepare`).
    pub fn history_mut(&mut self) -> Option<&mut History> {
        self.history.as_mut()
    }

    /// Declaration info of a signal.
    pub fn signal_info(&self, sig: u32) -> &crate::SignalInfo {
        &self.prog.signals[sig as usize]
    }

    /// The time precision (power of ten of a tick in seconds).
    pub fn precision(&self) -> i32 {
        self.prog.precision
    }

    /// Wake process `p` in the active region (FIFO).
    #[inline]
    fn push_active(&mut self, p: u32) {
        let g = self.procs[p as usize].gen;
        self.active.push_back((p, self.seq, g));
        self.seq += 1;
    }

    /// Suspend `p` for `d` ticks (0: the inactive region of this time step).
    #[inline]
    fn delay(&mut self, p: u32, d: u64) {
        let g = self.procs[p as usize].gen;
        if d == 0 {
            self.inactive.push((p, g));
        } else {
            self.future.entry(self.time + d).or_default().push(Fut::Wake(p, g));
        }
    }

    /// The process definition (code) that process or instance `p` runs.
    #[inline(always)]
    fn def(&self, p: u32) -> u32 {
        if p < self.inst_base {
            p
        } else {
            self.inst_def[(p - self.inst_base) as usize]
        }
    }

    /// A new instance of fork branch `d` (which is still running): its id, None if too many
    /// run at once.
    #[cold]
    #[inline(never)]
    fn new_instance(&mut self, d: u32) -> Option<u32> {
        let q = match self.inst_free.pop() {
            Some(q) => {
                self.inst_def[(q - self.inst_base) as usize] = d;
                q
            }
            None => {
                if self.procs.len() >= self.procs.capacity() {
                    return None;
                }
                let q = self.procs.len() as u32;
                let mut r = self.procs[d as usize];
                r.gen = 0;
                self.procs.push(r);
                self.rngs.push(0);
                self.inst_def.push(d);
                #[cfg(feature = "jit")]
                if let Some(j) = &self.jit {
                    let lo = j.table_off[d as usize];
                    let hi = j.table_off.get(d as usize + 1).copied().unwrap_or(j.tables.len());
                    let mut t: Box<[u32]> = j.tables[lo..hi].into();
                    // (word 0: the process id, for its record)
                    t[0] = q;
                    self.inst_entries.push((j.fns[d as usize], t.as_ptr()));
                    self.inst_tables.push(t);
                }
                q
            }
        };
        #[cfg(feature = "jit")]
        if let Some(t) = self.inst_tables.get_mut((q - self.inst_base) as usize) {
            if let Some(j) = &self.jit {
                // a reused id may have run another branch
                let lo = j.table_off[d as usize];
                let hi = j.table_off.get(d as usize + 1).copied().unwrap_or(j.tables.len());
                if t.len() != hi - lo {
                    *t = j.tables[lo..hi].into();
                } else {
                    t.copy_from_slice(&j.tables[lo..hi]);
                }
                t[0] = q;
                self.inst_entries[(q - self.inst_base) as usize] = (j.fns[d as usize], t.as_ptr());
            }
        }
        let r = self.procs[d as usize];
        let pr = &mut self.procs[q as usize];
        pr.class = r.class;
        pr.rank = NONE;
        pr.started = true;
        self.insts[d as usize].push(q);
        self.any_insts = true;
        // the instances take turns holding the branch's frame; the running one has it now
        if !self.prog.procs[d as usize].frame.is_empty() && self.resident[d as usize] == FRAME_OFF {
            self.resident[d as usize] = d;
            self.any_swap = true;
        }
        Some(q)
    }

    /// Put instance `q`'s frame of branch `d` into memory (saving the one there).
    #[cold]
    #[inline(never)]
    fn make_resident(&mut self, d: u32, q: u32) {
        let r = self.resident[d as usize];
        if r == q {
            return;
        }
        if r != FRAME_FREE {
            let v = self.frame_words(d);
            self.saved_frames.insert(r, v);
        }
        let frame = std::mem::take(&mut self.prog.procs[d as usize].frame);
        match self.saved_frames.remove(&q) {
            Some(v) => {
                let mut k = 0;
                for &(lo, n) in &frame {
                    self.mem[lo as usize..(lo + n) as usize].copy_from_slice(&v[k..k + n as usize]);
                    k += n as usize;
                }
            }
            // a new instance starts from the initial memory image
            None => {
                for &(lo, n) in &frame {
                    self.mem[lo as usize..(lo + n) as usize].copy_from_slice(&self.prog.mem[lo as usize..(lo + n) as usize]);
                }
            }
        }
        self.prog.procs[d as usize].frame = frame;
        self.resident[d as usize] = q;
    }

    /// Bits [lsb, lsb + w) of `sig` are no longer forced; a net takes its drivers' value again
    /// at once.
    fn unforce(&mut self, sig: u32, lsb: u32, w: u32) {
        let Some(m) = self.force_mask.get_mut(&sig) else { return };
        let r = self.sigs[sig as usize];
        let n = nw(r.width);
        let mut rel = vec![0u64; n];
        for b in lsb..lsb + w {
            let k = 1 << (b % 64);
            if m[(b / 64) as usize] & k != 0 {
                rel[(b / 64) as usize] |= k;
            }
            m[(b / 64) as usize] &= !k;
        }
        let all_free = m.iter().all(|&x| x == 0);
        if all_free {
            self.force_mask.remove(&sig);
        }
        let Some(sh) = (if all_free { self.driven_shadow.remove(&sig) } else { self.driven_shadow.get(&sig).cloned() }) else { return };
        let base = r.slot as usize;
        let old = lsb_code(&self.mem, r.slot, r.width);
        let mut changed = false;
        for i in 0..n {
            let k = rel[i];
            for plane in [0, n] {
                let v = (self.mem[base + plane + i] & !k) | (sh[plane + i] & k);
                changed |= v != self.mem[base + plane + i];
                self.mem[base + plane + i] = v;
            }
        }
        if changed {
            self.notify(sig, old);
        }
    }

    /// The current contents of branch `d`'s frame.
    fn frame_words(&self, d: u32) -> Vec<u64> {
        let mut v = Vec::new();
        for &(lo, n) in &self.prog.procs[d as usize].frame {
            v.extend_from_slice(&self.mem[lo as usize..(lo + n) as usize]);
        }
        v
    }

    /// Instance or branch `p` has ended: its frame is no longer needed; an extra instance's
    /// id becomes free.
    #[cold]
    #[inline(never)]
    fn instance_done(&mut self, p: u32) {
        let d = self.def(p);
        self.saved_frames.remove(&p);
        if !self.binds.is_empty() {
            self.unbind(p);
        }
        if !self.ubinds.is_empty() {
            self.unit_unbind(p);
        }
        if self.resident[d as usize] == p {
            self.resident[d as usize] = FRAME_FREE;
        }
        if p >= self.inst_base {
            self.insts[d as usize].retain(|&x| x != p);
            self.procs[p as usize].gen = self.procs[p as usize].gen.wrapping_add(1);
            self.procs[p as usize].wait = NONE;
            self.inst_free.push(p);
        }
    }

    /// A process ran to its end: a finished fork branch lets its parent's join count down.
    fn proc_done(&mut self, p: u32) {
        if self.proc_handles {
            self.proc_end(p, 0);
        }
        let pr = &mut self.procs[p as usize];
        if pr.class != ProcClass::Spawned || pr.done {
            return;
        }
        pr.done = true;
        let (parent, no) = (pr.parent, pr.fork_no);
        if parent != NONE && self.procs[parent as usize].joining > 0 && matches!(self.procs[parent as usize].join_fork, f if f == NONE || f == no) {
            let pp = &mut self.procs[parent as usize];
            pp.joining -= 1;
            if pp.joining == 0 {
                self.push_active(parent);
            }
        }
        if self.any_insts || self.any_swap || !self.ubinds.is_empty() {
            self.instance_done(p);
        }
    }

    /// Process `p` (its current incarnation) ended in `state`: its awaiters continue.
    fn proc_end(&mut self, p: u32, state: u8) {
        let g = self.procs[p as usize].gen;
        self.proc_ends.entry((p, g)).or_insert(state);
        let mut k = 0;
        while k < self.awaiters.len() {
            let (t, tg, w, wg) = self.awaiters[k];
            if t == p && tg == g {
                self.awaiters.swap_remove(k);
                if self.procs[w as usize].gen == wg {
                    self.push_active(w);
                }
            } else {
                k += 1;
            }
        }
    }

    /// The process and incarnation of a `std::process` id; None for an invalid one.
    fn proc_of(&self, id: u64) -> Option<(u32, u32)> {
        let p = (id & 0xffff_ffff) as u32;
        (p > 0 && (p as usize) <= self.procs.len()).then(|| (p - 1, (id >> 32) as u32))
    }

    /// `Instr::Proc` for process `p`. Returns true if `p` suspended or ended.
    fn exec_proc(&mut self, p: u32, op: ProcOp, d: u32, a: u32, pc: usize) -> bool {
        self.proc_handles = true;
        let (d, a) = (d as usize, a as usize);
        let id = if a == NONE as usize || self.mem[a + 1] != 0 { 0 } else { self.mem[a] };
        let target = self.proc_of(id);
        // (an incarnation that is not the current one has ended)
        let ended = |me: &Self, (q, g): (u32, u32)| -> Option<u8> {
            me.proc_ends.get(&(q, g)).copied().or((me.procs[q as usize].gen != g).then_some(0))
        };
        match op {
            ProcOp::Self_ => {
                self.mem[d] = ((self.procs[p as usize].gen as u64) << 32) | (p as u64 + 1);
                self.mem[d + 1] = 0;
            }
            ProcOp::Srandom | ProcOp::GetRandstate | ProcOp::SetRandstate => {
                // (a process that has ended keeps its state; nothing changes for no process)
                let q = target.map(|t| t.0 as usize);
                if let Some(q) = q.filter(|&q| q >= self.rngs.len()) {
                    self.rngs.resize(q + 1, 0);
                }
                match op {
                    ProcOp::Srandom => {
                        if let Some(q) = q {
                            self.rngs[q] = self.mem[d] as u32 as i32;
                        }
                    }
                    ProcOp::GetRandstate => {
                        let s = q.map(|q| format!("{}", self.rngs[q] as u32)).unwrap_or_default();
                        self.put_str(d as u32, s.as_bytes());
                    }
                    _ => {
                        let s = self.str_at(d as u32);
                        match (q, std::str::from_utf8(&s).ok().and_then(|t| t.trim().parse::<u32>().ok())) {
                            (Some(q), Some(v)) => self.rngs[q] = v as i32,
                            (Some(_), None) => {
                                let _ = writeln!(self.out, "WARNING: set_randstate: '{}' is not a state get_randstate gave", String::from_utf8_lossy(&s));
                            }
                            _ => {}
                        }
                    }
                }
            }
            ProcOp::Status => {
                let s = match target {
                    None => 0,
                    Some(t) => match ended(self, t) {
                        Some(s) => s as u64,
                        None if t.0 == p => 1,
                        None => 2,
                    },
                };
                self.mem[d] = s;
                self.mem[d + 1] = 0;
            }
            ProcOp::Kill => {
                let Some(t) = target.filter(|&t| ended(self, t).is_none()) else { return false };
                // the process and the branches it started (and theirs)
                let mut stack = vec![t.0];
                let mut killed = Vec::new();
                let n = self.procs.len() as u32;
                while let Some(q) = stack.pop() {
                    killed.push(q);
                    for c in (0..self.nprocs).chain(self.inst_base..n) {
                        let ch = &self.procs[c as usize];
                        if ch.parent == q && ch.class == ProcClass::Spawned && !ch.done {
                            stack.push(c);
                        }
                    }
                }
                let mut stopped = false;
                for q in killed {
                    // (as at its end: the parent's join counts it, awaiters continue)
                    self.proc_end(q, 4);
                    self.proc_done(q);
                    let pr = &mut self.procs[q as usize];
                    pr.wait = NONE;
                    pr.joining = 0;
                    pr.done = true;
                    pr.gen = pr.gen.wrapping_add(1);
                    stopped |= q == p;
                }
                return stopped;
            }
            ProcOp::Await => {
                let Some(t) = target.filter(|&t| ended(self, t).is_none()) else { return false };
                if t.0 == p {
                    let _ = writeln!(self.out, "ERROR: a process awaits itself");
                    self.finished = true;
                    return true;
                }
                let pr = &mut self.procs[p as usize];
                pr.pc = pc as u32;
                pr.wait = NONE;
                let g = pr.gen;
                self.awaiters.push((t.0, t.1, p, g));
                return true;
            }
        }
        false
    }

    /// Start fork branches. Returns true if the parent waits for them.
    fn fork(&mut self, p: u32, children: &[u32], join: u8) -> bool {
        let no = self.procs[p as usize].forks.wrapping_add(1);
        self.procs[p as usize].forks = no;
        let bind = self.pending_bind.take();
        // IEEE leaves the order open; Icarus starts the branches last to first
        for &d in children.iter().rev() {
            // a branch still running from an earlier fork: another instance of it
            let c = if self.procs[d as usize].done {
                d
            } else {
                match self.new_instance(d) {
                    Some(q) => q,
                    None => {
                        let _ = writeln!(self.out, "ERROR: more than {MAX_INSTANCES} fork branches running at once");
                        self.finished = true;
                        return false;
                    }
                }
            };
            // the fork block's automatic variables, as the forking process set them
            if self.prog.procs[d as usize].capture {
                let v = self.frame_words(d);
                self.saved_frames.insert(c, v);
                if self.resident[d as usize] == c {
                    self.resident[d as usize] = FRAME_FREE;
                }
            }
            // a branch of a fork that a recursive call reached again shares that call's
            // variables; a branch of a bound process's fork shares what it shares
            match bind.or_else(|| self.binds.get(&p).copied()) {
                Some(b) => {
                    self.unbind(c);
                    if b.home == NONE {
                        self.snap_refs[b.src as usize] += 1;
                    }
                    self.binds.insert(c, b);
                }
                None if !self.binds.is_empty() => self.unbind(c),
                None => {}
            }
            // a branch of a fork inside a shared subroutine uses that call's frame; a
            // branch of such a branch, the same
            let ub = self.unit_chain.last().map(|a| (a.unit, a.act)).or_else(|| self.ubinds.get(&p).copied());
            if !self.ubinds.is_empty() {
                self.unit_unbind(c);
            }
            if let Some((u, act)) = ub {
                self.ubinds.insert(c, (u, act));
                self.unit_refs.entry(act).or_insert((0, false)).0 += 1;
            }
            // (its generator: seeded from the parent's)
            self.rngs[c as usize] = urandom(&mut self.rngs[p as usize], 0, u32::MAX) as i32;
            let ch = &mut self.procs[c as usize];
            ch.parent = p;
            ch.pc = 0;
            ch.wait = NONE;
            ch.gen = ch.gen.wrapping_add(1);
            ch.done = false;
            ch.joining = 0;
            ch.fork_no = no;
            match self.prog.procs[d as usize].code.first() {
                Some(Instr::Wait { ctl }) if join == 3 => {
                    let ch = &mut self.procs[c as usize];
                    ch.wait = *ctl;
                    ch.pc = 1;
                    ch.wseq = self.hot.wseq;
                    self.hot.wseq += 1;
                }
                _ => self.push_active(c),
            }
        }
        let n = children.len() as u32;
        let joining = match join {
            0 => n,
            1 => n.min(1),
            _ => 0,
        };
        self.procs[p as usize].joining = joining;
        self.procs[p as usize].join_fork = no;
        joining > 0
    }

    /// End the named blocks of a disable target: their fork branches stop, a process inside a
    /// block continues after it. Returns (new pc of `p` if it continues, whether `p` stopped).
    fn disable(&mut self, p: u32, target: u32, pc: usize) -> (Option<usize>, bool) {
        let mut new_pc = None;
        let mut stopped = false;
        if target == NONE {
            // disable fork: every branch started by `p`, and their branches
            let mut stack = vec![p];
            let n = self.procs.len() as u32;
            let mut ended = Vec::new();
            while let Some(q) = stack.pop() {
                for c in (0..self.nprocs).chain(self.inst_base..n) {
                    let ch = &mut self.procs[c as usize];
                    if ch.parent == q && ch.class == ProcClass::Spawned && !ch.done {
                        ch.done = true;
                        ch.wait = NONE;
                        ch.gen = ch.gen.wrapping_add(1);
                        ch.joining = 0;
                        stack.push(c);
                        ended.push(c);
                    }
                }
            }
            if self.any_insts || self.any_swap || !self.ubinds.is_empty() {
                ended.into_iter().for_each(|c| self.instance_done(c));
            }
            return (None, false);
        }
        for &b in &self.prog.disables[target as usize].clone() {
            let blk = self.prog.blocks[b as usize].clone();
            // the block's fork branches, with their running instances
            let mut kids: Vec<u32> = blk.children.clone();
            if self.any_insts {
                for &c in &blk.children {
                    if let Some(v) = self.insts.get(c as usize) {
                        kids.extend(v.iter().copied());
                    }
                }
            }
            for c in kids {
                let ch = &mut self.procs[c as usize];
                if !ch.done {
                    ch.done = true;
                    ch.wait = NONE;
                    ch.gen = ch.gen.wrapping_add(1);
                    ch.joining = 0;
                    if c == p {
                        stopped = true;
                    }
                    if ch.class == ProcClass::Spawned && (self.any_insts || self.any_swap || !self.ubinds.is_empty()) {
                        self.instance_done(c);
                    }
                }
            }
            let q = blk.proc;
            if q == p {
                // the disabling process itself: continue after the block if it is inside it
                if !stopped && pc > blk.start as usize && pc <= blk.end as usize {
                    new_pc = Some(blk.end as usize);
                }
                continue;
            }
            let pr = &mut self.procs[q as usize];
            let inside = pr.pc > blk.start && pr.pc <= blk.end && !(pr.class == ProcClass::Spawned && pr.done);
            if inside {
                pr.pc = blk.end;
                pr.wait = NONE;
                pr.joining = 0;
                pr.gen = pr.gen.wrapping_add(1);
                self.push_active(q);
            }
        }
        (new_pc, stopped)
    }

    /// A combinational process became pending: the settle is ordered by its first wake.
    #[inline]
    fn comb_wake(&mut self) {
        if self.comb_seq == u64::MAX {
            self.comb_seq = self.seq;
            self.seq += 1;
        }
    }

    /// Run pending combinational processes in rank order. Returns true on $finish.
    #[inline]
    fn settle(&mut self) -> bool {
        loop {
            while self.comb_lo < self.comb_bits.len() && self.comb_bits[self.comb_lo] == 0 {
                self.comb_lo += 1;
            }
            if self.comb_lo >= self.comb_bits.len() {
                self.comb_seq = u64::MAX;
                return false;
            }
            let w = self.comb_bits[self.comb_lo];
            let bit = w.trailing_zeros() as usize;
            self.comb_bits[self.comb_lo] = w & (w - 1);
            let c = (self.comb_lo << 6) | bit;
            let k = self.comb_order[c];
            self.cur_comb = c as u32;
            self.exec(k);
            self.cur_comb = NONE;
            if self.finished {
                return true;
            }
        }
    }

    /// Write the signals changed in this time step to the VCD file.
    fn dump_dirty(&mut self) {
        let vcd = self.vcd.as_mut().unwrap();
        vcd.time(self.time);
        for &s in &self.dirty {
            let r = self.sigs[s as usize];
            vcd.write_value(s, &self.mem, r.slot, r.width);
            self.is_dirty[s as usize] = false;
        }
        self.dirty.clear();
    }

    /// Queue a ≤64-bit NBA of a whole signal (`sig` NONE: a marker of generic entry `slot`).
    #[inline]
    fn push_small(&mut self, sig: u32, slot: u32, a: u64, b: u64) {
        if self.hot.nba_len == self.hot.nba_cap {
            unsafe { self.nbaq.set_len(self.hot.nba_len as usize) };
            self.nbaq.reserve(self.nbaq.len().max(256));
            self.hot.nba_ptr = self.nbaq.as_mut_ptr();
            self.hot.nba_cap = self.nbaq.capacity() as u64;
        }
        // SAFETY: nba_len < nba_cap, the buffer belongs to `nbaq`
        unsafe { *self.hot.nba_ptr.add(self.hot.nba_len as usize) = NbaE { sig, slot, a, b } };
        self.hot.nba_len += 1;
    }

    /// Queue a generic NBA entry.
    fn push_generic(&mut self, e: Nba) {
        let i = self.nba.len() as u32;
        self.nba.push(e);
        self.push_small(NONE, i, 0, 0);
    }

    /// The NBA region: apply the queued nonblocking stores in order.
    fn apply_nba(&mut self) {
        unsafe { self.nbaq.set_len(self.hot.nba_len as usize) };
        let q = std::mem::take(&mut self.nbaq);
        self.hot.nba_len = 0;
        self.hot.nba_ptr = std::ptr::null_mut();
        self.hot.nba_cap = 0;
        let list = std::mem::take(&mut self.nba);
        let vals = std::mem::take(&mut self.nba_vals);
        self.stats.nba_updates += q.len() as u64;
        for e in &q {
            if e.sig != NONE {
                let d = e.slot as usize;
                if self.mem[d] != e.a || self.mem[d + 1] != e.b {
                    let old = ((self.mem[d] & 1) | ((self.mem[d + 1] & 1) << 1)) as u8;
                    self.mem[d] = e.a;
                    self.mem[d + 1] = e.b;
                    self.notify(e.sig, old);
                }
                continue;
            }
            let g = &list[e.slot as usize];
            let n = 2 * nw(g.sw);
            let o = g.off as usize;
            self.apply(g.sig, g.res, &vals[o..o + n], g.sw);
        }
        // reuse the queue's buffer (nothing is scheduled while NBAs are applied)
        let mut q = q;
        q.clear();
        if self.hot.nba_len == 0 && self.nbaq.capacity() == 0 {
            self.hot.nba_ptr = q.as_mut_ptr();
            self.hot.nba_cap = q.capacity() as u64;
            self.nbaq = q;
        }
        // reuse allocations
        let mut list = list;
        list.clear();
        let mut vals = vals;
        vals.clear();
        if self.nba.is_empty() {
            self.nba = list;
        }
        if self.nba_vals.is_empty() {
            self.nba_vals = vals;
        }
    }

    /// Instances of fork branches wait on their branch's controls: those in fan-out entries
    /// [lo, hi) whose control fires join `wake_buf`.
    #[cold]
    #[inline(never)]
    fn notify_insts(&mut self, lo: u32, hi: u32, vector: bool, old: u8, new: u8) {
        for i in lo..hi {
            let f = self.fan[i as usize];
            if (f.proc as usize) < self.insts.len() && !self.insts[f.proc as usize].is_empty() {
                for k in 0..self.insts[f.proc as usize].len() {
                    let q = self.insts[f.proc as usize][k];
                    let pr = &mut self.procs[q as usize];
                    if pr.wait != f.ctl || (vector && !edge_fires(f.edge, old, new)) {
                        continue;
                    }
                    pr.wait = NONE;
                    self.wake_buf.push((pr.wseq, q));
                }
            }
        }
    }

    /// Signal `sig` changed (`old`: the two-bit code of its old bit 0): wake its waiters whose edge
    /// matches and mark its combinational readers.
    #[inline]
    fn notify(&mut self, sig: u32, old: u8) {
        let r = self.sigs[sig as usize];
        if let Some(st) = &mut self.genstats {
            let name = if (sig as usize) < self.prog.signals.len() { self.prog.signals[sig as usize].name.clone() } else { format!("vsig{sig}") };
            *st.entry(format!("notify {name} fan={} cfan={}", r.fan_hi - r.fan_lo, r.cfan_hi - r.cfan_lo)).or_default() += 1;
        }
        if r.parent != NONE {
            self.notify(r.parent, 0);
        }
        if self.track && sig < self.nreal && !self.is_dirty[sig as usize] {
            self.is_dirty[sig as usize] = true;
            self.dirty.push(sig);
        }
        for i in r.cfan_lo..r.cfan_hi {
            // a combinational process is either waiting on its inputs or running right now
            let c = unsafe { *self.cfan.get_unchecked(i as usize) };
            if c != self.cur_comb {
                let wi = (c >> 6) as usize;
                self.comb_bits[wi] |= 1 << (c & 63);
                self.comb_wake();
                if wi < self.comb_lo {
                    self.comb_lo = wi;
                }
            }
        }
        if r.fan_lo == r.fan_hi {
            return;
        }
        let new = if r.depth == 0 { lsb_code(&self.mem, r.slot, r.width) } else { 0 };
        if self.any_insts {
            self.notify_insts(r.fan_lo, r.fan_hi, r.depth == 0, old, new);
        }
        for i in r.fan_lo..r.fan_hi {
            let f = self.fan[i as usize];
            if f.proc == UNIT_PROC {
                if r.depth != 0 || edge_fires(f.edge, old, new) {
                    self.wake_unit_waiters(f.ctl);
                }
                continue;
            }
            let pr = &mut self.procs[f.proc as usize];
            if pr.wait != f.ctl {
                continue;
            }
            if r.depth == 0 && !edge_fires(f.edge, old, new) {
                continue;
            }
            pr.wait = NONE;
            if pr.rank != NONE {
                let c = pr.rank as usize;
                self.comb_bits[c >> 6] |= 1 << (c & 63);
                self.comb_wake();
                if (c >> 6) < self.comb_lo {
                    self.comb_lo = c >> 6;
                }
            } else if pr.class == ProcClass::Postponed {
                self.postponed.push(f.proc);
            } else {
                self.wake_buf.push((pr.wseq, f.proc));
            }
        }
        match self.wake_buf.len() {
            0 => {}
            1 => {
                let p = self.wake_buf[0].1;
                self.wake_buf.clear();
                self.push_active(p);
            }
            _ => {
                // newest waiter first (Icarus order)
                let mut buf = std::mem::take(&mut self.wake_buf);
                buf.sort_unstable_by_key(|w| std::cmp::Reverse(w.0));
                for &(_, p) in &buf {
                    self.push_active(p);
                }
                buf.clear();
                self.wake_buf = buf;
            }
        }
    }

    /// Write `src` (planes of a `sw`-bit value) into a signal, notifying on change.
    fn apply(&mut self, sig: u32, res: Res, src: &[u64], sw: u32) {
        let r = self.sigs[sig as usize];
        let n = nw(r.width);
        let ns = nw(sw);
        let mut base = r.slot as usize;
        let old = if r.depth == 0 { lsb_code(&self.mem, r.slot, r.width) } else { 0 };
        // forced bits keep their value (unless this is the force itself)
        let keep = match self.keep_override.take() {
            Some(k) => Some(k),
            None if !self.force_bypass && r.depth == 0 => self.force_mask.get(&sig).cloned(),
            None => None,
        };
        let snap = keep.as_ref().map(|_| self.mem[base..base + 2 * n].to_vec());
        let changed = match res {
            Res::Whole | Res::Elem(_) => {
                if let Res::Elem(e) = res {
                    base += e as usize * 2 * n;
                }
                let dst = &mut self.mem[base..base + 2 * n];
                if dst == &src[..2 * n] {
                    false
                } else {
                    dst.copy_from_slice(&src[..2 * n]);
                    true
                }
            }
            Res::Bits { lsb, w, soff } | Res::ElemBits { lsb, w, soff, .. } => {
                if let Res::ElemBits { e, .. } = res {
                    base += e as usize * 2 * n;
                }
                let mut changed = false;
                for plane in 0..2 {
                    let mut i = 0;
                    while i < w {
                        let len = (w - i).min(64);
                        let v = ops::get_bits(src, plane * ns, soff + i, len);
                        let o = ops::get_bits(&self.mem, base + plane * n, lsb + i, len);
                        if v != o {
                            ops::set_bits(&mut self.mem, base + plane * n, lsb + i, len, v);
                            changed = true;
                        }
                        i += len;
                    }
                }
                changed
            }
        };
        let changed = match snap {
            Some(old_words) => {
                let m = keep.as_ref().unwrap();
                // (a store to a forced net: what its drivers now give the forced bits)
                if let Some(sh) = self.driven_shadow.get_mut(&sig) {
                    for i in 0..n {
                        let k = m[i];
                        sh[i] = (sh[i] & !k) | (self.mem[base + i] & k);
                        sh[n + i] = (sh[n + i] & !k) | (self.mem[base + n + i] & k);
                    }
                }
                for i in 0..n {
                    let k = m[i];
                    self.mem[base + i] = (self.mem[base + i] & !k) | (old_words[i] & k);
                    self.mem[base + n + i] = (self.mem[base + n + i] & !k) | (old_words[n + i] & k);
                }
                self.mem[base..base + 2 * n] != old_words[..]
            }
            None => changed,
        };
        if changed {
            let e = match res {
                Res::Elem(e) | Res::ElemBits { e, .. } => e,
                _ => NONE,
            };
            if e != NONE {
                self.notify_elem(sig, e);
            } else {
                self.notify(sig, old);
            }
        }
    }

    /// The bit range [lsb, lsb + w) a resolved store covers in a (non-array) signal.
    fn res_bits(&self, sig: u32, res: Res) -> Option<(u32, u32)> {
        match res {
            Res::Whole => Some((0, self.sigs[sig as usize].width)),
            Res::Bits { lsb, w, .. } => Some((lsb, w)),
            _ => None,
        }
    }

    /// An element of an array changed: notify its own signal if it has one, else the array.
    #[inline]
    fn notify_elem(&mut self, sig: u32, e: u32) {
        if self.has_elem[sig as usize] {
            if let Some(&v) = self.elem_sig.get(&(sig, e)) {
                self.notify(v, 0);
                return;
            }
        }
        self.notify(sig, 0);
    }

    /// Blocking store of bits [lsb, lsb+w) of a ≤64-bit array element.
    #[inline]
    #[allow(clippy::too_many_arguments)] // the operands of one fast op
    fn store_elem_part(&mut self, sig: u32, ea: u64, eb: u64, lsb: u8, w: u8, a: u64, b: u64) {
        let r = self.sigs[sig as usize];
        if eb != 0 || ea >= r.depth as u64 {
            return;
        }
        let d = r.slot as usize + 2 * ea as usize;
        let mask = fast::mk(w) << lsb;
        let na = (self.mem[d] & !mask) | ((a << lsb) & mask);
        let nb = (self.mem[d + 1] & !mask) | ((b << lsb) & mask);
        if self.mem[d] != na || self.mem[d + 1] != nb {
            self.mem[d] = na;
            self.mem[d + 1] = nb;
            self.notify_elem(sig, ea as u32);
        }
    }

    /// Non-blocking store of a ≤64-bit array element (the index is taken now).
    #[inline]
    fn nba_elem(&mut self, sig: u32, ea: u64, eb: u64, a: u64, b: u64) {
        let r = self.sigs[sig as usize];
        if eb != 0 || ea >= r.depth as u64 {
            return;
        }
        let slot = r.slot + 2 * ea as u32;
        // notify the element's own signal if it has one, else the array
        let target = if self.has_elem[sig as usize] {
            self.elem_sig.get(&(sig, ea as u32)).copied().unwrap_or(sig)
        } else {
            sig
        };
        self.push_small(target, slot, a, b);
    }

    /// Blocking store of bits [lsb, lsb+w) (w ≤ 64) of a wide signal (`n` words per plane).
    #[inline]
    #[allow(clippy::too_many_arguments)] // the operands of one fast op
    fn store_part_wide(&mut self, sig: u32, slot: u32, lsb: u32, w: u8, n: u8, a: u64, b: u64) {
        let (base, n) = (slot as usize, n as usize);
        let old = ((self.mem[base] & 1) | ((self.mem[base + n] & 1) << 1)) as u8;
        let mut changed = false;
        for (plane, v) in [(0usize, a), (1usize, b)] {
            let o = ops::get_bits(&self.mem, base + plane * n, lsb, w as u32);
            if o != v {
                ops::set_bits(&mut self.mem, base + plane * n, lsb, w as u32, v);
                changed = true;
            }
        }
        if changed {
            self.notify(sig, old);
        }
    }

    /// Blocking store of a ≤64-bit array element; the index (value ea, unknown eb) is a plain
    /// element number. Out-of-range or unknown indices write nothing.
    #[inline]
    fn store_elem(&mut self, sig: u32, ea: u64, eb: u64, a: u64, b: u64) {
        let r = self.sigs[sig as usize];
        if eb != 0 || ea >= r.depth as u64 {
            return;
        }
        let d = r.slot as usize + 2 * ea as usize;
        if self.mem[d] != a || self.mem[d + 1] != b {
            self.mem[d] = a;
            self.mem[d + 1] = b;
            self.notify_elem(sig, ea as u32);
        }
    }

    /// The offset an `Index` gives (None: unknown bits in it).
    #[inline]
    fn index(&self, ix: &Index) -> Option<i64> {
        let v = ops::read_index(&self.mem, ix.slot as usize, ix.w, ix.signed)?;
        Some(if ix.neg { ix.k.saturating_sub(v) } else { v.saturating_add(ix.k) })
    }

    /// Resolve a target to (signal, destination, source width).
    fn resolve(&self, t: &Target) -> Option<(u32, Res, u32)> {
        match *t {
            Target::Whole { sig } => Some((sig, Res::Whole, self.sigs[sig as usize].width)),
            Target::Part { sig, lsb, w } => Some((sig, Res::Bits { lsb, w, soff: 0 }, w)),
            Target::DynPart { sig, ix, w } => {
                let off = self.index(&ix)?;
                let width = self.sigs[sig as usize].width as i64;
                let lo = off.max(0);
                let hi = off.saturating_add(w as i64).min(width);
                if lo >= hi {
                    return None;
                }
                Some((sig, Res::Bits { lsb: lo as u32, w: (hi - lo) as u32, soff: (lo - off) as u32 }, w))
            }
            Target::Elem { sig, ix } => {
                let e = self.index(&ix)?;
                let r = &self.sigs[sig as usize];
                if e < 0 || e >= r.depth as i64 {
                    return None;
                }
                Some((sig, Res::Elem(e as u32), r.width))
            }
            Target::ElemK { sig, e } => Some((sig, Res::Elem(e), self.sigs[sig as usize].width)),
            Target::ElemPart { sig, ix, lsb, w } => {
                let e = self.index(&ix)?;
                let r = &self.sigs[sig as usize];
                if e < 0 || e >= r.depth as i64 {
                    return None;
                }
                Some((sig, Res::ElemBits { e: e as u32, lsb, w, soff: 0 }, w))
            }
            Target::ElemDynPart { sig, ix, bix, w } => {
                let e = self.index(&ix)?;
                let r = &self.sigs[sig as usize];
                if e < 0 || e >= r.depth as i64 {
                    return None;
                }
                let off = self.index(&bix)?;
                let lo = off.max(0);
                let hi = off.saturating_add(w as i64).min(r.width as i64);
                if lo >= hi {
                    return None;
                }
                Some((sig, Res::ElemBits { e: e as u32, lsb: lo as u32, w: (hi - lo) as u32, soff: (lo - off) as u32 }, w))
            }
        }
    }

    /// Store the `sw`-bit value at slot `s` into target `t` (blocking, NBA, forced, ...).
    fn store(&mut self, t: &Target, s: u32, mode: StoreMode) {
        let Some((sig, res, sw)) = self.resolve(t) else { return };
        let n = 2 * nw(sw);
        let s = s as usize;
        match mode {
            StoreMode::Force => {
                let r = self.sigs[sig as usize];
                if r.depth == 0 && self.prog.signals[sig as usize].kind == SigKind::Wire {
                    // the drivers' value of the bits not forced so far
                    let n = nw(r.width);
                    let cur = self.mem[r.slot as usize..r.slot as usize + 2 * n].to_vec();
                    let old = self.force_mask.get(&sig).cloned().unwrap_or_else(|| vec![0; n]);
                    let sh = self.driven_shadow.entry(sig).or_insert_with(|| cur.clone());
                    for i in 0..n {
                        sh[i] = (sh[i] & old[i]) | (cur[i] & !old[i]);
                        sh[n + i] = (sh[n + i] & old[i]) | (cur[n + i] & !old[i]);
                    }
                }
                if let Some((lsb, w)) = self.res_bits(sig, res) {
                    let words = nw(self.sigs[sig as usize].width);
                    let m = self.force_mask.entry(sig).or_insert_with(|| vec![0; words]);
                    for b in lsb..lsb + w {
                        m[(b / 64) as usize] |= 1 << (b % 64);
                    }
                }
                let tmp: Vec<u64> = self.mem[s..s + n].to_vec();
                self.force_bypass = true;
                self.apply(sig, res, &tmp, sw);
                self.force_bypass = false;
            }
            StoreMode::Reforce => {
                let r = self.sigs[sig as usize];
                if r.depth == 0 {
                    // the bits no longer forced keep their value
                    let Some(m) = self.force_mask.get(&sig) else { return };
                    self.keep_override = Some(m.iter().map(|&x| !x).collect());
                }
                let tmp: Vec<u64> = self.mem[s..s + n].to_vec();
                self.force_bypass = true;
                self.apply(sig, res, &tmp, sw);
                self.force_bypass = false;
                self.keep_override = None;
            }
            StoreMode::Blocking => {
                if n == 2 {
                    let tmp = [self.mem[s], self.mem[s + 1]];
                    self.apply(sig, res, &tmp, sw);
                } else {
                    let mut tmp = std::mem::take(&mut self.scratch);
                    tmp.clear();
                    tmp.extend_from_slice(&self.mem[s..s + n]);
                    self.apply(sig, res, &tmp, sw);
                    self.scratch = tmp;
                }
            }
            StoreMode::Nba => {
                let forceable = (sig as usize) < self.prog.signals.len() && self.prog.signals[sig as usize].forced;
                if n == 2 && matches!(res, Res::Whole) && !forceable {
                    let slot = self.sigs[sig as usize].slot;
                    let (a, b) = (self.mem[s], self.mem[s + 1]);
                    self.push_small(sig, slot, a, b);
                    return;
                }
                let off = self.nba_vals.len() as u32;
                self.nba_vals.extend_from_slice(&self.mem[s..s + n]);
                self.push_generic(Nba { sig, res, off, sw });
            }
            StoreMode::Inertial(ds) => {
                // the delay: per changed bit rise (to 1), fall (to 0), turn-off (to z) or the
                // smallest (to x), the largest of those; word 3 = 1: only the LSB's transition
                // decides (module paths; rise when the LSB does not change)
                let ds = ds as usize;
                let (r, f, t, lsb_rule) = (self.mem[ds], self.mem[ds + 1], self.mem[ds + 2], self.mem[ds + 3] == 1);
                let t = if t == u64::MAX { r.min(f) } else { t };
                let hn = n / 2;
                let rs = self.sigs[sig as usize];
                let nws = nw(rs.width);
                let (base, lsb0) = match res {
                    Res::Whole => (rs.slot as usize, 0),
                    Res::Bits { lsb, soff, .. } => (rs.slot as usize, lsb as i64 - soff as i64),
                    Res::Elem(e) => (rs.slot as usize + e as usize * 2 * nws, 0),
                    Res::ElemBits { e, lsb, soff, .. } => (rs.slot as usize + e as usize * 2 * nws, lsb as i64 - soff as i64),
                };
                let bit_delay = |na: u64, nb: u64| match (na, nb) {
                    (1, 0) => r,
                    (0, 0) => f,
                    (0, _) => t,
                    _ => r.min(f).min(t),
                };
                let mut d = 0u64;
                let mut changed = false;
                let nbits = if lsb_rule { 1 } else { sw };
                for i in 0..nbits {
                    let (na, nb) = (ops::get_bits(&self.mem, s, i, 1), ops::get_bits(&self.mem, s + hn, i, 1));
                    let tb = lsb0 + i as i64;
                    let (oa, ob) = if tb >= 0 && (tb as u32) < rs.width {
                        (ops::get_bits(&self.mem, base, tb as u32, 1), ops::get_bits(&self.mem, base + nws, tb as u32, 1))
                    } else {
                        (na, nb)
                    };
                    if (oa, ob) != (na, nb) {
                        changed = true;
                        d = d.max(bit_delay(na, nb));
                    }
                }
                if lsb_rule && !changed {
                    // the LSB stays: the rise delay if anything else changes
                    d = r;
                }
                let lsb = match res {
                    Res::Bits { lsb, .. } | Res::ElemBits { lsb, .. } => lsb,
                    Res::Elem(e) => e,
                    Res::Whole => 0,
                };
                let key = (sig, lsb);
                let val: Box<[u64]> = self.mem[s..s + n].into();
                // the value already on its way: the pending update stays as it is
                if self.inertial.get(&key).is_some_and(|p| p.val == val) {
                    return;
                }
                self.inertial_seq = self.inertial_seq.wrapping_add(1);
                let gen = self.inertial_seq;
                if d == 0 {
                    self.inertial.remove(&key);
                    self.apply(sig, res, &val, sw);
                } else {
                    self.inertial.insert(key, PendingInertial { gen, val: val.clone() });
                    self.future.entry(self.time + d).or_default().push(Fut::Inertial { key, gen, sig, res, sw, val });
                }
            }
            StoreMode::NbaDelay(ds) => {
                let d = ops::read_u64(&self.mem, ds as usize, 64).unwrap_or(0);
                let val: Box<[u64]> = self.mem[s..s + n].into();
                if d == 0 {
                    let off = self.nba_vals.len() as u32;
                    self.nba_vals.extend_from_slice(&val);
                    self.push_generic(Nba { sig, res, off, sw });
                } else {
                    self.future.entry(self.time + d).or_default().push(Fut::Nba { sig, res, sw, val });
                }
            }
        }
    }

    /// Compile all processes to native code (no-op without the `jit` feature).
    pub fn enable_jit(&mut self) -> Result<(), String> {
        #[cfg(feature = "jit")]
        {
            let cb = crate::jit::Callbacks {
                notify: cb_notify,
                nba: cb_nba,
                nba_wide: cb_nba_wide,
                store_elem: cb_store_elem,
                store_elem_part: cb_store_elem_part,
                nba_elem: cb_nba_elem,
                store_part_wide: cb_store_part_wide,
                gen: cb_gen,
                delay: cb_delay,
                halt: cb_halt,
            };
            let j = crate::jit::compile(
                &self.code.ops,
                &self.code.orig,
                self.prog.scratch_words,
                &cb,
                std::mem::size_of::<ProcRt>() as u32,
            )?;
            self.entries = (0..j.fns.len()).map(|p| (j.fns[p], j.tables[j.table_off[p]..].as_ptr())).collect();
            self.jit = Some(j);
        }
        Ok(())
    }

    /// Execute process `p` until it suspends.
    fn exec(&mut self, p: u32) {
        if p >= self.nprocs && p < self.inst_base {
            // an edge group: run every member (each from its wait), then wait again as a group
            // members run newest waiter first: they re-wait in the order they ran, so the order
            // alternates from one activation to the next (Icarus's LIFO waiting lists)
            let g = (p - self.nprocs) as usize;
            let n = self.groups[g].len();
            let rev = self.group_rev[g];
            for i in 0..n {
                let m = self.groups[g][if rev { n - 1 - i } else { i }];
                self.exec(m);
                if self.finished {
                    return;
                }
            }
            self.group_rev[g] = !rev;
            let pr = &mut self.procs[p as usize];
            pr.wait = NONE - 1 - g as u32;
            pr.wseq = self.hot.wseq;
            self.hot.wseq += 1;
            return;
        }
        self.stats.activations += 1;
        // (the call's frame first: the branch's own words may lie inside it)
        if !self.ubinds.is_empty() {
            if let Some(&(u, act)) = self.ubinds.get(&p) {
                self.unit_resident(u, act);
            }
        }
        if self.any_swap {
            let d = self.def(p);
            if self.resident[d as usize] != FRAME_OFF {
                self.make_resident(d, p);
            }
        }
        if !self.binds.is_empty() {
            if let Some(b) = self.binds.get(&p).copied() {
                self.exec_bound(p, b);
                return;
            }
        }
        self.exec_body(p);
    }

    /// Run a branch bound to its forking call's variables: they are in place while it runs.
    #[cold]
    #[inline(never)]
    fn exec_bound(&mut self, p: u32, b: Bind) {
        let (dst, n) = (b.dst as usize, b.n as usize);
        if b.home == NONE {
            let own = self.mem[dst..dst + n].to_vec();
            self.mem[dst..dst + n].copy_from_slice(&self.snaps[b.src as usize]);
            self.exec_body(p);
            let now = self.mem[dst..dst + n].to_vec();
            self.snaps[b.src as usize] = now;
            self.mem[dst..dst + n].copy_from_slice(&own);
            return;
        }
        let h = &self.procs[b.home as usize];
        if h.gen != b.gen || h.done {
            // (the call has ended: the branch keeps the values it has)
            self.unbind(p);
            self.exec_body(p);
            return;
        }
        let own = self.mem[dst..dst + n].to_vec();
        let shared = match self.home_words(b) {
            Some((off, _)) => self.saved_frames[&b.home][off..off + n].to_vec(),
            None => self.mem[b.src as usize..b.src as usize + n].to_vec(),
        };
        self.mem[dst..dst + n].copy_from_slice(&shared);
        self.exec_body(p);
        let now = self.mem[dst..dst + n].to_vec();
        match self.home_words(b) {
            Some((off, _)) => self.saved_frames.get_mut(&b.home).unwrap()[off..off + n].copy_from_slice(&now),
            None => self.mem[b.src as usize..b.src as usize + n].copy_from_slice(&now),
        }
        self.mem[dst..dst + n].copy_from_slice(&own);
    }

    /// Process `p` no longer shares a call's variables; a copy nobody shares is freed.
    fn unbind(&mut self, p: u32) {
        if let Some(b) = self.binds.remove(&p) {
            if b.home == NONE {
                let r = &mut self.snap_refs[b.src as usize];
                *r -= 1;
                if *r == 0 {
                    self.snaps[b.src as usize] = Vec::new();
                }
            }
        }
    }

    /// Where the forking process of binding `b` keeps its words: Some((offset, ())) in its
    /// saved frame when another instance holds its frame, None in memory.
    fn home_words(&self, b: Bind) -> Option<(usize, ())> {
        let d = self.def(b.home);
        let r = self.resident[d as usize];
        if r == FRAME_OFF || r == b.home {
            return None;
        }
        let saved = self.saved_frames.get(&b.home)?;
        let mut off = 0usize;
        for &(lo, w) in &self.prog.procs[d as usize].frame {
            if b.src >= lo && b.src + b.n <= lo + w {
                let o = off + (b.src - lo) as usize;
                return (o + b.n as usize <= saved.len()).then_some((o, ()));
            }
            off += w as usize;
        }
        None
    }

    /// Execute process `p` (its frame in place) until it suspends.
    fn exec_body(&mut self, p: u32) {
        if self.time >= self.trace {
            eprintln!("{} proc {p} {} pc {}", self.time, self.prog.procs[self.def(p) as usize].name, self.procs[p as usize].pc);
        }
        #[cfg(feature = "jit")]
        if !self.entries.is_empty() {
            let (f, table) = if p < self.inst_base {
                unsafe { *self.entries.get_unchecked(p as usize) }
            } else {
                self.inst_entries[(p - self.inst_base) as usize]
            };
            // (a process too large to compile is interpreted, below)
            if let Some(f) = f {
                let pc = self.procs[p as usize].pc;
                let mem = self.mem.as_mut_ptr();
                self.hot.procs = self.procs.as_mut_ptr() as *mut u8;
                let hot = &mut self.hot as *mut Hot;
                // SAFETY: generated code only touches `mem` at compiler-allocated slots, its
                // own process record, the NBA queue through `hot`, and calls back into cb_*.
                unsafe { f(self as *mut Sim, mem, pc, table, hot) };
                return;
            }
        }
        // SAFETY: the code is never modified while the simulation runs, and `self.code` outlives
        // this call; avoiding the Rc clone keeps a refcount update off every activation.
        let code: &Code = unsafe { &*Rc::as_ptr(&self.code) };
        let d = self.def(p);
        let ops = &code.ops[d as usize][..];
        let orig = &code.orig[d as usize][..];
        let mut pc = self.procs[p as usize].pc as usize;
        // SAFETY: slots are allocated by the compiler inside `mem`, which never shrinks.
        macro_rules! m {
            ($i:expr) => {
                *unsafe { self.mem.get_unchecked_mut($i as usize) }
            };
        }
        loop {
            let op = unsafe { *ops.get_unchecked(pc) };
            pc += 1;
            match op {
                // the interpreter runs wide ops through the generic path (the JIT compiles them)
                Op::Gen | Op::GenJ | Op::WResolve { .. } | Op::WCopy { .. } | Op::WAnd { .. } | Op::WOr { .. } | Op::WXor { .. } | Op::WNot { .. } | Op::WAdd { .. } | Op::WSub { .. } | Op::WEq { .. } | Op::WNe { .. } | Op::WCaseEq { .. } | Op::WCaseNe { .. } | Op::WLt { .. } | Op::WLe { .. } | Op::WSlice { .. } | Op::WResize { .. } | Op::WIns { .. } | Op::WMux { .. } | Op::WBool { .. } | Op::WStore { .. } | Op::WNba { .. } => {
                    if self.exec_gen(p, &orig[pc - 1], &mut pc) {
                        return;
                    }
                }
                Op::ArrRead1 { d, base, ix, depth } => {
                    let (e, x) = (m!(ix), m!(ix + 1));
                    if x == 0 && e < depth as u64 {
                        let src = base as usize + 2 * e as usize;
                        m!(d) = m!(src);
                        m!(d + 1) = m!(src + 1);
                    } else if self.exec_gen(p, &orig[pc - 1], &mut pc) {
                        return;
                    }
                }
                Op::DynSlice1 { d, s, ix, w, sw } => {
                    let (off, x) = (m!(ix), m!(ix + 1));
                    // (w <= sw, so the in-range test cannot overflow)
                    if x == 0 && off <= (sw - w) as u64 {
                        let mask = fast::mk(w);
                        m!(d) = (m!(s) >> off) & mask;
                        m!(d + 1) = (m!(s + 1) >> off) & mask;
                    } else if self.exec_gen(p, &orig[pc - 1], &mut pc) {
                        return;
                    }
                }
                Op::LNot1 { d, s } => {
                    let (a, b) = (m!(s), m!(s + 1));
                    let (v, x) = if a & !b != 0 {
                        (0, 0)
                    } else if b == 0 {
                        (1, 0)
                    } else {
                        (1, 1)
                    };
                    m!(d) = v;
                    m!(d + 1) = x;
                }
                Op::LtS1 { d, a, b, w } | Op::LeS1 { d, a, b, w } => {
                    if (m!(a + 1) | m!(b + 1)) != 0 {
                        m!(d) = 1;
                        m!(d + 1) = 1;
                    } else {
                        let (x, y) = (fast::sext(m!(a), w as u32) as i64, fast::sext(m!(b), w as u32) as i64);
                        m!(d) = if matches!(op, Op::LtS1 { .. }) { x < y } else { x <= y } as u64;
                        m!(d + 1) = 0;
                    }
                }
                Op::Resolve1 { d, a, b, w } => {
                    let (v, x) = fast::resolve1(m!(a), m!(a + 1), m!(b), m!(b + 1), fast::mk(w));
                    m!(d) = v;
                    m!(d + 1) = x;
                }
                Op::StorePart1 { sig, s, slot, lsb, w } => {
                    let mask = fast::mk(w) << lsb;
                    let (oa, ob) = (m!(slot), m!(slot + 1));
                    let na = (oa & !mask) | ((m!(s) << lsb) & mask);
                    let nb = (ob & !mask) | ((m!(s + 1) << lsb) & mask);
                    if na != oa || nb != ob {
                        m!(slot) = na;
                        m!(slot + 1) = nb;
                        self.notify(sig, ((oa & 1) | ((ob & 1) << 1)) as u8);
                    }
                }
                Op::StoreElem1 { sig, s, ix } => {
                    let (ea, eb, a, b) = (m!(ix), m!(ix + 1), m!(s), m!(s + 1));
                    self.store_elem(sig, ea, eb, a, b);
                }
                Op::StoreElemPart1 { sig, s, ix, lsb, w } => {
                    let (ea, eb, a, b) = (m!(ix), m!(ix + 1), m!(s), m!(s + 1));
                    self.store_elem_part(sig, ea, eb, lsb, w, a, b);
                }
                Op::NbaElem1 { sig, s, ix } => {
                    let (ea, eb, a, b) = (m!(ix), m!(ix + 1), m!(s), m!(s + 1));
                    self.nba_elem(sig, ea, eb, a, b);
                }
                Op::StorePartW { sig, s, slot, lsb, w, n } => {
                    let (a, b) = (m!(s), m!(s + 1));
                    self.store_part_wide(sig, slot, lsb, w, n, a, b);
                }
                Op::Copy1 { d, s } => {
                    m!(d) = m!(s);
                    m!(d + 1) = m!(s + 1);
                }
                Op::Ins1 { d, s, off, w } => {
                    let mask = fast::mk(w) << off;
                    m!(d) = (m!(d) & !mask) | ((m!(s) << off) & mask);
                    m!(d + 1) = (m!(d + 1) & !mask) | ((m!(s + 1) << off) & mask);
                }
                Op::Slice1 { d, s, sh, w } => {
                    m!(d) = (m!(s) >> sh) & fast::mk(w);
                    m!(d + 1) = (m!(s + 1) >> sh) & fast::mk(w);
                }
                Op::Trunc1 { d, s, w } => {
                    let mask = fast::mk(w);
                    m!(d) = m!(s) & mask;
                    m!(d + 1) = m!(s + 1) & mask;
                }
                Op::Sext1 { d, s, sw, w } => {
                    let mask = fast::mk(w);
                    m!(d) = fast::sext(m!(s), sw as u32) & mask;
                    m!(d + 1) = fast::sext(m!(s + 1), sw as u32) & mask;
                }
                Op::Not1 { d, s, w } => {
                    let mask = fast::mk(w);
                    let (a, b) = (m!(s), m!(s + 1));
                    m!(d) = (!a | b) & mask;
                    m!(d + 1) = b;
                }
                Op::To21 { d, s } => {
                    let (a, b) = (m!(s), m!(s + 1));
                    m!(d) = a & !b;
                    m!(d + 1) = 0;
                }
                Op::And1 { d, a, b } => {
                    let (r, x) = fast::and1(m!(a), m!(a + 1), m!(b), m!(b + 1));
                    m!(d) = r;
                    m!(d + 1) = x;
                }
                Op::Or1 { d, a, b } => {
                    let (r, x) = fast::or1(m!(a), m!(a + 1), m!(b), m!(b + 1));
                    m!(d) = r;
                    m!(d + 1) = x;
                }
                Op::Xor1 { d, a, b } => {
                    let x = m!(a + 1) | m!(b + 1);
                    m!(d) = (m!(a) ^ m!(b)) | x;
                    m!(d + 1) = x;
                }
                Op::Xnor1 { d, a, b, w } => {
                    let mask = fast::mk(w);
                    let x = m!(a + 1) | m!(b + 1);
                    m!(d) = (!(m!(a) ^ m!(b)) | x) & mask;
                    m!(d + 1) = x;
                }
                Op::Add1 { d, a, b, w } => {
                    let mask = fast::mk(w);
                    if (m!(a + 1) | m!(b + 1)) == 0 {
                        m!(d) = m!(a).wrapping_add(m!(b)) & mask;
                        m!(d + 1) = 0;
                    } else {
                        m!(d) = mask;
                        m!(d + 1) = mask;
                    }
                }
                Op::Sub1 { d, a, b, w } => {
                    let mask = fast::mk(w);
                    if (m!(a + 1) | m!(b + 1)) == 0 {
                        m!(d) = m!(a).wrapping_sub(m!(b)) & mask;
                        m!(d + 1) = 0;
                    } else {
                        m!(d) = mask;
                        m!(d + 1) = mask;
                    }
                }
                Op::Mul1 { d, a, b, w } => {
                    let mask = fast::mk(w);
                    if (m!(a + 1) | m!(b + 1)) == 0 {
                        m!(d) = m!(a).wrapping_mul(m!(b)) & mask;
                        m!(d + 1) = 0;
                    } else {
                        m!(d) = mask;
                        m!(d + 1) = mask;
                    }
                }
                Op::Eq1 { d, a, b } | Op::Ne1 { d, a, b } => {
                    let (va, xa, vb, xb) = (m!(a), m!(a + 1), m!(b), m!(b + 1));
                    let ne = matches!(op, Op::Ne1 { .. }) as u64;
                    if (xa | xb) == 0 {
                        m!(d) = ((va == vb) as u64) ^ ne;
                        m!(d + 1) = 0;
                    } else if (va ^ vb) & !xa & !xb != 0 {
                        m!(d) = ne;
                        m!(d + 1) = 0;
                    } else {
                        m!(d) = 1;
                        m!(d + 1) = 1;
                    }
                }
                Op::CaseEq1 { d, a, b } => {
                    m!(d) = (m!(a) == m!(b) && m!(a + 1) == m!(b + 1)) as u64;
                    m!(d + 1) = 0;
                }
                Op::CaseNe1 { d, a, b } => {
                    m!(d) = !(m!(a) == m!(b) && m!(a + 1) == m!(b + 1)) as u64;
                    m!(d + 1) = 0;
                }
                Op::Lt1 { d, a, b } => {
                    if (m!(a + 1) | m!(b + 1)) == 0 {
                        m!(d) = (m!(a) < m!(b)) as u64;
                        m!(d + 1) = 0;
                    } else {
                        m!(d) = 1;
                        m!(d + 1) = 1;
                    }
                }
                Op::Le1 { d, a, b } => {
                    if (m!(a + 1) | m!(b + 1)) == 0 {
                        m!(d) = (m!(a) <= m!(b)) as u64;
                        m!(d + 1) = 0;
                    } else {
                        m!(d) = 1;
                        m!(d + 1) = 1;
                    }
                }
                Op::Shl1 { d, a, b, w } | Op::Shr1 { d, a, b, w } => {
                    let mask = fast::mk(w);
                    if m!(b + 1) != 0 {
                        m!(d) = mask;
                        m!(d + 1) = mask;
                    } else {
                        let k = m!(b);
                        if k >= w as u64 {
                            m!(d) = 0;
                            m!(d + 1) = 0;
                        } else if matches!(op, Op::Shl1 { .. }) {
                            m!(d) = (m!(a) << k) & mask;
                            m!(d + 1) = (m!(a + 1) << k) & mask;
                        } else {
                            m!(d) = m!(a) >> k;
                            m!(d + 1) = m!(a + 1) >> k;
                        }
                    }
                }
                Op::Cat2 { d, hi, lo, sh } => {
                    m!(d) = (m!(hi) << sh) | m!(lo);
                    m!(d + 1) = (m!(hi + 1) << sh) | m!(lo + 1);
                }
                Op::Mux1 { d, c, t, f } => {
                    let (ca, cb) = (m!(c), m!(c + 1));
                    if ca & !cb != 0 {
                        m!(d) = m!(t);
                        m!(d + 1) = m!(t + 1);
                    } else if cb == 0 {
                        m!(d) = m!(f);
                        m!(d + 1) = m!(f + 1);
                    } else {
                        // unknown condition: bits where both sides are the same 0 or 1 are kept, others x
                        let (ta, tb, fa, fb) = (m!(t), m!(t + 1), m!(f), m!(f + 1));
                        let diff = (ta ^ fa) | tb | fb;
                        m!(d) = ta | diff;
                        m!(d + 1) = tb | diff;
                    }
                }
                Op::Bool1 { d, s } => {
                    let (a, b) = (m!(s), m!(s + 1));
                    if a & !b != 0 {
                        m!(d) = 1;
                        m!(d + 1) = 0;
                    } else if b == 0 {
                        m!(d) = 0;
                        m!(d + 1) = 0;
                    } else {
                        m!(d) = 1;
                        m!(d + 1) = 1;
                    }
                }
                Op::RedAnd1 { d, s, w } => {
                    let mask = fast::mk(w);
                    let (a, b) = (m!(s), m!(s + 1));
                    if (!a & !b & mask) != 0 {
                        m!(d) = 0;
                        m!(d + 1) = 0;
                    } else if b != 0 {
                        m!(d) = 1;
                        m!(d + 1) = 1;
                    } else {
                        m!(d) = 1;
                        m!(d + 1) = 0;
                    }
                }
                Op::RedXor1 { d, s } => {
                    let (a, b) = (m!(s), m!(s + 1));
                    if b != 0 {
                        m!(d) = 1;
                        m!(d + 1) = 1;
                    } else {
                        m!(d) = (a.count_ones() & 1) as u64;
                        m!(d + 1) = 0;
                    }
                }
                Op::Jmp { to } => pc = to as usize,
                Op::Jz1 { c, to } => {
                    if m!(c) & !m!(c + 1) == 0 {
                        pc = to as usize;
                    }
                }
                Op::Store1 { sig, s, slot } => {
                    let (a, b) = (m!(s), m!(s + 1));
                    let (oa, ob) = (m!(slot), m!(slot + 1));
                    if oa != a || ob != b {
                        m!(slot) = a;
                        m!(slot + 1) = b;
                        self.notify(sig, ((oa & 1) | ((ob & 1) << 1)) as u8);
                    }
                }
                Op::Wait { ctl } => {
                    let pr = &mut self.procs[p as usize];
                    pr.wait = ctl;
                    pr.pc = pc as u32;
                    pr.wseq = self.hot.wseq;
                    self.hot.wseq += 1;
                    return;
                }
                Op::Delay { s } => {
                    let d = if m!(s + 1) == 0 { m!(s) } else { 0 };
                    self.delay(p, d);
                    self.procs[p as usize].pc = pc as u32;
                    return;
                }
                Op::Halt => {
                    let pr = &mut self.procs[p as usize];
                    pr.pc = (pc - 1) as u32;
                    pr.wait = NONE;
                    self.proc_done(p);
                    return;
                }
                Op::Nba1 { sig, s, slot } => {
                    let (a, b) = (m!(s), m!(s + 1));
                    self.push_small(sig, slot, a, b);
                }
            }
        }
    }

    /// A call of shared subroutine `u` begins (before its arguments are stored): a new
    /// activation gets the unit's frame, the one in memory is saved. Returns true if the
    /// calls nest too deeply (the simulation stops).
    fn save_unit(&mut self, u: u32) -> bool {
        if self.unit_chain.len() + self.unit_pending.len() >= 100_000 || self.unit_saved_words > 64 << 20 {
            let depth = self.unit_chain.len() + self.unit_pending.len();
            let _ = writeln!(self.out, "ERROR: recursion too deep ({depth} calls) in {}", self.prog.units[u as usize].name);
            self.finished = true;
            self.flush();
            self.unit_reset();
            return true;
        }
        self.unit_next += 1;
        let act = self.unit_next;
        let prev = self.unit_res[u as usize];
        self.unit_resident(u, act);
        self.unit_pending.push((u, act, prev));
        false
    }

    /// Put activation `act`'s frame of unit `u` into memory (saving the one there). A new
    /// activation takes the memory as it is.
    #[inline]
    fn unit_resident(&mut self, u: u32, act: u64) {
        let r = self.unit_res[u as usize];
        if r == act {
            return;
        }
        let frame = &self.prog.units[u as usize].frame;
        if !frame.is_empty() {
            if r != 0 {
                let mut v = Vec::with_capacity(frame.iter().map(|f| f.1 as usize).sum());
                for &(lo, n) in frame {
                    v.extend_from_slice(&self.mem[lo as usize..(lo + n) as usize]);
                }
                self.unit_saved_words += v.len();
                self.unit_saved.insert(r, v);
            }
            if let Some(v) = self.unit_saved.remove(&act) {
                self.unit_saved_words -= v.len();
                let mut k = 0;
                for &(lo, n) in &self.prog.units[u as usize].frame {
                    self.mem[lo as usize..(lo + n) as usize].copy_from_slice(&v[k..k + n as usize]);
                    k += n as usize;
                }
            }
        }
        self.unit_res[u as usize] = act;
    }

    /// Activation `act` of unit `u` has ended (or was abandoned): its frame is dropped.
    fn unit_end(&mut self, u: u32, act: u64) {
        if let Some(r) = self.unit_refs.get_mut(&act) {
            // (fork branches still use its frame)
            r.1 = true;
            return;
        }
        self.unit_drop(u, act);
    }

    /// Drop activation `act` of unit `u`: its frame is no longer in memory or saved.
    fn unit_drop(&mut self, u: u32, act: u64) {
        if self.unit_res[u as usize] == act {
            self.unit_res[u as usize] = 0;
        }
        if let Some(v) = self.unit_saved.remove(&act) {
            self.unit_saved_words -= v.len();
        }
    }

    /// Every call of a shared subroutine is abandoned (the simulation stops).
    fn unit_reset(&mut self) {
        self.unit_pending.clear();
        self.unit_chain.clear();
        self.unit_susp.clear();
        self.ubinds.clear();
        self.unit_refs.clear();
        self.unit_saved.clear();
        self.unit_saved_words = 0;
        self.unit_res.fill(0);
    }

    /// Fork branch `p` no longer uses the frame of the call that started it (it ended or
    /// another branch takes its id); calls it was suspended in are abandoned.
    #[cold]
    #[inline(never)]
    fn unit_unbind(&mut self, p: u32) {
        if let Some((_, _, chain)) = self.unit_susp.remove(&p) {
            for c in chain {
                self.unit_end(c.unit, c.act);
            }
        }
        let Some((u, act)) = self.ubinds.remove(&p) else { return };
        let r = self.unit_refs.get_mut(&act).unwrap();
        r.0 -= 1;
        if r.0 == 0 {
            let ended = r.1;
            self.unit_refs.remove(&act);
            if ended {
                self.unit_drop(u, act);
            }
        }
    }

    /// Wake the processes waiting on event control `ctl` of a shared subroutine.
    #[cold]
    #[inline(never)]
    fn wake_unit_waiters(&mut self, ctl: u32) {
        let Some(ws) = self.unit_waiters.remove(&ctl) else { return };
        for q in ws {
            let pr = &mut self.procs[q as usize];
            // (a process that stopped waiting there is left out)
            if pr.wait == ctl {
                pr.wait = NONE;
                if pr.class == ProcClass::Postponed {
                    self.postponed.push(q);
                } else {
                    self.wake_buf.push((pr.wseq, q));
                }
            }
        }
    }

    /// Run (or continue) the call of shared subroutine `u` that process `p` makes with the
    /// `CallUnit` before `pc`, the units it calls included; its results go to `dsts`.
    /// Returns true if the process suspended inside the call or must stop (`$finish`, a
    /// kill); a suspended process continues the call when it runs that `CallUnit` again.
    #[inline(never)]
    fn call_unit(&mut self, p: u32, u: u32, dsts: &[u32], pc: usize) -> bool {
        // SAFETY: as in `exec_body`, the code outlives the call and is never modified
        let code: &Code = unsafe { &*Rc::as_ptr(&self.code) };
        let gen = self.procs[p as usize].gen;
        let at = (pc - 1) as u32;
        let mut resumed = false;
        if !self.unit_susp.is_empty() {
            if let Some((g, cpc, chain)) = self.unit_susp.remove(&p) {
                if g == gen && cpc == at && chain.first().is_some_and(|c| c.unit == u) {
                    self.unit_chain = chain;
                    resumed = true;
                } else {
                    // (the process was disabled or restarted while it waited inside)
                    for c in chain {
                        self.unit_end(c.unit, c.act);
                    }
                }
            }
        }
        if !resumed {
            let Some((pu, act, prev)) = self.unit_pending.pop() else { return false };
            debug_assert_eq!(pu, u);
            self.unit_chain.clear();
            self.unit_chain.push(UAct { unit: u, pc: 0, act, prev });
        }
        'act: loop {
            let top = *self.unit_chain.last().unwrap();
            let cur = top.unit;
            self.unit_resident(cur, top.act);
            let mut upc = top.pc as usize;
            loop {
                let ins = &code.units[cur as usize][upc];
                upc += 1;
                match ins {
                    Instr::CallUnit { unit, .. } => {
                        let Some((pu, act, prev)) = self.unit_pending.pop() else { return false };
                        debug_assert_eq!(pu, *unit);
                        self.unit_chain.last_mut().unwrap().pc = upc as u32;
                        self.unit_chain.push(UAct { unit: *unit, pc: 0, act, prev });
                        continue 'act;
                    }
                    Instr::RetUnit { srcs } => {
                        let vals: Vec<Vec<u64>> = srcs.iter().map(|&(s, n)| self.mem[s as usize..(s + n) as usize].to_vec()).collect();
                        self.unit_end(cur, top.act);
                        // (the activation in memory before the call, if it waits for its
                        // frame: the caller's, whose arguments may be half stored)
                        if top.prev != 0 && self.unit_saved.contains_key(&top.prev) {
                            self.unit_resident(cur, top.prev);
                        }
                        self.unit_chain.pop();
                        let ds: &[u32] = match self.unit_chain.last() {
                            None => dsts,
                            Some(c) => match &code.units[c.unit as usize][c.pc as usize - 1] {
                                Instr::CallUnit { dsts, .. } => dsts,
                                _ => unreachable!("a unit call returns after its CallUnit"),
                            },
                        };
                        for (d, v) in ds.iter().zip(&vals) {
                            self.mem[*d as usize..*d as usize + v.len()].copy_from_slice(v);
                        }
                        if self.unit_chain.is_empty() {
                            return false;
                        }
                        continue 'act;
                    }
                    Instr::Wait { ctl } => {
                        let pr = &mut self.procs[p as usize];
                        pr.wait = *ctl;
                        pr.wseq = self.hot.wseq;
                        self.hot.wseq += 1;
                        self.unit_waiters.entry(*ctl).or_default().push(p);
                        self.unit_chain.last_mut().unwrap().pc = upc as u32;
                        return self.unit_suspend(p, gen, at);
                    }
                    _ => {
                        if self.exec_gen(p, ins, &mut upc) {
                            if self.finished {
                                self.unit_reset();
                                return true;
                            }
                            // (where it suspended: `exec_gen` put it in the process's pc)
                            self.unit_chain.last_mut().unwrap().pc = self.procs[p as usize].pc;
                            return self.unit_suspend(p, gen, at);
                        }
                    }
                }
            }
        }
    }

    /// Process `p` (of generation `gen`) suspended inside the shared subroutine calls of
    /// `unit_chain`, made by its `CallUnit` at `at`. Returns true.
    #[cold]
    #[inline(never)]
    fn unit_suspend(&mut self, p: u32, gen: u32, at: u32) -> bool {
        let chain = std::mem::take(&mut self.unit_chain);
        if self.procs[p as usize].gen != gen {
            // (killed or disabled from inside: the calls are abandoned)
            for c in chain {
                self.unit_end(c.unit, c.act);
            }
            return true;
        }
        self.procs[p as usize].pc = at;
        self.unit_susp.insert(p, (gen, at, chain));
        true
    }

    /// Execute one instruction through the generic path. `pc` already points past it.
    /// Returns true if the process suspended.
    #[inline(never)]
    fn exec_gen(&mut self, p: u32, ins: &Instr, pc: &mut usize) -> bool {
        if let Some(st) = &mut self.genstats {
            let k = format!("{ins:?}");
            let k: String = match ins {
                Instr::Store { t, mode, .. } => format!("Store {:?} {:?}", std::mem::discriminant(t), mode).chars().take(60).collect(),
                Instr::Bin { op, w, .. } => format!("Bin {op:?} w{w}"),
                Instr::Red { op, w, .. } => format!("Red {op:?} w{w}"),
                Instr::Cmp { op, w, .. } => format!("Cmp {op:?} w{w}"),
                _ => k.split([' ', '{', '(']).next().unwrap_or("").to_string(),
            };
            *st.entry(k).or_default() += 1;
        }
        if let Instr::Str { op, d, a, b, c, w } = ins {
            self.exec_str(*op, *d, *a, *b, *c, *w);
            return false;
        }
        if let Instr::Heap { op, d, a, b, c, w, t, at } = ins {
            self.cur_proc = p;
            self.exec_heap(*op, *d, *a, *b, *c, *w, *t, *at);
            return false;
        }
        if let Instr::Assoc { op, d, a, b, c, w, key, x } = ins {
            self.exec_assoc(*op, *d, *a, *b, *c, *w, *key, *x);
            return false;
        }
        if let Instr::Obj { op, d, a, b, off, w } = ins {
            self.cur_proc = p;
            self.exec_obj(*op, *d, *a, *b, *off, *w);
            return false;
        }
        if let Instr::Ev { op, d, a } = ins {
            self.exec_ev(p, *op, *d, *a);
            return false;
        }
        match ins {
            Instr::SaveUnit { unit } => return self.save_unit(*unit),
            Instr::Reset { d, s, n } => {
                self.mem.copy_within(*s as usize..(*s + *n) as usize, *d as usize);
                return false;
            }
            Instr::CallUnit { unit, dsts } => return self.call_unit(p, *unit, dsts, *pc),
            // (only inside `call_unit`)
            Instr::RetUnit { .. } => return false,
            _ => {}
        }
        if let Instr::Assert(op) = ins {
            return self.exec_assert(p, *op, *pc);
        }
        if let Instr::Proc { op, d, a } = ins {
            return self.exec_proc(p, *op, *d, *a, *pc);
        }
        {
            let m = &mut self.mem;
            match ins {
                Instr::Copy { d, s, w } => ops::copy(m, *d as usize, *s as usize, *w),
                Instr::Resize { d, s, sw, dw, sign } => ops::resize(m, *d as usize, *s as usize, *sw, *dw, *sign),
                Instr::Un { op, d, s, w } => ops::unop(m, *op, *d as usize, *s as usize, *w),
                Instr::Red { op, d, s, w } => ops::redop(m, *op, *d as usize, *s as usize, *w),
                Instr::Bin { op, d, a, b, w } => ops::binop(m, *op, *d as usize, *a as usize, *b as usize, *w),
                Instr::Cmp { op, d, a, b, w } => ops::cmpop(m, *op, *d as usize, *a as usize, *b as usize, *w),
                Instr::Shift { op, d, a, w, b, bw } => {
                    ops::shift(m, *op, *d as usize, *a as usize, *w, *b as usize, *bw)
                }
                Instr::Pow { d, a, b, w, bw, signed } => {
                    ops::pow(m, *d as usize, *a as usize, *b as usize, *w, *bw, *signed)
                }
                Instr::Mux { d, c, cw, t, f, w } => {
                    ops::mux(m, *d as usize, *c as usize, *cw, *t as usize, *f as usize, *w)
                }
                Instr::Concat { d, w, parts } => ops::concat(m, *d as usize, *w, parts),
                Instr::Insert { d, dw, s, sw, off } => ops::insert(m, *d as usize, *dw, *s as usize, *sw, *off),
                Instr::Slice { d, s, sw, lsb, w } => ops::extract(m, *d as usize, *s as usize, *sw, *lsb as i64, *w),
                Instr::DynSlice { d, s, sw, ix, w } => match self.index(ix) {
                    Some(off) => ops::extract(&mut self.mem, *d as usize, *s as usize, *sw, off, *w),
                    None => ops::set_x(&mut self.mem, *d as usize, *w),
                },
                Instr::ArrRead { d, sig, ix } => {
                    let r = self.sigs[*sig as usize];
                    match self.index(ix) {
                        Some(e) if e >= 0 && e < r.depth as i64 => {
                            let n = 2 * nw(r.width);
                            let src = r.slot as usize + e as usize * n;
                            self.mem.copy_within(src..src + n, *d as usize);
                        }
                        // a real array reads 0.0 out of range (bits: all zero)
                        _ if self.prog.signals[*sig as usize].real => {
                            self.mem[*d as usize] = 0;
                            self.mem[*d as usize + 1] = 0;
                        }
                        _ => ops::set_x(&mut self.mem, *d as usize, r.width),
                    }
                }
                Instr::Store { t, s, mode } => {
                    // fast path: blocking whole-signal store of a ≤64-bit value
                    if let (Target::Whole { sig }, StoreMode::Blocking) = (t, mode) {
                        let r = self.sigs[*sig as usize];
                        // (forced signals go through `store`, which applies the force mask)
                        if r.width <= 64 && (self.force_mask.is_empty() || !self.force_mask.contains_key(sig)) {
                            let (s, d) = (*s as usize, r.slot as usize);
                            let (a, b) = (self.mem[s], self.mem[s + 1]);
                            if self.mem[d] != a || self.mem[d + 1] != b {
                                let old = ((self.mem[d] & 1) | ((self.mem[d + 1] & 1) << 1)) as u8;
                                self.mem[d] = a;
                                self.mem[d + 1] = b;
                                self.notify(*sig, old);
                            }
                            return false;
                        }
                    }
                    self.store(t, *s, *mode);
                }
                Instr::Jmp { to } => *pc = *to as usize,
                Instr::Jz { c, w, to } => {
                    if ops::truth(m, *c as usize, *w) != Some(true) {
                        *pc = *to as usize;
                    }
                }
                Instr::Delay { s } => {
                    let d = ops::read_u64(m, *s as usize, 64).unwrap_or(0);
                    self.delay(p, d);
                    self.procs[p as usize].pc = *pc as u32;
                    return true;
                }
                Instr::Wait { ctl } => {
                    let pr = &mut self.procs[p as usize];
                    pr.wait = *ctl;
                    pr.pc = *pc as u32;
                    pr.wseq = self.hot.wseq;
                    self.hot.wseq += 1;
                    return true;
                }
                Instr::Halt => {
                    let pr = &mut self.procs[p as usize];
                    pr.pc = (*pc - 1) as u32;
                    pr.wait = NONE;
                    self.proc_done(p);
                    return true;
                }
                Instr::Fork { children, join } => {
                    if self.fork(p, children, *join) {
                        let pr = &mut self.procs[p as usize];
                        pr.pc = *pc as u32;
                        pr.wait = NONE;
                        return true;
                    }
                }
                Instr::Evict { defs } => {
                    for &d in defs.iter() {
                        let r = self.resident[d as usize];
                        if r != FRAME_OFF && r != FRAME_FREE {
                            let v = self.frame_words(d);
                            self.saved_frames.insert(r, v);
                            self.resident[d as usize] = FRAME_FREE;
                        }
                    }
                }
                Instr::WaitFork => {
                    // the branches still running count down `joining` as they end (proc_done)
                    let running = (0..self.nprocs)
                        .chain(self.inst_base..self.procs.len() as u32)
                        .filter(|&c| {
                            let ch = &self.procs[c as usize];
                            ch.parent == p && ch.class == ProcClass::Spawned && !ch.done
                        })
                        .count() as u32;
                    if running > 0 {
                        let pr = &mut self.procs[p as usize];
                        pr.joining = running;
                        pr.join_fork = NONE;
                        pr.pc = *pc as u32;
                        pr.wait = NONE;
                        return true;
                    }
                }
                Instr::Udp { table, ins, prev, q } => {
                    let code = |m: &[u64], s: u32| -> u8 {
                        let s = s as usize;
                        match (m[s] & 1, m[s + 1] & 1) {
                            (0, 0) => UDP_0,
                            (1, 0) => UDP_1,
                            _ => UDP_X,
                        }
                    };
                    let cur: Vec<u8> = ins.iter().map(|&s| code(m, s)).collect();
                    let old: Vec<u8> = prev.iter().map(|&s| code(m, s)).collect();
                    let qv = code(m, *q);
                    let r = udp_eval(&self.prog.udps[*table as usize], &cur, &old, qv);
                    let (a, b) = match r {
                        UDP_0 => (0, 0),
                        UDP_1 => (1, 0),
                        _ => (1, 1),
                    };
                    let m = &mut self.mem;
                    m[*q as usize] = a;
                    m[*q as usize + 1] = b;
                    for (k, &s) in prev.iter().enumerate() {
                        let (a, b) = match cur[k] {
                            UDP_0 => (0, 0),
                            UDP_1 => (1, 0),
                            _ => (1, 1),
                        };
                        m[s as usize] = a;
                        m[s as usize + 1] = b;
                    }
                }
                Instr::Unforce { t } => {
                    if let Some((sig, res, _)) = self.resolve(t) {
                        if let Some((lsb, w)) = self.res_bits(sig, res) {
                            self.unforce(sig, lsb, w);
                        }
                    }
                }
                Instr::ResolveStr { d, w, drv } => ops::resolve_strength(m, *d as usize, *w, drv),
                Instr::Touch { sig, old } => {
                    let r = self.sigs[*sig as usize];
                    let cur = if r.depth == 0 { lsb_code(&self.mem, r.slot, r.width) } else { 0 };
                    self.notify(*sig, old.unwrap_or(cur));
                }
                Instr::Kick { sig } => self.kick(*sig),
                Instr::SaveFrame { ranges } => {
                    // a runaway recursion stops the simulation instead of exhausting memory
                    let depth = self.frames.get(&p).map_or(0, |v| v.len());
                    let words: usize = ranges.iter().map(|r| r.1 as usize).sum();
                    if depth >= 100_000 || (depth + 1) * words > 64 << 20 {
                        let _ = writeln!(self.out, "ERROR: recursion too deep ({depth} calls) in {}", self.prog.procs[p as usize].name);
                        self.finished = true;
                        self.flush();
                        return true;
                    }
                    let saved: Vec<(u32, Vec<u64>)> =
                        ranges.iter().map(|&(lo, n)| (lo, self.mem[lo as usize..(lo + n) as usize].to_vec())).collect();
                    self.frames.entry(p).or_default().push(Frame { saved, ret: 0, dsts: Box::new([]) });
                }
                Instr::Stash { pairs } => {
                    let saved: Vec<(u32, Vec<u64>)> =
                        pairs.iter().map(|&(d, _, n)| (d, self.mem[d as usize..(d + n) as usize].to_vec())).collect();
                    for &(d, s, n) in pairs.iter() {
                        self.mem.copy_within(s as usize..(s + n) as usize, d as usize);
                    }
                    self.frames.entry(p).or_default().push(Frame { saved, ret: 0, dsts: Box::new([]) });
                }
                Instr::Unstash => {
                    if let Some(f) = self.frames.get_mut(&p).and_then(|v| v.pop()) {
                        for (lo, v) in &f.saved {
                            self.mem[*lo as usize..*lo as usize + v.len()].copy_from_slice(v);
                        }
                    }
                }
                Instr::Bind { dst, src, n, share } => {
                    self.pending_bind = Some(if *share {
                        Bind { dst: *dst, n: *n, home: p, gen: self.procs[p as usize].gen, src: *src }
                    } else {
                        let k = self.snaps.len() as u32;
                        self.snaps.push(self.mem[*src as usize..(*src + *n) as usize].to_vec());
                        self.snap_refs.push(0);
                        Bind { dst: *dst, n: *n, home: NONE, gen: 0, src: k }
                    });
                }
                Instr::CallSub { entry, dsts } => {
                    if let Some(f) = self.frames.get_mut(&p).and_then(|v| v.last_mut()) {
                        f.ret = *pc as u32;
                        f.dsts = dsts.clone();
                    }
                    *pc = *entry as usize;
                }
                Instr::RetSub { srcs } => {
                    let Some(f) = self.frames.get_mut(&p).and_then(|v| v.pop()) else {
                        return true;
                    };
                    let vals: Vec<Vec<u64>> =
                        srcs.iter().map(|&(s, n)| self.mem[s as usize..(s + n) as usize].to_vec()).collect();
                    for (lo, v) in &f.saved {
                        self.mem[*lo as usize..*lo as usize + v.len()].copy_from_slice(v);
                    }
                    for (d, v) in f.dsts.iter().zip(&vals) {
                        self.mem[*d as usize..*d as usize + v.len()].copy_from_slice(v);
                    }
                    *pc = f.ret as usize;
                }
                Instr::Disable { target } => {
                    let (np, stopped) = self.disable(p, *target, *pc);
                    if stopped {
                        return true;
                    }
                    if let Some(np) = np {
                        *pc = np;
                    }
                }
                Instr::SysF { f, d } => {
                    let d = *d as usize;
                    match f {
                        SysFn::Time(e) => {
                            let div = 10u64.pow(*e as u32);
                            m[d] = (self.time + div / 2) / div;
                            m[d + 1] = 0;
                        }
                        SysFn::RealTime(e) => {
                            let v = self.time as f64 / ops::pow10(*e);
                            ops::wr_real(m, d, v);
                        }
                        SysFn::Random => {
                            let v = rtl_dist_uniform(&mut self.seed, i32::MIN, i32::MAX);
                            self.mem[d] = v as u32 as u64;
                            self.mem[d + 1] = 0;
                        }
                        SysFn::Urandom => {
                            let v = urandom(&mut self.rngs[p as usize], 0, u32::MAX);
                            self.mem[d] = v as u64;
                            self.mem[d + 1] = 0;
                        }
                        SysFn::UrandomRange(a, b) => {
                            let (a, b) = (self.mem[*a as usize] as u32, self.mem[*b as usize] as u32);
                            let v = urandom(&mut self.rngs[p as usize], a.min(b), a.max(b));
                            self.mem[d] = v as u64;
                            self.mem[d + 1] = 0;
                        }
                        SysFn::RandRange { lo, hi, w, signed, obj } => {
                            let n = nw(*w);
                            let oi = self.rand_obj(*obj);
                            let r64 = |me: &mut Self| me.rand64(oi, p);
                            if *w > 64 {
                                for k in 0..n {
                                    let full = if k == n - 1 { ops::mask(*w - 64 * k as u32) } else { !0 };
                                    self.mem[d + k] = r64(self) & full;
                                    self.mem[d + n + k] = 0;
                                }
                            } else {
                                // (bounds with x bits: no bound)
                                let known = |me: &Self, s: u32| me.mem[s as usize + 1] == 0;
                                let (a, b) = (self.mem[*lo as usize], self.mem[*hi as usize]);
                                let v = if !known(self, *lo) || !known(self, *hi) {
                                    r64(self)
                                } else if *signed {
                                    let (a, b) = (a as i64, b as i64);
                                    if a >= b {
                                        a as u64
                                    } else {
                                        let span = (b as i128 - a as i128 + 1) as u128;
                                        (a as i128 + (r64(self) as u128 % span) as i128) as u64
                                    }
                                } else if a >= b {
                                    a
                                } else {
                                    let span = (b - a) as u128 + 1;
                                    a + (r64(self) as u128 % span) as u64
                                };
                                self.mem[d] = v & ops::mask(*w);
                                self.mem[d + 1] = 0;
                            }
                        }
                        SysFn::RandcPick { lo, hi, w, signed, obj, key } => {
                            let oi = self.rand_obj(*obj);
                            let m = ops::mask(*w);
                            // the bounds as values of the variable (x bits: its whole range)
                            let known = |me: &Self, s: u32| me.mem[s as usize + 1] == 0;
                            let (min, max) = if *signed { (-(1i128 << (*w - 1)), (1i128 << (*w - 1)) - 1) } else { (0, m as i128) };
                            let (a, b) = if !known(self, *lo) || !known(self, *hi) {
                                (min, max)
                            } else if *signed {
                                (self.mem[*lo as usize] as i64 as i128, self.mem[*hi as usize] as i64 as i128)
                            } else {
                                (self.mem[*lo as usize] as i128, self.mem[*hi as usize] as i128)
                            };
                            let (a, b) = (a.max(min), b.min(max));
                            let v = if a >= b {
                                a
                            } else {
                                let span = (b - a + 1) as u128;
                                let draw = |me: &mut Self| a + (me.rand64(oi, p) as u128 % span) as i128;
                                let used = |me: &Self, x: i128| me.randc_set(oi, *key).is_some_and(|u| u.contains(&((x as u64) & m)));
                                // a few draws, then the values left
                                let mut v = None;
                                for _ in 0..32 {
                                    let x = draw(self);
                                    if !used(self, x) {
                                        v = Some(x);
                                        break;
                                    }
                                }
                                match v {
                                    Some(x) => x,
                                    None if span <= 1 << 20 => {
                                        let free: Vec<i128> = (a..=b).filter(|&x| !used(self, x)).collect();
                                        if free.is_empty() {
                                            // all given: a new cycle for these values
                                            self.randc_set_mut(oi, *key).retain(|&x| {
                                                let x = if *signed { (((x << (64 - *w)) as i64) >> (64 - *w)) as i128 } else { x as i128 };
                                                x < a || x > b
                                            });
                                            draw(self)
                                        } else {
                                            let k = (self.rand64(oi, p) % free.len() as u64) as usize;
                                            free[k]
                                        }
                                    }
                                    None => draw(self),
                                }
                            };
                            self.mem[d] = (v as u64) & m;
                            self.mem[d + 1] = 0;
                        }
                        SysFn::RandcFree { v, w, obj, key } => {
                            let oi = self.rand_obj(*obj);
                            let x = self.mem[*v as usize] & ops::mask(*w);
                            self.mem[d] = !self.randc_set(oi, *key).is_some_and(|u| u.contains(&x)) as u64;
                            self.mem[d + 1] = 0;
                        }
                        SysFn::RandcMark { v, w, obj, key } => {
                            let oi = self.rand_obj(*obj);
                            let x = self.mem[*v as usize] & ops::mask(*w);
                            let u = self.randc_set_mut(oi, *key);
                            if !u.insert(x) {
                                u.clear();
                                u.insert(x);
                            }
                            self.mem[d] = 0;
                            self.mem[d + 1] = 0;
                        }
                        SysFn::Dist { kind, seed: sig, a, b } => {
                            let r = self.sigs[*sig as usize];
                            let mut seed = self.mem[r.slot as usize] as u32 as i32;
                            let arg = |me: &Self, s: u32| if s == NONE { 0 } else { me.mem[s as usize] as u32 as i32 };
                            let (a, b) = (arg(self, *a), arg(self, *b));
                            let (v, warn) = dist(*kind, &mut seed, a, b);
                            if let Some(w) = warn {
                                eprintln!("WARNING: {w}");
                            }
                            self.mem[d] = v as u32 as u64;
                            self.mem[d + 1] = 0;
                            let tmp = [seed as u32 as u64 & ops::mask(r.width.min(64)), 0];
                            self.apply(*sig, Res::Whole, &tmp[..2.min(2 * nw(r.width))], r.width.min(64));
                        }
                        SysFn::RandomSeed(sig) | SysFn::UrandomSeed(sig) => {
                            let r = self.sigs[*sig as usize];
                            let mut seed = self.mem[r.slot as usize] as u32 as i32;
                            let v = if matches!(f, SysFn::RandomSeed(_)) {
                                rtl_dist_uniform(&mut seed, i32::MIN, i32::MAX) as u32
                            } else {
                                urandom(&mut seed, 0, u32::MAX)
                            };
                            self.mem[d] = v as u64;
                            self.mem[d + 1] = 0;
                            let tmp = [seed as u32 as u64 & ops::mask(r.width.min(64)), 0];
                            self.apply(*sig, Res::Whole, &tmp[..2.min(2 * nw(r.width))], r.width.min(64));
                        }
                    }
                }
                Instr::Clog2 { d, s, w } => ops::clog2(m, *d as usize, *s as usize, *w),
                Instr::Ones { d, s, w, mode } => ops::ones(m, *d as usize, *s as usize, *w, *mode),
                Instr::CountBits { d, s, w, ctl } => ops::count_bits(m, *d as usize, *s as usize, *w, ctl),
                Instr::IToR { .. }
                | Instr::RToI { .. }
                | Instr::RBin { .. }
                | Instr::RNeg { .. }
                | Instr::RCmp { .. }
                | Instr::RToTicks { .. } => {
                    ops::exec_real(ins, m);
                }
                Instr::Str { .. }
                | Instr::Heap { .. }
                | Instr::Assoc { .. }
                | Instr::Obj { .. }
                | Instr::Ev { .. }
                | Instr::Assert(_)
                | Instr::Proc { .. }
                | Instr::SaveUnit { .. }
                | Instr::Reset { .. }
                | Instr::CallUnit { .. }
                | Instr::RetUnit { .. } => unreachable!("handled before"),
                Instr::Sys(task) => {
                    if self.systask(p, task, *pc) {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Returns true if the process must stop executing.
    fn systask(&mut self, p: u32, task: &SysTask, pc: usize) -> bool {
        match task {
            SysTask::Display { nl, args, scope, fd, texp, radix } => {
                let args = self.str_args(args);
                let mut s = fmt::format_args(&args, &self.mem, scope, *radix, *texp);
                if *nl {
                    s.push(b'\n');
                }
                match fd {
                    None => {
                        let _ = self.out.write_all(&s);
                    }
                    Some((slot, w)) => {
                        let v = ops::read_u64(&self.mem, *slot as usize, *w).unwrap_or(0) as u32;
                        if v & 0x8000_0000 == 0 {
                            // multichannel descriptor (IEEE 1800 21.3.1): bit 0 = stdout, the
                            // other bits are files opened without a mode
                            if v & 1 != 0 {
                                let _ = self.out.write_all(&s);
                            }
                            for k in 1..31 {
                                if v & (1 << k) != 0 {
                                    if let Some(FileH::W(f)) = self.files.get_mut(&(1 << k)) {
                                        let _ = f.write_all(&s);
                                    }
                                }
                            }
                        } else if v == 0x8000_0001 {
                            let _ = self.out.write_all(&s);
                        } else if v == 0x8000_0002 {
                            let _ = self.out.flush();
                            let _ = std::io::stderr().write_all(&s);
                        } else if let Some(FileH::W(f)) = self.files.get_mut(&v) {
                            let _ = f.write_all(&s);
                        }
                    }
                }
            }
            SysTask::Monitor { proc } => {
                self.monitor = *proc;
                let pr = &mut self.procs[*proc as usize];
                if !pr.started {
                    pr.started = true;
                    self.postponed.push(*proc);
                }
            }
            SysTask::MonitorPrint { proc, args, scope, texp, radix } => {
                if self.monitor == *proc && self.monitor_on {
                    let args = self.str_args(args);
                    let mut s = fmt::format_args(&args, &self.mem, scope, *radix, *texp);
                    s.push(b'\n');
                    let _ = self.out.write_all(&s);
                }
            }
            SysTask::MonitorOn(on) => {
                // turning it on prints the current values (at the end of the time step), even
                // without a change (IEEE 1800 21.2.3)
                if *on && !self.monitor_on && self.monitor != NONE {
                    let m = self.monitor;
                    let pr = &mut self.procs[m as usize];
                    if pr.wait != NONE {
                        pr.wait = NONE;
                        self.postponed.push(m);
                    }
                }
                self.monitor_on = *on;
            }
            SysTask::TimeFormat(f) => fmt::set_time_format(f.clone()),
            SysTask::Flush => self.flush(),
            SysTask::Strobe { proc } => {
                self.procs[*proc as usize].pc = 0;
                self.postponed.push(*proc);
            }
            SysTask::Finish { loc, stop, fatal } => {
                self.fatal |= *fatal;
                if !loc.is_empty() {
                    let unit = match self.prog.precision.rem_euclid(3) {
                        0 => "1",
                        1 => "10",
                        _ => "100",
                    };
                    let base = match self.prog.precision.div_euclid(3) {
                        0 => "s",
                        -1 => "ms",
                        -2 => "us",
                        -3 => "ns",
                        -4 => "ps",
                        _ => "fs",
                    };
                    let what = if *stop { "$stop" } else { "$finish" };
                    let _ = writeln!(self.out, "{loc}: {what} called at {} ({unit}{base})", self.time);
                }
                self.finished = true;
                self.procs[p as usize].pc = pc as u32;
                self.flush();
                return true;
            }
            SysTask::DumpFile(f) => self.vcd_path = f.clone(),
            SysTask::DumpVars => {
                // (a trace started from the command line takes precedence)
                if self.vcd.is_none() {
                    let path = self.vcd_path.clone();
                    if self.trace_start(&path, &|_| true).is_ok() {
                        let _ = writeln!(self.out, "VCD info: dumpfile {path} opened for output.");
                        for p in &self.prog.packages {
                            let _ = writeln!(self.out, "VCD warning: $dumpvars: Package ({p}::) is not dumpable with VCD.");
                        }
                    }
                }
            }
            SysTask::DumpAll => {
                if let (Some(v), true) = (self.vcd.as_mut(), self.dumping) {
                    v.time(self.time);
                    v.begin_block("$dumpall");
                    v.reset_values();
                    for (i, r) in self.sigs.iter().enumerate() {
                        if r.depth == 0 {
                            v.write_value(i as u32, &self.mem, r.slot, r.width);
                        }
                    }
                    v.end_dumpvars();
                }
            }
            SysTask::DumpFlush => {
                if let Some(v) = self.vcd.as_mut() {
                    v.flush();
                }
            }
            SysTask::DumpOn(on) => {
                if self.vcd.is_some() && self.dumping != *on {
                    if *on {
                        // $dumpon: all current values (IEEE 1800 21.7.1.3)
                        let v = self.vcd.as_mut().unwrap();
                        v.time(self.time);
                        v.begin_block("$dumpon");
                        v.reset_values();
                        for (i, r) in self.sigs.iter().enumerate() {
                            if r.depth == 0 {
                                v.write_value(i as u32, &self.mem, r.slot, r.width);
                            }
                        }
                        v.end_dumpvars();
                    } else {
                        // $dumpoff: earlier changes of this time step, then x for everything
                        if !self.dirty.is_empty() {
                            self.dump_dirty();
                        }
                        let widths: Vec<u32> = self.sigs.iter().map(|r| r.width).collect();
                        let v = self.vcd.as_mut().unwrap();
                        v.time(self.time);
                        v.dump_off(&widths);
                    }
                }
                if self.vcd.is_some() {
                    self.dumping = *on;
                    self.track = *on || self.history.is_some();
                }
            }
            SysTask::ReadMem { hex, file, sig, start, end, loc } => {
                let start = start.and_then(|(s, w)| ops::read_u64(&self.mem, s as usize, w));
                let end = end.and_then(|(s, w)| ops::read_u64(&self.mem, s as usize, w));
                let file = self.file_name(file);
                self.readmem(*hex, &file, *sig, start, end, loc);
            }
            SysTask::WriteMem { hex, file, sig, start, end } => {
                let start = start.and_then(|(s, w)| ops::read_u64(&self.mem, s as usize, w));
                let end = end.and_then(|(s, w)| ops::read_u64(&self.mem, s as usize, w));
                let file = self.file_name(file);
                self.writemem(*hex, &file, *sig, start, end);
            }
            SysTask::TestPlusargs { d, prefix } => {
                let prefix = self.file_name(prefix);
                let found = self.plusargs.iter().any(|a| a.starts_with(prefix.as_str()));
                self.mem[*d as usize] = found as u64;
                self.mem[*d as usize + 1] = 0;
            }
            SysTask::ValuePlusargs { d, fmt, val, w, real } => {
                // the text before the first `%` is the prefix, the letter after it the conversion
                let f = self.file_name(fmt);
                let found = f.find('%').and_then(|pct| {
                    let prefix = &f[..pct];
                    let conv = f[pct + 1..].chars().find(|c| c.is_ascii_alphabetic()).unwrap_or('d').to_ascii_lowercase();
                    let a = self.plusargs.iter().find(|a| a.starts_with(prefix))?;
                    Some((conv, a[prefix.len()..].to_string()))
                });
                let (d, val) = (*d as usize, *val as usize);
                self.mem[d] = found.is_some() as u64;
                self.mem[d + 1] = 0;
                if let Some((conv, a)) = found {
                    if *w == 0 {
                        let h = self.intern(a.as_bytes());
                        self.mem[val] = h;
                        self.mem[val + 1] = 0;
                    } else {
                        plusarg_value(&mut self.mem, val, *w, *real, conv, &a);
                    }
                }
            }
            SysTask::SFormat { d, w, args, scope, texp, radix, nul_warn } => {
                let args = self.str_args(args);
                let s = fmt::format_args(&args, &self.mem, scope, *radix, *texp);
                if !nul_warn.is_empty() && s.contains(&0) {
                    let _ = writeln!(self.out, "WARNING: {nul_warn} returned a value with an embedded NULL (see %u/%z).");
                }
                if *w == 0 {
                    // into a string
                    let h = self.intern(&s);
                    self.mem[*d as usize] = h;
                    self.mem[*d as usize + 1] = 0;
                } else {
                    string_to_bits(&mut self.mem, *d as usize, *w, &s);
                }
            }
            SysTask::FOpen { d, dw, file, mode } => {
                let file = self.file_name(file);
                let opened = if mode.starts_with('r') {
                    std::fs::read(&file).map(|data| FileH::R { data, pos: 0, eof: false })
                } else {
                    let mut o = std::fs::OpenOptions::new();
                    if mode.starts_with('a') {
                        o.append(true).create(true);
                    } else {
                        o.write(true).create(true).truncate(true);
                    }
                    o.open(&file).map(|f| FileH::W(BufWriter::new(f)))
                };
                self.file_err = opened.as_ref().err().map_or(0, |e| e.raw_os_error().unwrap_or(-1));
                let opened = opened.ok();
                let fd = match opened {
                    // multichannel: the lowest free channel bit (1..30), 0 when all are used
                    Some(h) if mode.is_empty() => match (1..31).map(|k| 1u32 << k).find(|b| !self.files.contains_key(b)) {
                        Some(b) => {
                            self.files.insert(b, h);
                            b
                        }
                        None => 0,
                    },
                    Some(h) => {
                        let fd = 0x8000_0000 | self.next_fd;
                        self.next_fd += 1;
                        self.files.insert(fd, h);
                        fd
                    }
                    None => 0,
                };
                let tmp = [fd as u64 & ops::mask(*dw), 0];
                let d = *d as usize;
                self.mem[d] = tmp[0];
                self.mem[d + 1] = 0;
            }
            SysTask::FClose { s, loc } => {
                let v = self.mem[*s as usize] as u32;
                if v == 1 {
                    let _ = writeln!(self.out, "WARNING: {loc}: could not close MCD STDOUT (0x1) in $fclose().");
                }
                // a multichannel descriptor closes every channel in it
                let fds: Vec<u32> = if v & 0x8000_0000 == 0 { (1..31).map(|k| 1u32 << k).filter(|b| v & b != 0).collect() } else { vec![v] };
                for fd in fds {
                    if let Some(FileH::W(mut f)) = self.files.remove(&fd) {
                        let _ = f.flush();
                    }
                }
            }
            SysTask::StochQ { op, ins, outs, texp } => self.stoch_q(*op, ins, outs, *texp),
            SysTask::FileRead { kind, d, src, scope, loc } => {
                let r = self.file_read(kind, *src, scope, loc);
                let d = *d as usize;
                self.mem[d] = r as u32 as u64;
                self.mem[d + 1] = 0;
            }
        }
        false
    }

    /// $fgetc & co.: the 32-bit result (-1 for EOF or errors).
    fn file_read(&mut self, kind: &FileRead, src: (u32, u32), scope: &str, loc: &str) -> i32 {
        let rd = |m: &[u64], s: u32| m[s as usize] as u32;
        // the format of $fscanf / $sscanf (-1 when it has x or z bits)
        let fmt_text = match kind {
            FileRead::Scan { fmt: FileName::Val { s, w }, .. } if (0..nw(*w)).any(|k| self.mem[*s as usize + nw(*w) + k] != 0) => return -1,
            FileRead::Scan { fmt, .. } => self.file_name(fmt),
            _ => String::new(),
        };
        let fmt = fmt_text.as_str();
        if let FileRead::Error { val, w } = kind {
            // (the error stays: $ferror is no file operation)
            let code = self.file_err;
            let text = if code == 0 {
                String::new()
            } else {
                let t = std::io::Error::from_raw_os_error(code).to_string();
                t.find(" (os error").map_or(t.clone(), |k| t[..k].to_string())
            };
            if *w == 0 {
                let h = self.intern(text.as_bytes());
                self.mem[*val as usize] = h;
                self.mem[*val as usize + 1] = 0;
            } else {
                string_to_bits(&mut self.mem, *val as usize, *w, text.as_bytes());
            }
            return code;
        }
        if let FileRead::Scan { string: true, outs, .. } = kind {
            let s = fmt::value_bytes(&self.mem, src.0 as usize, src.1);
            let mut pos = 0;
            let mut eof = false;
            let mut strs = Vec::new();
            let r = scan(&mut self.mem, &s, &mut pos, &mut eof, fmt, outs, &mut strs, scope, &mut self.out, &format!("{loc}: $sscanf()"));
            for (d, t) in strs {
                self.put_str(d, &t);
            }
            return r;
        }
        let fd = rd(&self.mem, src.0);
        if let Some(FileH::W(f)) = self.files.get_mut(&fd) {
            use std::io::{Seek, SeekFrom};
            // positioning in a file opened for writing
            let r = match kind {
                FileRead::Tell => return f.stream_position().map_or(-1, |p| p as i32),
                FileRead::Rewind => f.rewind(),
                FileRead::Seek { off, op } => {
                    let off = self.mem[*off as usize] as u32 as i32 as i64;
                    match self.mem[*op as usize] {
                        0 if off >= 0 => f.seek(SeekFrom::Start(off as u64)).map(|_| ()),
                        1 => f.seek(SeekFrom::Current(off)).map(|_| ()),
                        2 => f.seek(SeekFrom::End(off)).map(|_| ()),
                        _ => return -1,
                    }
                }
                _ => return -1,
            };
            return if r.is_ok() { 0 } else { -1 };
        }
        if let FileRead::FreadMem { sig, start, count } = kind {
            return self.fread_mem(fd, *sig, *start, *count, loc);
        }
        let Some(FileH::R { data, pos, eof }) = self.files.get_mut(&fd) else {
            self.file_err = 9; // EBADF
            return if matches!(kind, FileRead::Fread { .. }) { 0 } else { -1 };
        };
        self.file_err = 0;
        match kind {
            FileRead::Getc => match data.get(*pos) {
                Some(&c) => {
                    *pos += 1;
                    c as i32
                }
                None => {
                    *eof = true;
                    -1
                }
            },
            FileRead::Ungetc { c } => {
                let c = self.mem[*c as usize];
                if c > 255 {
                    return -1;
                }
                if *pos > 0 {
                    *pos -= 1;
                    data[*pos] = c as u8;
                } else {
                    data.insert(0, c as u8);
                }
                *eof = false;
                0
            }
            FileRead::Gets { val, w } => {
                let max = (*w / 8) as usize;
                let start = *pos;
                while *pos < data.len() && *pos - start < max {
                    *pos += 1;
                    if data[*pos - 1] == b'\n' {
                        break;
                    }
                }
                if *pos == start {
                    *eof = true;
                    return 0;
                }
                let line = data[start..*pos].to_vec();
                string_to_bits(&mut self.mem, *val as usize, *w, &line);
                (*pos - start) as i32
            }
            FileRead::Fread { val, w } => {
                let (n, eof) = (data.len(), &mut *eof);
                let got = fread_bits(&mut self.mem, *val as usize, *w, &data[(*pos).min(n)..]);
                *pos += got;
                if got == 0 {
                    *eof = true;
                }
                got as i32
            }
            FileRead::FreadMem { .. } | FileRead::Error { .. } => unreachable!(),
            FileRead::Eof => *eof as i32,
            FileRead::Tell => *pos as i32,
            FileRead::Seek { off, op } => {
                let (off, op) = (self.mem[*off as usize] as u32 as i32 as i64, self.mem[*op as usize]);
                let base = match op {
                    0 => 0,
                    1 => *pos as i64,
                    2 => data.len() as i64,
                    _ => return -1,
                };
                let p = base + off;
                if p < 0 {
                    return -1;
                }
                *pos = p as usize;
                *eof = false;
                0
            }
            FileRead::Rewind => {
                *pos = 0;
                *eof = false;
                0
            }
            FileRead::Scan { outs, .. } => {
                let data = std::mem::take(data);
                let (mut p, mut e) = (*pos, *eof);
                let mut strs = Vec::new();
                let r = scan(&mut self.mem, &data, &mut p, &mut e, fmt, outs, &mut strs, scope, &mut self.out, &format!("{loc}: $fscanf()"));
                if let Some(FileH::R { data: d, pos, eof }) = self.files.get_mut(&fd) {
                    *d = data;
                    *pos = p;
                    *eof = e;
                }
                for (d, t) in strs {
                    self.put_str(d, &t);
                }
                r
            }
        }
    }

    /// A stochastic queue task (IEEE 1364-2005 17.6). Status: 0 done, 1 the queue is full,
    /// 2 no queue has that id, 3 the queue is empty, 4 an unknown queue type, 5 a length
    /// below 1, 6 the id is taken.
    fn stoch_q(&mut self, op: StochOp, ins: &[u32], outs: &[u32], texp: u8) {
        // (an input with x or z bits is no valid value)
        let arg = |m: &[u64], k: usize| ins.get(k).and_then(|&s| ops::read_u64(m, s as usize, 32)).map(|v| v as u32 as i32);
        let div = 10u64.pow(texp as u32);
        let now = self.time;
        let units = |t: u64| ((t + div / 2) / div) as i64;
        let id = arg(&self.mem, 0);
        let mut vals: Vec<i64> = Vec::new();
        let status = match op {
            StochOp::Init => match (id, arg(&self.mem, 1), arg(&self.mem, 2)) {
                (Some(id), _, _) if self.stoch.contains_key(&id) => 6,
                (Some(_), Some(t), _) if t != 1 && t != 2 => 4,
                (Some(_), _, Some(n)) if n < 1 => 5,
                (Some(id), Some(t), Some(n)) => {
                    self.stoch.insert(id, StochQueue { lifo: t == 2, max: n as usize, ..Default::default() });
                    0
                }
                _ => 2,
            },
            _ => match id.and_then(|id| self.stoch.get_mut(&id)) {
                None => {
                    // ($q_full's value: 0)
                    if op == StochOp::Full {
                        vals = vec![0];
                    }
                    2
                }
                Some(q) => match op {
                    StochOp::Init => unreachable!(),
                    StochOp::Add => {
                        if q.jobs.len() >= q.max {
                            1
                        } else {
                            let (job, inform) = (arg(&self.mem, 1).unwrap_or(0), arg(&self.mem, 2).unwrap_or(0));
                            if let Some(t) = q.last_add {
                                q.arrival_sum += now - t;
                                q.arrivals += 1;
                            }
                            q.last_add = Some(now);
                            q.jobs.push_back((job, inform, now));
                            q.max_seen = q.max_seen.max(q.jobs.len());
                            0
                        }
                    }
                    StochOp::Remove => {
                        let j = if q.lifo { q.jobs.pop_back() } else { q.jobs.pop_front() };
                        match j {
                            Some((job, inform, at)) => {
                                let wait = now - at;
                                q.min_wait = Some(q.min_wait.map_or(wait, |w| w.min(wait)));
                                q.wait_sum += wait;
                                q.removed += 1;
                                vals = vec![job as i64, inform as i64];
                                0
                            }
                            None => 3,
                        }
                    }
                    StochOp::Full => {
                        vals = vec![(q.jobs.len() >= q.max) as i64];
                        0
                    }
                    StochOp::Exam => {
                        let mean = |sum: u64, n: u64| sum.checked_div(n).map_or(0, units);
                        let v = match arg(&self.mem, 1) {
                            // the current length, the mean interarrival time, the maximum length
                            // reached, the shortest wait of a removed job, the longest wait of a
                            // job still queued, the mean wait of the removed jobs
                            Some(1) => Some(q.jobs.len() as i64),
                            Some(2) => Some(mean(q.arrival_sum, q.arrivals)),
                            Some(3) => Some(q.max_seen as i64),
                            Some(4) => Some(units(q.min_wait.unwrap_or(0))),
                            Some(5) => Some(q.jobs.iter().map(|j| units(now - j.2)).max().unwrap_or(0)),
                            Some(6) => Some(mean(q.wait_sum, q.removed)),
                            _ => None,
                        };
                        match v {
                            Some(v) => {
                                vals = vec![v];
                                0
                            }
                            None => {
                                let _ = writeln!(self.out, "WARNING: $q_exam: q_stat_code must be 1 to 6");
                                0
                            }
                        }
                    }
                },
            },
        };
        // (outputs without a value keep theirs: only the status is set)
        for (&s, v) in outs.iter().zip(&vals) {
            self.put_int(s, 32, *v);
        }
        if let Some(&s) = outs.last() {
            self.put_int(s, 32, status);
        }
    }

    /// $fread into the elements of an array: the number of bytes read.
    fn fread_mem(&mut self, fd: u32, sig: u32, start: Option<(u32, u32)>, count: Option<(u32, u32)>, loc: &str) -> i32 {
        let num = |m: &[u64], x: Option<(u32, u32)>| x.map(|(s, w)| ops::read_u64(m, s as usize, w).map(|v| if w < 64 && v >> (w - 1) & 1 != 0 { (v | !ops::mask(w)) as i64 } else { v as i64 }));
        let (start, count) = (num(&self.mem, start), num(&self.mem, count));
        let r = self.sigs[sig as usize];
        let lo = self.prog.signals[sig as usize].arr_lo;
        let hi = lo + r.depth as i64 - 1;
        let Some(FileH::R { .. }) = self.files.get(&fd) else {
            self.file_err = 9; // EBADF
            return 0;
        };
        self.file_err = 0;
        // an x/z start or count, or a start outside the array: nothing is read
        let first = match start {
            None => lo,
            Some(Some(s)) if (lo..=hi).contains(&s) => s,
            _ => {
                let _ = writeln!(self.out, "WARNING: {loc}: $fread start address is outside the array.");
                return 0;
            }
        };
        let mut last = match count {
            None => hi,
            Some(Some(c)) if c > 0 => first + c - 1,
            _ => return 0,
        };
        if last > hi {
            let _ = writeln!(self.out, "WARNING: {loc}: $fread count is larger than the array; it reads up to the last address.");
            last = hi;
        }
        let n = nw(r.width);
        let mut total = 0usize;
        for a in first..=last {
            let base = r.slot as usize + (a - lo) as usize * 2 * n;
            let mut v = self.mem[base..base + 2 * n].to_vec();
            let Some(FileH::R { data, pos, eof }) = self.files.get_mut(&fd) else { break };
            let got = fread_bits(&mut v, 0, r.width, &data[(*pos).min(data.len())..]);
            *pos += got;
            if got == 0 {
                *eof = true;
                break;
            }
            total += got;
            self.apply(sig, Res::Elem((a - lo) as u32), &v, r.width);
        }
        total as i32
    }

    /// The handle of a string (interned).
    fn intern(&mut self, b: &[u8]) -> u64 {
        if self.strs.is_empty() {
            self.strs.push(Rc::from(&b""[..]));
            self.str_ids.insert(Rc::from(&b""[..]), 0);
            for t in &self.prog.strings[1.min(self.prog.strings.len())..] {
                let h = self.strs.len() as u64;
                let r: Rc<[u8]> = Rc::from(&t[..]);
                self.strs.push(r.clone());
                self.str_ids.insert(r, h);
            }
        }
        if let Some(&h) = self.str_ids.get(b) {
            return h;
        }
        let h = self.strs.len() as u64;
        let r: Rc<[u8]> = Rc::from(b);
        self.strs.push(r.clone());
        self.str_ids.insert(r, h);
        h
    }

    /// The text of the string at `slot`.
    fn str_at(&mut self, slot: u32) -> Rc<[u8]> {
        if self.strs.is_empty() {
            self.intern(b"");
        }
        let h = self.mem[slot as usize];
        if self.mem[slot as usize + 1] != 0 {
            return self.strs[0].clone();
        }
        self.strs.get(h as usize).cloned().unwrap_or_else(|| self.strs[0].clone())
    }

    /// Display arguments with string values as literals, arrays as assignment patterns.
    fn str_args<'x>(&mut self, args: &'x [FmtArg]) -> std::borrow::Cow<'x, [FmtArg]> {
        if !args.iter().any(|a| matches!(a, FmtArg::SVar { .. } | FmtArg::Agg { .. } | FmtArg::ArrAgg { .. })) {
            return std::borrow::Cow::Borrowed(args);
        }
        let v = args
            .iter()
            .map(|a| match a {
                FmtArg::SVar { s } => {
                    let t = self.str_at(*s);
                    // (an empty string prints nothing, unlike the literal "")
                    if t.is_empty() { FmtArg::Empty } else { FmtArg::Lit(String::from_utf8_lossy(&t).into_owned()) }
                }
                FmtArg::Agg { s, w, t, signed } => {
                    let n = 2 * nw(*w);
                    let arr = self.harr(*s).to_vec();
                    let items: Vec<String> = arr.chunks(n).map(|e| self.pattern_elem(e, *w, *signed, t.elem)).collect();
                    FmtArg::Pattern(format!("'{{{}}}", items.join(", ")))
                }
                FmtArg::ArrAgg { sig, desc, signed, elem } => {
                    let r = self.sigs[*sig as usize];
                    let n = 2 * nw(r.width);
                    let base = r.slot as usize;
                    let mut items: Vec<String> = (0..r.depth.max(1) as usize).map(|k| self.pattern_elem(&self.mem[base + k * n..base + (k + 1) * n], r.width, *signed, *elem)).collect();
                    if *desc {
                        items.reverse();
                    }
                    FmtArg::Pattern(format!("'{{{}}}", items.join(", ")))
                }
                _ => a.clone(),
            })
            .collect();
        std::borrow::Cow::Owned(v)
    }

    /// An element of an array in an assignment pattern (`%p`): a number in decimal, a real as
    /// with %g, a string quoted.
    fn pattern_elem(&self, e: &[u64], w: u32, signed: bool, kind: ElemKind) -> String {
        match kind {
            ElemKind::Vec => {
                let n = nw(w);
                crate::fmt::fmt_dec(&crate::fmt::Val { a: &e[..n], b: &e[n..2 * n], w, signed }, false)
            }
            ElemKind::Real => crate::fmt::fmt_real(f64::from_bits(e[0]), 'g', 6),
            ElemKind::Str => {
                let h = e[0] as usize;
                let s: Vec<u8> = match self.strs.get(h) {
                    Some(s) => s.to_vec(),
                    None if self.strs.is_empty() => self.prog.strings.get(h).cloned().unwrap_or_default(),
                    None => Vec::new(),
                };
                format!("\"{}\"", String::from_utf8_lossy(&s))
            }
        }
    }

    /// d = a string handle for the text `b`.
    fn put_str(&mut self, d: u32, b: &[u8]) {
        let h = self.intern(b);
        self.mem[d as usize] = h;
        self.mem[d as usize + 1] = 0;
    }

    /// d (`w` bits) = the integer `v`, 2-state.
    fn put_int(&mut self, d: u32, w: u32, v: i64) {
        let n = nw(w);
        let d = d as usize;
        for k in 0..n {
            let word = if k == 0 { v as u64 } else if v < 0 { !0 } else { 0 };
            self.mem[d + k] = if k == n - 1 { word & ops::mask(w - 64 * k as u32) } else { word };
            self.mem[d + n + k] = 0;
        }
    }

    /// A concurrent assertion operation (`Instr::Assert`); true if the process suspends.
    fn exec_assert(&mut self, p: u32, op: AssertOp, pc: usize) -> bool {
        match op {
            AssertOp::Tick { id, leaves, n, pass, fail, start } => {
                let m = &self.mem;
                let new = start == NONE || (m[start as usize] & 1 == 1 && m[start as usize + 1] & 1 == 0);
                let words = nw(n);
                let bit = |l: u32| {
                    let (w, b) = ((l / 64) as usize, l % 64);
                    (m[leaves as usize + w] >> b) & 1 == 1 && (m[leaves as usize + words + w] >> b) & 1 == 0
                };
                let (np, nf) = self.asserts[id as usize].tick(&self.prog.asserts[id as usize], &bit, new);
                for (s, v) in [(pass, np), (fail, nf)] {
                    self.mem[s as usize] = v as u64;
                    self.mem[s as usize + 1] = 0;
                }
                false
            }
            AssertOp::Disable { id } => {
                self.asserts[id as usize].disable();
                false
            }
            AssertOp::Defer { proc, postponed } => {
                self.procs[proc as usize].pc = 0;
                if postponed {
                    if !self.postponed.contains(&proc) {
                        self.postponed.push(proc);
                    }
                } else {
                    let g = self.procs[proc as usize].gen;
                    if !self.reactive.iter().any(|r| r.0 == proc) {
                        self.reactive.push((proc, g));
                    }
                }
                false
            }
            AssertOp::Reactive => {
                let g = self.procs[p as usize].gen;
                self.reactive.push((p, g));
                self.procs[p as usize].pc = pc as u32;
                true
            }
        }
    }

    /// Sampled values for the next time step (`Program::samples`).
    fn sample(&mut self) {
        for &(from, to, n, sig) in &self.prog.samples {
            let (from, to, n) = (from as usize, to as usize, n as usize);
            if self.mem[from..from + n] == self.mem[to..to + n] {
                continue;
            }
            let r = self.sigs[sig as usize];
            if r.depth > 0 && self.has_elem[sig as usize] {
                // (an element read on its own has a signal of its own: that one wakes)
                let ew = n / r.depth as usize;
                let mut whole = false;
                for e in 0..r.depth as usize {
                    let (a, b) = (from + e * ew, to + e * ew);
                    if self.mem[a..a + ew] != self.mem[b..b + ew] {
                        match self.elem_sig.get(&(sig, e as u32)) {
                            Some(&v) => self.sample_changed.push((v, 0)),
                            None => whole = true,
                        }
                    }
                }
                if whole {
                    self.sample_changed.push((sig, 0));
                }
            } else {
                let old = if r.depth == 0 { lsb_code(&self.mem, r.slot, r.width) } else { 0 };
                self.sample_changed.push((sig, old));
            }
            self.mem.copy_within(from..from + n, to);
        }
    }

    /// A class object operation (`Instr::Obj`).
    fn exec_obj(&mut self, op: ObjOp, d: u32, a: u32, b: u32, off: u32, w: u32) {
        // an array element: the element's bits (an invalid index reads x, writes nothing)
        match op {
            ObjOp::GetAt(n) => {
                match ops::read_index(&self.mem, b as usize, 32, true) {
                    Some(i) if (0..n as i64).contains(&i) => self.exec_obj(ObjOp::Get, d, a, NONE, off + i as u32 * w, w),
                    _ => {
                        let n = nw(w);
                        for k in 0..n {
                            let full = if k == n - 1 { ops::mask(w - 64 * k as u32) } else { !0 };
                            self.mem[d as usize + k] = full;
                            self.mem[d as usize + n + k] = full;
                        }
                    }
                }
                return;
            }
            ObjOp::SetAt(n) => {
                if let Some(i) = ops::read_index(&self.mem, d as usize, 32, true).filter(|i| (0..n as i64).contains(i)) {
                    self.exec_obj(ObjOp::Set, NONE, a, b, off + i as u32 * w, w);
                }
                return;
            }
            _ => {}
        }
        let (d, a, b) = (d as usize, a as usize, b as usize);
        // the object of the handle at slot a
        let obj = |s: &Self| -> Option<usize> {
            let h = s.mem[a];
            (h != 0 && s.mem[a + 1] == 0).then(|| h as usize - 1).filter(|&i| s.heap.get(i).is_some_and(|o| o.is_some()))
        };
        match op {
            ObjOp::New => {
                // (seeded from the generator of the process that makes it, 18.14.1)
                let rng = urandom(&mut self.rngs[self.cur_proc as usize], 0, u32::MAX) as i32;
                let c = &self.prog.classes[w as usize];
                let mut o = HObj { data: c.init.clone(), class: w, rng, ..Default::default() };
                // (each event property refers to an event of its own)
                for k in 0..c.events.len() {
                    let off = self.prog.classes[w as usize].events[k];
                    self.events.push(EvObj::default());
                    ops::set_bits(&mut o.data, 0, off, 64, self.events.len() as u64);
                }
                let h = self.alloc_obj(o);
                self.mem[d] = h;
                self.mem[d + 1] = 0;
            }
            ObjOp::Srandom => {
                let v = self.mem[b] as u32 as i32;
                if let Some(i) = obj(self) {
                    self.heap[i].as_mut().unwrap().rng = v;
                }
            }
            ObjOp::GetRandstate => {
                let s = obj(self).map(|i| format!("{}", self.heap[i].as_ref().unwrap().rng as u32)).unwrap_or_default();
                self.put_str(d as u32, s.as_bytes());
            }
            ObjOp::SetRandstate => {
                let s = self.str_at(b as u32);
                match (obj(self), std::str::from_utf8(&s).ok().and_then(|t| t.trim().parse::<u32>().ok())) {
                    (Some(i), Some(v)) => self.heap[i].as_mut().unwrap().rng = v as i32,
                    (Some(_), None) => {
                        let _ = writeln!(self.out, "WARNING: set_randstate: '{}' is not a state get_randstate gave", String::from_utf8_lossy(&s));
                    }
                    _ => {}
                }
            }
            ObjOp::Copy => {
                let h = match obj(self) {
                    Some(i) => {
                        let rng = urandom(&mut self.rngs[self.cur_proc as usize], 0, u32::MAX) as i32;
                        let o = self.heap[i].as_ref().unwrap();
                        let o = HObj { data: o.data.clone(), class: o.class, rng, ..Default::default() };
                        self.alloc_obj(o)
                    }
                    None => 0,
                };
                self.mem[d] = h;
                self.mem[d + 1] = 0;
            }
            ObjOp::Class => {
                let c = obj(self).map_or(u32::MAX, |i| self.heap[i].as_ref().unwrap().class);
                self.mem[d] = c as u64;
                self.mem[d + 1] = 0;
            }
            ObjOp::Get => {
                let n = nw(w);
                let Some(i) = obj(self) else {
                    for k in 0..n {
                        let full = if k == n - 1 { ops::mask(w - 64 * k as u32) } else { !0 };
                        self.mem[d + k] = full;
                        self.mem[d + n + k] = full;
                    }
                    return;
                };
                let o = self.heap[i].as_ref().unwrap();
                let width = self.prog.classes[o.class as usize].width;
                let on = nw(width);
                for k in 0..n {
                    let len = (w - 64 * k as u32).min(64);
                    let bit = off + 64 * k as u32;
                    let (v, x) = (ops::get_bits(&o.data, 0, bit, len), ops::get_bits(&o.data, on, bit, len));
                    self.mem[d + k] = v;
                    self.mem[d + n + k] = x;
                }
            }
            ObjOp::Set => {
                let Some(i) = obj(self) else { return };
                if let Some(s) = self.prog.obj_sig {
                    let r = self.sigs[s as usize];
                    let cur = lsb_code(&self.mem, r.slot, r.width);
                    self.notify(s, cur);
                }
                let n = nw(w);
                let vals: Vec<(u64, u64)> = (0..n).map(|k| (self.mem[b + k], self.mem[b + n + k])).collect();
                let o = self.heap[i].as_mut().unwrap();
                let width = self.prog.classes[o.class as usize].width;
                let on = nw(width);
                for (k, (v, x)) in vals.into_iter().enumerate() {
                    let len = (w - 64 * k as u32).min(64);
                    let bit = off + 64 * k as u32;
                    ops::set_bits(&mut o.data, 0, bit, len, v);
                    ops::set_bits(&mut o.data, on, bit, len, x);
                }
            }
            ObjOp::GetAt(_) | ObjOp::SetAt(_) => unreachable!("handled above"),
        }
    }

    /// The elements (words, `2 * nw(w)` per element) of the array whose handle is at `slot`.
    fn harr(&self, slot: u32) -> &[u64] {
        let h = self.mem[slot as usize];
        if h == 0 || self.mem[slot as usize + 1] != 0 {
            return &[];
        }
        self.heap.get(h as usize - 1).and_then(|o| o.as_ref()).map_or(&[], |o| &o.data[..])
    }

    /// A new array with these words; its handle (0 for an empty one: no object).
    fn halloc(&mut self, data: Vec<u64>) -> u64 {
        if data.is_empty() {
            return 0;
        }
        self.alloc_obj(HObj { data, ..Default::default() })
    }

    /// A handle of a new heap object.
    /// Execute an operation on event objects for process `p`.
    fn exec_ev(&mut self, p: u32, op: EvOp, d: u32, a: u32) {
        let (d, a) = (d as usize, a as usize);
        // the event of the handle at slot a
        let ev = |s: &Self| -> Option<usize> {
            let h = s.mem[a];
            (h != 0 && s.mem[a + 1] == 0 && h as usize <= s.events.len()).then(|| h as usize - 1)
        };
        match op {
            EvOp::New => {
                self.events.push(EvObj::default());
                self.mem[d] = self.events.len() as u64;
                self.mem[d + 1] = 0;
            }
            EvOp::Triggered => {
                let t = ev(self).is_some_and(|i| self.events[i].trig == Some(self.time));
                self.mem[d] = t as u64;
                self.mem[d + 1] = 0;
            }
            EvOp::Arm => {
                let Some(i) = ev(self) else { return };
                let procs = &self.procs;
                let w = &mut self.events[i].waiters;
                // (waiters that have woken otherwise go)
                w.retain(|&(q, ws)| procs[q as usize].wait != NONE && procs[q as usize].wseq == ws);
                w.push((p, self.hot.wseq));
            }
            EvOp::Trigger => {
                let Some(i) = ev(self) else { return };
                self.events[i].trig = Some(self.time);
                // (`wait (obj.e.triggered)` is evaluated again, as after a property write)
                if let Some(s) = self.prog.obj_sig {
                    let r = self.sigs[s as usize];
                    let cur = lsb_code(&self.mem, r.slot, r.width);
                    self.notify(s, cur);
                }
                let ws = std::mem::take(&mut self.events[i].waiters);
                // newest waiter first, as for module events
                for &(q, s) in ws.iter().rev() {
                    let pr = &mut self.procs[q as usize];
                    if pr.wait != NONE && pr.wseq == s {
                        pr.wait = NONE;
                        self.push_active(q);
                    }
                }
            }
        }
    }

    /// A handle for a new heap object (reusing a free entry).
    fn alloc_obj(&mut self, o: HObj) -> u64 {
        let o = Some(o);
        match self.heap_free.pop() {
            Some(i) => {
                self.heap[i] = o;
                i as u64 + 1
            }
            None => {
                self.heap.push(o);
                self.heap.len() as u64
            }
        }
    }

    /// After an element went in at the front or the middle of a full bounded queue: its last
    /// element goes, with the reference's warning (`what`: the operation).
    fn drop_over_bound(&mut self, a: u32, n: usize, w: u32, t: HeapTy, at: u32, what: &str) {
        let bound = t.bound as usize;
        let len = self.harr(a).len() / n;
        if bound == 0 || len <= bound {
            return;
        }
        let last = self.hmut(a).split_off(bound * n);
        let ls = self.hval(&last[..n], w, t);
        let ty = Self::htype(w, t, false);
        self.hwarn(at, format!("{what} removed {ls} from already full bounded {ty} [{bound}]."));
    }

    /// The words of the array at `slot`, to change in place (an empty array gets an object).
    fn hmut(&mut self, slot: u32) -> &mut Vec<u64> {
        &mut self.hobj_mut(slot).data
    }

    /// The object of the handle at `slot`, if there is one.
    fn hobj(&self, slot: u32) -> Option<&HObj> {
        let h = self.mem[slot as usize];
        if h == 0 || self.mem[slot as usize + 1] != 0 {
            return None;
        }
        self.heap.get(h as usize - 1).and_then(|o| o.as_ref())
    }

    /// The object of the handle at `slot`, to change in place (created if there is none).
    fn hobj_mut(&mut self, slot: u32) -> &mut HObj {
        let s = slot as usize;
        let h = self.mem[s];
        let live = h != 0 && self.mem[s + 1] == 0 && self.heap.get(h as usize - 1).is_some_and(|o| o.is_some());
        if !live {
            let i = match self.heap_free.pop() {
                Some(i) => {
                    self.heap[i] = Some(HObj::default());
                    i
                }
                None => {
                    self.heap.push(Some(HObj::default()));
                    self.heap.len() - 1
                }
            };
            self.mem[s] = i as u64 + 1;
            self.mem[s + 1] = 0;
        }
        let h = self.mem[s] as usize;
        self.heap[h - 1].as_mut().unwrap()
    }

    /// d (64 bits) = handle `h`.
    fn put_handle(&mut self, d: u32, h: u64) {
        self.mem[d as usize] = h;
        self.mem[d as usize + 1] = 0;
    }

    /// A run-time warning of a queue operation (as the reference words it).
    fn hwarn(&mut self, at: u32, msg: String) {
        if self.fileline {
            let loc = self.prog.locs.get(at as usize).cloned().unwrap_or_default();
            let _ = writeln!(self.out, "{loc}: Warning: {msg}");
        } else {
            let _ = writeln!(self.out, "Warning: {msg}");
        }
    }

    /// An element value in a warning: `32'b0101`, a real as with %g, a string quoted.
    fn hval(&self, v: &[u64], w: u32, t: HeapTy) -> String {
        match t.elem {
            ElemKind::Vec => {
                let n = nw(w);
                let val = crate::fmt::Val { a: &v[..n], b: &v[n..2 * n], w, signed: false };
                format!("{w}'b{}", crate::fmt::fmt_radix(&val, 1, true))
            }
            ElemKind::Real => crate::fmt::fmt_real(f64::from_bits(v[0]), 'g', 6),
            ElemKind::Str => {
                // (the run-time table starts with the program's strings once a string
                // operation ran)
                let h = v[0] as usize;
                let s: Vec<u8> = match self.strs.get(h) {
                    Some(s) => s.to_vec(),
                    None if self.strs.is_empty() => self.prog.strings.get(h).cloned().unwrap_or_default(),
                    None => Vec::new(),
                };
                format!("\"{}\"", String::from_utf8_lossy(&s))
            }
        }
    }

    /// The queue type in a warning: `queue<vector[32]>` (`short`: `queue<vector>`).
    fn htype(w: u32, t: HeapTy, short: bool) -> String {
        match t.elem {
            ElemKind::Vec if short => "queue<vector>".into(),
            ElemKind::Vec => format!("queue<vector[{w}]>"),
            ElemKind::Real => "queue<real>".into(),
            ElemKind::Str => "queue<string>".into(),
        }
    }

    /// An operation on a queue or dynamic array (`Instr::Heap`).
    #[allow(clippy::too_many_arguments)]
    fn exec_heap(&mut self, op: HeapOp, d: u32, a: u32, b: u32, c: u32, w: u32, t: HeapTy, at: u32) {
        let x = t.x;
        let n = 2 * nw(w);
        let bound = t.bound as usize;
        let ty = Self::htype(w, t, false);
        let int = |m: &[u64], s: u32| -> Option<i64> { if s == NONE { None } else { ops::read_index(m, s as usize, 32, true) } };
        // the default value of an element
        let dflt = |w: u32| -> Vec<u64> {
            let n = nw(w);
            let mut v = vec![0u64; 2 * n];
            if x {
                for k in 0..n {
                    let full = if k == n - 1 { tmask(w) } else { !0 };
                    v[k] = full;
                    v[n + k] = full;
                }
            }
            v
        };
        let elem = |m: &[u64], s: u32| -> Vec<u64> { m[s as usize..s as usize + n].to_vec() };
        match op {
            HeapOp::Size => {
                let len = (self.harr(a).len() / n) as i64;
                self.put_int(d, 32, len);
            }
            HeapOp::Get => {
                let i = int(&self.mem, b);
                let arr = self.harr(a);
                let v = match i {
                    Some(i) if i >= 0 && (i as usize) < arr.len() / n => arr[i as usize * n..(i as usize + 1) * n].to_vec(),
                    _ => dflt(w),
                };
                self.mem[d as usize..d as usize + n].copy_from_slice(&v);
            }
            HeapOp::Set => {
                let i = int(&self.mem, b);
                let v = elem(&self.mem, c);
                let len = self.harr(a).len() / n;
                let fits = matches!(i, Some(i) if i >= 0 && ((i as usize) < len || (i as usize == len && (bound == 0 || len < bound))));
                if !fits && t.queue {
                    // (as in the reference, a failed write makes the queue's object)
                    self.hobj_mut(a);
                }
                match i {
                    Some(i) if i >= 0 && (i as usize) < len => {
                        let arr = self.hmut(a);
                        arr[i as usize * n..(i as usize + 1) * n].copy_from_slice(&v);
                    }
                    Some(i) if i >= 0 && i as usize == len && (bound == 0 || len < bound) => self.hmut(a).extend_from_slice(&v),
                    _ if !t.queue => {}
                    None => {
                        let vs = self.hval(&v, w, t);
                        self.hwarn(at, format!("cannot assign to an undefined {ty} index. {vs} was not added."));
                    }
                    Some(i) if i < 0 => {
                        let vs = self.hval(&v, w, t);
                        self.hwarn(at, format!("cannot assign to a negative {ty} index ({i}). {vs} was not added."));
                    }
                    Some(i) => {
                        let vs = self.hval(&v, w, t);
                        let st = Self::htype(w, t, true);
                        let why = if i as usize == len { format!("outside bound ({bound})") } else { format!("outside of size ({len})") };
                        self.hwarn(at, format!("assigning to {st}[{i}] is {why}. {vs} was not added."));
                    }
                }
            }
            HeapOp::New => {
                let size = int(&self.mem, b).unwrap_or(0).max(0) as usize;
                let src = if c == NONE { &[][..] } else { self.harr(c) };
                let mut data = Vec::with_capacity(size * n);
                data.extend_from_slice(&src[..src.len().min(size * n)]);
                let dv = dflt(w);
                while data.len() < size * n {
                    data.extend_from_slice(&dv);
                }
                let h = self.halloc(data);
                self.put_handle(d, h);
            }
            HeapOp::Copy => {
                let h = match self.hobj(a) {
                    // (an associative array: a new object with the same entries)
                    Some(o) if !o.map.is_empty() || o.dflt.is_some() => {
                        let o = o.clone();
                        self.alloc_obj(o)
                    }
                    _ => {
                        let data = self.harr(a).to_vec();
                        self.halloc(data)
                    }
                };
                self.put_handle(d, h);
            }
            HeapOp::Free => {
                let h = self.mem[a as usize];
                if h != 0 && self.mem[a as usize + 1] == 0 {
                    if let Some(o) = self.heap.get_mut(h as usize - 1) {
                        if o.take().is_some() {
                            self.heap_free.push(h as usize - 1);
                        }
                    }
                }
            }
            HeapOp::PushBack => {
                let v = elem(&self.mem, c);
                if bound != 0 && self.harr(a).len() / n >= bound {
                    let vs = self.hval(&v, w, t);
                    self.hwarn(at, format!("push_back({vs}) skipped for already full bounded {ty} [{bound}]."));
                    return;
                }
                self.hmut(a).extend_from_slice(&v);
            }
            HeapOp::PushFront => {
                let v = elem(&self.mem, c);
                self.hmut(a).splice(0..0, v.clone());
                let what = format!("push_front({})", self.hval(&v, w, t));
                self.drop_over_bound(a, n, w, t, at, &what);
            }
            HeapOp::PopBack | HeapOp::PopFront => {
                let len = self.harr(a).len();
                let v = if len == 0 {
                    if t.queue {
                        let m = if op == HeapOp::PopBack { "pop_back" } else { "pop_front" };
                        self.hwarn(at, format!("{m}() on empty {ty}."));
                    }
                    dflt(w)
                } else if op == HeapOp::PopBack {
                    self.hmut(a).split_off(len - n)
                } else {
                    self.hmut(a).drain(0..n).collect()
                };
                self.mem[d as usize..d as usize + n].copy_from_slice(&v);
            }
            HeapOp::Insert => {
                let i = int(&self.mem, b);
                let v = elem(&self.mem, c);
                let len = self.harr(a).len() / n;
                let fits = matches!(i, Some(i) if i >= 0 && i as usize <= len && (bound == 0 || (i as usize) < bound));
                if !fits && t.queue {
                    self.hobj_mut(a);
                }
                match i {
                    Some(i) if i >= 0 && i as usize <= len && (bound == 0 || (i as usize) < bound) => {
                        self.hmut(a).splice(i as usize * n..i as usize * n, v.clone());
                        let what = format!("insert({i}, {})", self.hval(&v, w, t));
                        self.drop_over_bound(a, n, w, t, at, &what);
                    }
                    _ if !t.queue => {}
                    None => {
                        let vs = self.hval(&v, w, t);
                        self.hwarn(at, format!("cannot insert at an undefined {ty} index. {vs} was not added."));
                    }
                    Some(i) if i < 0 => {
                        let vs = self.hval(&v, w, t);
                        self.hwarn(at, format!("cannot insert at a negative {ty} index ({i}). {vs} was not added."));
                    }
                    Some(i) => {
                        let vs = self.hval(&v, w, t);
                        let why = if i as usize > len { format!("outside of size ({len})") } else { format!("outside bound ({bound})") };
                        self.hwarn(at, format!("inserting to {ty}[{i}] is {why}. {vs} was not added."));
                    }
                }
            }
            HeapOp::Delete => {
                if b == NONE {
                    if !self.harr(a).is_empty() {
                        self.hmut(a).clear();
                    }
                    return;
                }
                let len = self.harr(a).len() / n;
                match int(&self.mem, b) {
                    Some(i) if i >= 0 && (i as usize) < len => {
                        self.hmut(a).drain(i as usize * n..(i as usize + 1) * n);
                    }
                    _ if !t.queue => {}
                    None => self.hwarn(at, "skipping queue delete() with undefined index.".into()),
                    Some(i) if i < 0 => self.hwarn(at, "skipping queue delete() with negative index.".into()),
                    // (a queue that never had an object; else out of range)
                    Some(i) if self.hobj(a).is_none() => self.hwarn(at, format!("skipping delete({i}) on empty queue.")),
                    Some(i) => self.hwarn(at, format!("skipping out of range delete({i}) on queue of size {len}.")),
                }
            }
            HeapOp::Truncate => {
                let len = self.harr(a).len() / n;
                if bound != 0 && len > bound {
                    let st = Self::htype(w, t, true);
                    self.hwarn(at, format!("{st} is bounded to have at most {bound} elements, source has {len} elements."));
                    self.hmut(a).truncate(bound * n);
                }
            }
            HeapOp::Slice => {
                let arr = self.harr(a);
                let len = (arr.len() / n) as i64;
                let data = match (int(&self.mem, b), int(&self.mem, c)) {
                    (Some(lo), Some(hi)) => {
                        let (lo, hi) = (lo.max(0), hi.min(len - 1));
                        if lo <= hi { arr[lo as usize * n..(hi as usize + 1) * n].to_vec() } else { Vec::new() }
                    }
                    _ => Vec::new(),
                };
                let h = self.halloc(data);
                self.put_handle(d, h);
            }
            HeapOp::Append => {
                let v = self.harr(c).to_vec();
                if !v.is_empty() {
                    self.hmut(a).extend_from_slice(&v);
                }
            }
            HeapOp::ToBits { from } => {
                let (nf, nv) = (2 * nw(from), nw(from));
                let src = self.harr(a);
                let mut data = Vec::with_capacity(src.len() / nf * from as usize * 2);
                for el in src.chunks_exact(nf) {
                    for j in (0..from as usize).rev() {
                        data.push((el[j / 64] >> (j % 64)) & 1);
                        data.push((el[nv + j / 64] >> (j % 64)) & 1);
                    }
                }
                let h = self.halloc(data);
                self.put_handle(d, h);
            }
            HeapOp::FromBits | HeapOp::TakeElems => {
                let nbits = self.harr(a).len() / 2;
                let cnt = if op == HeapOp::FromBits {
                    nbits.div_ceil(w as usize)
                } else {
                    int(&self.mem, c).unwrap_or(0).max(0) as usize
                };
                let take = (cnt * w as usize).min(nbits);
                let nv = nw(w);
                let src = &self.harr(a)[..2 * take];
                let mut data = vec![0u64; cnt * n];
                for (i, bit) in src.as_chunks::<2>().0.iter().enumerate() {
                    let (k, j) = (i / w as usize, w as usize - 1 - i % w as usize);
                    let (mut v, u) = (bit[0], bit[1]);
                    if !x {
                        // (a 2-state element: x and z are 0)
                        v &= !u;
                    }
                    data[k * n + j / 64] |= v << (j % 64);
                    if x {
                        data[k * n + nv + j / 64] |= u << (j % 64);
                    }
                }
                if op == HeapOp::TakeElems && take > 0 {
                    self.hmut(a).drain(..2 * take);
                }
                let h = self.halloc(data);
                self.put_handle(d, h);
            }
            HeapOp::PushBits { vw } => {
                let nv = nw(vw);
                let v = self.mem[c as usize..c as usize + 2 * nv].to_vec();
                let arr = self.hmut(a);
                for j in (0..vw as usize).rev() {
                    arr.push((v[j / 64] >> (j % 64)) & 1);
                    arr.push((v[nv + j / 64] >> (j % 64)) & 1);
                }
            }
            HeapOp::TakeBits { vw } => {
                let nv = nw(vw);
                let take = (vw as usize).min(self.harr(a).len() / 2);
                let mut v = vec![0u64; 2 * nv];
                for (i, bit) in self.harr(a)[..2 * take].as_chunks::<2>().0.iter().enumerate() {
                    let j = vw as usize - 1 - i;
                    v[j / 64] |= bit[0] << (j % 64);
                    v[nv + j / 64] |= bit[1] << (j % 64);
                }
                if take > 0 {
                    self.hmut(a).drain(..2 * take);
                }
                self.mem[d as usize..d as usize + 2 * nv].copy_from_slice(&v);
            }
            HeapOp::Blocks { k, from_left } => {
                let bits: Vec<[u64; 2]> = self.harr(a).as_chunks::<2>().0.iter().map(|b| [b[0], b[1]]).collect();
                let k = k.max(1) as usize;
                let mut blocks: Vec<&[[u64; 2]]> = if from_left { bits.chunks(k).collect() } else { bits.rchunks(k).collect() };
                if from_left {
                    blocks.reverse();
                }
                let data: Vec<u64> = blocks.into_iter().flatten().flatten().copied().collect();
                if !data.is_empty() {
                    *self.hmut(a) = data;
                }
            }
            HeapOp::Place => {
                let lo = int(&self.mem, b).unwrap_or(0).max(0) as usize;
                let src = self.harr(c).to_vec();
                let fill = dflt(w);
                let arr = self.hmut(a);
                let need = (lo * n + src.len()).max(arr.len());
                while arr.len() < need {
                    arr.extend_from_slice(&fill);
                }
                arr[lo * n..lo * n + src.len()].copy_from_slice(&src);
            }
            HeapOp::Eq => {
                let eq = self.harr(a) == self.harr(b);
                self.put_int(d, 1, eq as i64);
            }
            HeapOp::SizeIs => {
                let have = self.harr(a).len() / n;
                let want = int(&self.mem, c).unwrap_or(-1);
                let ok = have as i64 == want;
                if !ok {
                    let msg = format!("an array of {have} elements assigned to a fixed-size array of {want} elements (the target is unchanged)");
                    if self.fileline {
                        let loc = self.prog.locs.get(at as usize).cloned().unwrap_or_default();
                        let _ = writeln!(self.out, "{loc}: ERROR: {msg}");
                    } else {
                        let _ = writeln!(self.out, "ERROR: {msg}");
                    }
                }
                self.put_int(d, 1, ok as i64);
            }
            HeapOp::Contains => {
                let v = elem(&self.mem, c);
                let found = self.harr(a).chunks(n).any(|e| e == &v[..]);
                self.put_int(d, 1, found as i64);
            }
            HeapOp::Order(o) => {
                let arr = self.harr(a).to_vec();
                if arr.len() <= n {
                    return;
                }
                let mut items: Vec<&[u64]> = arr.chunks(n).collect();
                match o {
                    OrderOp::Reverse => items.reverse(),
                    OrderOp::Shuffle => {
                        for i in (1..items.len()).rev() {
                            let j = urandom(&mut self.rngs[self.cur_proc as usize], 0, i as u32) as usize;
                            items.swap(i, j);
                        }
                    }
                    OrderOp::Sort { desc, signed } | OrderOp::SortBy { desc, signed, .. } => {
                        let keys: Vec<SortKey> = match o {
                            OrderOp::SortBy { key, kw, .. } => {
                                let kn = 2 * nw(kw);
                                self.harr(b).chunks(kn).map(|e| self.sort_key(e, kw, key, signed)).collect()
                            }
                            _ => items.iter().map(|e| self.sort_key(e, w, t.elem, signed)).collect(),
                        };
                        if keys.len() != items.len() {
                            return;
                        }
                        let mut ix: Vec<usize> = (0..items.len()).collect();
                        ix.sort_by(|&p, &q| {
                            let o = keys[p].partial_cmp(&keys[q]).unwrap_or(std::cmp::Ordering::Equal);
                            if desc { o.reverse() } else { o }
                        });
                        items = ix.into_iter().map(|k| items[k]).collect();
                    }
                }
                let out = items.concat();
                *self.hmut(a) = out;
            }
        }
    }

    /// The value an element (its words `e`) is sorted by.
    fn sort_key(&self, e: &[u64], w: u32, ek: ElemKind, signed: bool) -> SortKey {
        match ek {
            ElemKind::Real => SortKey::Real(f64::from_bits(e[0])),
            // (the run-time table starts with the program's strings once a string operation
            // ran)
            ElemKind::Str => SortKey::Str(match self.strs.get(e[0] as usize) {
                Some(s) => s.clone(),
                None if self.strs.is_empty() => Rc::from(self.prog.strings.get(e[0] as usize).map_or(&[][..], |s| &s[..])),
                None => Rc::from(&b""[..]),
            }),
            ElemKind::Vec => {
                // most significant word first; a signed value's sign bit inverted
                let k = nw(w);
                let mut v: Vec<u64> = e[..k].iter().rev().copied().collect();
                if signed {
                    let top = (w - 1) % 64;
                    v[0] ^= 1 << top;
                }
                SortKey::Vec(v)
            }
        }
    }


    /// The key in slot `b` (None: an unknown integer key).
    fn akey(&mut self, b: u32, key: KeyKind) -> Option<AKey> {
        match key {
            KeyKind::Str => Some(AKey::Str(self.str_at(b))),
            KeyKind::Int { w, signed } if w > 64 => {
                // most significant word first; a signed key with its sign bit flipped (numeric
                // order); None with x/z bits
                let (s, n) = (b as usize, nw(w));
                if self.mem[s + n..s + 2 * n].iter().any(|&x| x != 0) {
                    return None;
                }
                let mut v: Vec<u64> = self.mem[s..s + n].iter().rev().copied().collect();
                if signed {
                    v[0] ^= 1 << ((w - 1) % 64);
                }
                Some(AKey::Wide(v.into()))
            }
            KeyKind::Int { w, signed } => ops::read_index(&self.mem, b as usize, w, signed).map(|v| {
                if signed { AKey::Int(v as i128) } else { AKey::Int((v as u64 & tmask(w)) as i128) }
            }),
            KeyKind::Value { w, layout } => {
                // (None with x/z bits, as an integer key)
                let (s, n) = (b as usize, nw(w));
                if self.mem[s + n..s + 2 * n].iter().any(|&x| x != 0) {
                    return None;
                }
                let mut words = self.mem[s..s + n].to_vec();
                let offs = &self.prog.key_layouts[layout as usize];
                if offs.is_empty() {
                    return Some(AKey::Wide(words.into()));
                }
                let mut arrs = Vec::with_capacity(offs.len());
                for &o in offs {
                    let h = ops::get_bits(&words, 0, o, 64);
                    ops::set_bits(&mut words, 0, o, 64, 0);
                    let o = (h != 0).then(|| self.heap.get(h as usize - 1).and_then(|o| o.as_ref())).flatten();
                    arrs.push(o.map_or_else(Default::default, |o| (o.data.clone(), o.map.clone())));
                }
                Some(AKey::Value(Rc::new(ValKey { words, arrs })))
            }
        }
    }

    /// d = key `k` as a value of key type `key`.
    fn put_akey(&mut self, d: u32, k: &AKey, key: KeyKind) {
        match (k, key) {
            (AKey::Str(t), _) => {
                let t = t.clone();
                self.put_str(d, &t);
            }
            (AKey::Int(v), KeyKind::Int { w, .. }) => self.put_int(d, w, *v as i64),
            (AKey::Wide(v), KeyKind::Int { w, signed }) => {
                let (d, n) = (d as usize, nw(w));
                for (k, &x) in v.iter().rev().enumerate() {
                    self.mem[d + k] = if signed && k == n - 1 { x ^ (1 << ((w - 1) % 64)) } else { x };
                    self.mem[d + n + k] = 0;
                }
            }
            (AKey::Wide(v), KeyKind::Value { w, .. }) => {
                let (d, n) = (d as usize, nw(w));
                self.mem[d..d + n].copy_from_slice(v);
                self.mem[d + n..d + 2 * n].fill(0);
            }
            (AKey::Value(v), KeyKind::Value { w, layout }) => {
                // (each array member a new array: the variable owns it)
                let (d, n) = (d as usize, nw(w));
                self.mem[d..d + n].copy_from_slice(&v.words);
                self.mem[d + n..d + 2 * n].fill(0);
                for (k, (data, map)) in v.arrs.iter().enumerate() {
                    let h = if data.is_empty() && map.is_empty() {
                        0
                    } else {
                        self.alloc_obj(HObj { data: data.clone(), map: map.clone(), ..Default::default() })
                    };
                    let o = self.prog.key_layouts[layout as usize][k];
                    ops::set_bits(&mut self.mem, d, o, 64, h);
                }
            }
            _ => {}
        }
    }

    /// An operation on an associative array (`Instr::Assoc`).
    #[allow(clippy::too_many_arguments)]
    fn exec_assoc(&mut self, op: AssocOp, d: u32, a: u32, b: u32, c: u32, w: u32, key: KeyKind, x: bool) {
        let n = 2 * nw(w);
        let dflt = || -> Vec<u64> {
            let k = nw(w);
            let mut v = vec![0u64; 2 * k];
            if x {
                for i in 0..k {
                    let full = if i == k - 1 { tmask(w) } else { !0 };
                    v[i] = full;
                    v[k + i] = full;
                }
            }
            v
        };
        let k = if b == NONE { None } else { self.akey(b, key) };
        match op {
            AssocOp::Num => {
                let len = self.hobj(a).map_or(0, |o| o.map.len()) as i64;
                self.put_int(d, 32, len);
            }
            AssocOp::Get => {
                let o = self.hobj(a);
                let v = match &k {
                    Some(k) => o.and_then(|o| o.map.get(k)),
                    None => None,
                };
                let v = v.or_else(|| o.and_then(|o| o.dflt.as_ref())).cloned().unwrap_or_else(dflt);
                self.mem[d as usize..d as usize + n].copy_from_slice(&v);
            }
            AssocOp::SetDefault => {
                let v = self.mem[c as usize..c as usize + n].to_vec();
                self.hobj_mut(a).dflt = Some(v);
            }
            AssocOp::Set => {
                if let Some(k) = k {
                    let v = self.mem[c as usize..c as usize + n].to_vec();
                    self.hobj_mut(a).map.insert(k, v);
                }
            }
            AssocOp::Exists => {
                let e = match &k {
                    Some(k) => self.hobj(a).is_some_and(|o| o.map.contains_key(k)),
                    None => false,
                };
                self.put_int(d, 32, e as i64);
            }
            AssocOp::Delete => {
                if self.hobj(a).is_none() {
                    return;
                }
                if b == NONE {
                    self.hobj_mut(a).map.clear();
                } else if let Some(k) = k {
                    self.hobj_mut(a).map.remove(&k);
                }
            }
            AssocOp::First | AssocOp::Last | AssocOp::Next | AssocOp::Prev => {
                let found = match self.hobj(a) {
                    None => None,
                    Some(o) => match op {
                        AssocOp::First => o.map.keys().next().cloned(),
                        AssocOp::Last => o.map.keys().next_back().cloned(),
                        AssocOp::Next => k.as_ref().and_then(|k| {
                            o.map.range((std::ops::Bound::Excluded(k.clone()), std::ops::Bound::Unbounded)).next().map(|e| e.0.clone())
                        }),
                        _ => k.as_ref().and_then(|k| o.map.range(..k.clone()).next_back().map(|e| e.0.clone())),
                    },
                };
                match found {
                    Some(f) => {
                        self.put_akey(c, &f, key);
                        self.put_int(d, 32, 1);
                    }
                    None => {
                        // (the key variable keeps its value)
                        if b != NONE && b != c {
                            let m = 2 * match key {
                                KeyKind::Str => 1,
                                KeyKind::Int { w, .. } | KeyKind::Value { w, .. } => nw(w),
                            };
                            self.mem.copy_within(b as usize..b as usize + m, c as usize);
                        }
                        self.put_int(d, 32, 0);
                    }
                }
            }
        }
    }

    /// A string operation (`Instr::Str`).
    fn exec_str(&mut self, op: StrOp, d: u32, a: u32, b: u32, c: u32, w: u32) {
        let int = |m: &[u64], s: u32| -> Option<i64> { ops::read_index(m, s as usize, 32, true) };
        match op {
            StrOp::FromVec => {
                let n = w.div_ceil(8);
                let mut v = Vec::with_capacity(n as usize);
                for k in (0..n).rev() {
                    let len = 8.min(w - 8 * k);
                    let ch = ops::get_bits(&self.mem, a as usize, 8 * k, len) as u8;
                    if ch != 0 {
                        v.push(ch);
                    }
                }
                self.put_str(d, &v);
            }
            StrOp::ToVec => {
                let t = self.str_at(a);
                let n = nw(w);
                for k in 0..2 * n {
                    self.mem[d as usize + k] = 0;
                }
                for (k, &ch) in t.iter().rev().enumerate() {
                    let bit = 8 * k as u32;
                    if bit >= w {
                        break;
                    }
                    ops::set_bits(&mut self.mem, d as usize, bit, 8.min(w - bit), ch as u64);
                }
            }
            StrOp::Join => {
                let hs: Vec<(u64, u64)> = self.harr(a).chunks(2).map(|c| (c[0], c[1])).collect();
                // (the table of strings is made on first use)
                self.intern(b"");
                let mut v = Vec::new();
                for (h, x) in hs {
                    if x == 0 {
                        if let Some(t) = self.strs.get(h as usize) {
                            v.extend_from_slice(t);
                        }
                    }
                }
                self.put_str(d, &v);
            }
            StrOp::Concat => {
                let mut v = self.str_at(a).to_vec();
                v.extend_from_slice(&self.str_at(b));
                self.put_str(d, &v);
            }
            StrOp::Repl => {
                let t = self.str_at(a);
                let n = int(&self.mem, b).unwrap_or(0).max(0) as usize;
                self.put_str(d, &t.repeat(n));
            }
            StrOp::Cmp(cop) => {
                let (x, y) = (self.str_at(a), self.str_at(b));
                let o = x.cmp(&y);
                use std::cmp::Ordering::*;
                let r = match cop {
                    CmpOp::Eq | CmpOp::CaseEq => o == Equal,
                    CmpOp::Ne | CmpOp::CaseNe => o != Equal,
                    CmpOp::Lt => o == Less,
                    CmpOp::Le => o != Greater,
                    CmpOp::Gt => o == Greater,
                    CmpOp::Ge => o != Less,
                    _ => false,
                };
                self.put_int(d, 1, r as i64);
            }
            StrOp::Len => {
                let n = self.str_at(a).len() as i64;
                self.put_int(d, 32, n);
            }
            StrOp::Getc => {
                let t = self.str_at(a);
                let ch = match int(&self.mem, b) {
                    Some(i) if i >= 0 && (i as usize) < t.len() => t[i as usize],
                    _ => 0,
                };
                self.put_int(d, 8, ch as i64);
            }
            StrOp::Putc => {
                let mut t = self.str_at(a).to_vec();
                let ch = ops::read_u64(&self.mem, c as usize, 8).unwrap_or(0) as u8;
                if let Some(i) = int(&self.mem, b) {
                    if i >= 0 && (i as usize) < t.len() && ch != 0 {
                        t[i as usize] = ch;
                    }
                }
                self.put_str(d, &t);
            }
            StrOp::Upper | StrOp::Lower => {
                let t = self.str_at(a);
                let v: Vec<u8> = if op == StrOp::Upper { t.to_ascii_uppercase() } else { t.to_ascii_lowercase() };
                self.put_str(d, &v);
            }
            StrOp::Substr => {
                let t = self.str_at(a);
                let v = match (int(&self.mem, b), int(&self.mem, c)) {
                    (Some(i), Some(j)) if i >= 0 && j >= i && (j as usize) < t.len() => t[i as usize..=j as usize].to_vec(),
                    _ => Vec::new(),
                };
                self.put_str(d, &v);
            }
            StrOp::Compare | StrOp::Icompare => {
                let (mut x, mut y) = (self.str_at(a).to_vec(), self.str_at(b).to_vec());
                if op == StrOp::Icompare {
                    x.make_ascii_lowercase();
                    y.make_ascii_lowercase();
                }
                // as C's strcmp: the difference of the first differing characters
                let mut r = 0i64;
                for k in 0..x.len().max(y.len()) {
                    let (p, q) = (x.get(k).copied().unwrap_or(0) as i64, y.get(k).copied().unwrap_or(0) as i64);
                    if p != q {
                        r = p - q;
                        break;
                    }
                }
                self.put_int(d, 32, r);
            }
            StrOp::Atoi | StrOp::Atohex | StrOp::Atooct | StrOp::Atobin => {
                let t = self.str_at(a);
                let radix = match op {
                    StrOp::Atoi => 10,
                    StrOp::Atohex => 16,
                    StrOp::Atooct => 8,
                    _ => 2,
                };
                let mut k = 0;
                let neg = op == StrOp::Atoi && t.first() == Some(&b'-');
                if op == StrOp::Atoi && matches!(t.first(), Some(b'-' | b'+')) {
                    k = 1;
                }
                let mut v: i64 = 0;
                while k < t.len() {
                    let ch = t[k] as char;
                    if ch == '_' {
                        k += 1;
                        continue;
                    }
                    match ch.to_digit(radix) {
                        Some(dg) => v = v.wrapping_mul(radix as i64).wrapping_add(dg as i64),
                        None => break,
                    }
                    k += 1;
                }
                self.put_int(d, w.max(1), if neg { -v } else { v });
            }
            StrOp::Atoreal => {
                let t = self.str_at(a);
                let txt = String::from_utf8_lossy(&t);
                // the longest leading part that is a number
                let mut v = 0.0;
                for end in (1..=txt.len()).rev() {
                    if let Ok(x) = txt[..end].replace('_', "").parse::<f64>() {
                        v = x;
                        break;
                    }
                }
                ops::wr_real(&mut self.mem, d as usize, v);
            }
            StrOp::Itoa | StrOp::Hextoa | StrOp::Octtoa | StrOp::Bintoa => {
                let n = nw(w);
                let view = fmt::Val { a: &self.mem[a as usize..a as usize + n], b: &self.mem[a as usize + n..a as usize + 2 * n], w, signed: c == 1 };
                // a negative signed value: a minus sign and the digits of its magnitude
                let neg = c == 1 && w <= 64 && view.b.iter().all(|&x| x == 0) && (view.a[0] >> (w - 1)) & 1 == 1;
                let txt = if neg && op != StrOp::Itoa {
                    let mag = (view.a[0] | !ops::mask(w)).wrapping_neg();
                    let r = match op {
                        StrOp::Hextoa => format!("{mag:x}"),
                        StrOp::Octtoa => format!("{mag:o}"),
                        _ => format!("{mag:b}"),
                    };
                    format!("-{r}")
                } else {
                    match op {
                        StrOp::Itoa => fmt::fmt_dec(&view, false),
                        StrOp::Hextoa => fmt::fmt_radix(&view, 4, false),
                        StrOp::Octtoa => fmt::fmt_radix(&view, 3, false),
                        _ => fmt::fmt_radix(&view, 1, false),
                    }
                };
                self.put_str(d, txt.as_bytes());
            }
            StrOp::Realtoa => {
                let v = ops::rd_real(&self.mem, a as usize);
                let txt = fmt::fmt_real(v, 'g', 6);
                self.put_str(d, txt.as_bytes());
            }
        }
    }

    /// The text of a file name argument.
    fn file_name(&mut self, f: &FileName) -> String {
        match f {
            FileName::Lit(s) => s.clone(),
            FileName::SVar { s } => String::from_utf8_lossy(&self.str_at(*s)).into_owned(),
            FileName::Val { s, w } => fmt::value_string(&self.mem, *s as usize, *w),
        }
    }

    /// Plusargs from the command line (without the leading '+').
    pub fn set_plusargs(&mut self, args: Vec<String>) {
        self.plusargs = args;
    }

    /// Run-time warnings start with their source location (the reference's `-pfileline=1`).
    pub fn set_fileline(&mut self, on: bool) {
        self.fileline = on;
    }

    /// `$readmemh` / `$readmemb`: load array `sig` from `file`, addresses `start` to `end`.
    fn readmem(&mut self, hex: bool, file: &str, sig: u32, start: Option<u64>, end: Option<u64>, loc: &str) {
        let text = match std::fs::read_to_string(file) {
            Ok(t) => t,
            Err(_) => {
                // (as the reference prints it)
                let name = if hex { "$readmemh" } else { "$readmemb" };
                let _ = writeln!(self.out, "ERROR: {loc}: {name}: Unable to open {file} for reading.");
                return;
            }
        };
        let info = self.prog.signals[sig as usize].clone();
        let r = self.sigs[sig as usize];
        let lo = info.arr_lo;
        let mut addr: i64 = start.map(|s| s as i64).unwrap_or(lo);
        let last: i64 = end.map(|e| e as i64).unwrap_or(lo + r.depth as i64 - 1);
        // strip comments
        let mut clean = String::new();
        let mut it = text.chars().peekable();
        while let Some(c) = it.next() {
            if c == '/' && it.peek() == Some(&'/') {
                for c2 in it.by_ref() {
                    if c2 == '\n' {
                        break;
                    }
                }
                clean.push(' ');
            } else if c == '/' && it.peek() == Some(&'*') {
                it.next();
                let mut prev = ' ';
                for c2 in it.by_ref() {
                    if prev == '*' && c2 == '/' {
                        break;
                    }
                    prev = c2;
                }
                clean.push(' ');
            } else {
                clean.push(c);
            }
        }
        let n = nw(r.width);
        let first = addr;
        // a start above the end loads downwards (IEEE 1800 21.4)
        let step: i64 = if first > last { -1 } else { 1 };
        let past = |a: i64| if step > 0 { a > last } else { a < last };
        let mut addressed = false;
        for tok in clean.split_whitespace() {
            if let Some(a) = tok.strip_prefix('@') {
                addr = i64::from_str_radix(a, 16).unwrap_or(addr);
                addressed = true;
                continue;
            }
            if past(addr) {
                break;
            }
            let e = addr - lo;
            if e >= 0 && (e as u32) < r.depth {
                let mut a = vec![0u64; n];
                let mut b = vec![0u64; n];
                let bits = if hex { 4 } else { 1 };
                let mut pos = 0u32;
                for ch in tok.chars().rev() {
                    if ch == '_' {
                        continue;
                    }
                    let (va, vb) = match ch.to_ascii_lowercase() {
                        'x' => (0xf, 0xf),
                        'z' => (0, 0xf),
                        c => (c.to_digit(if hex { 16 } else { 2 }).unwrap_or(0) as u64, 0),
                    };
                    for k in 0..bits {
                        let bit = pos + k;
                        if bit < r.width {
                            a[(bit / 64) as usize] |= ((va >> k) & 1) << (bit % 64);
                            b[(bit / 64) as usize] |= ((vb >> k) & 1) << (bit % 64);
                        }
                    }
                    pos += bits;
                }
                a.extend_from_slice(&b);
                self.apply(sig, Res::Elem(e as u32), &a, r.width);
            }
            addr += step;
        }
        if !addressed && !past(addr) {
            let name = if hex { "$readmemh" } else { "$readmemb" };
            let _ = writeln!(
                self.out,
                "WARNING: {loc}: {name}({file}): Not enough words in the file for the requested range [{first}:{last}]."
            );
        }
    }

    /// $writememh/$writememb: one word per line from `start` to `end` (either direction),
    /// after an address comment, like Icarus.
    fn writemem(&mut self, hex: bool, file: &str, sig: u32, start: Option<u64>, end: Option<u64>) {
        let r = self.sigs[sig as usize];
        let lo = self.prog.signals[sig as usize].arr_lo;
        let hi = lo + r.depth as i64 - 1;
        let from = start.map(|s| s as i64).unwrap_or(lo);
        let to = end.map(|e| e as i64).unwrap_or(hi);
        let n = nw(r.width);
        let mut out = String::from("// 0x00000000\n");
        let step = if to >= from { 1 } else { -1 };
        let mut a = from;
        loop {
            let e = a - lo;
            if e >= 0 && e < r.depth as i64 {
                let base = r.slot as usize + e as usize * 2 * n;
                let v = fmt::Val { a: &self.mem[base..base + n], b: &self.mem[base + n..base + 2 * n], w: r.width, signed: false };
                out.push_str(&fmt::fmt_radix(&v, if hex { 4 } else { 1 }, true));
                out.push('\n');
            }
            if a == to {
                break;
            }
            a += step;
        }
        if let Err(e) = std::fs::write(file, out) {
            eprintln!("warning: $writemem: cannot write '{file}': {e}");
        }
    }

    /// `$finish` was called.
    pub fn finished(&self) -> bool {
        self.finished
    }
}

/// IEEE 1364-2005 (17.9.3 / annex) `uniform`: the seed is a 32-bit long, as in Icarus.
fn uniform(seed: &mut i32, start: f64, end: f64) -> f64 {
    let d = 0.00000011920928955078125f64;
    if *seed == 0 {
        *seed = 259341593;
    }
    let (a, b) = if start >= end { (0.0, 2147483647.0) } else { (start, end) };
    *seed = seed.wrapping_mul(69069).wrapping_add(1);
    let st = ((*seed as u32) >> 9) | 0x3f800000;
    let c = f32::from_bits(st) as f64;
    let c = c + c * d;
    (b - a) * (c - 1.0) + a
}

/// `rtl_dist_uniform` of the standard ($random).
fn rtl_dist_uniform(seed: &mut i32, start: i32, end: i32) -> i32 {
    if start >= end {
        return start;
    }
    let floor = |r: f64| if r >= 0.0 { r as i64 } else { (r - 1.0) as i64 };
    if end != i32::MAX {
        let end = end as i64 + 1;
        let r = uniform(seed, start as f64, end as f64);
        floor(r).clamp(start as i64, end - 1) as i32
    } else if start != i32::MIN {
        let start = start as i64 - 1;
        let r = uniform(seed, start as f64, end as f64) + 1.0;
        floor(r).clamp(start + 1, end as i64) as i32
    } else {
        let r = (uniform(seed, start as f64, end as f64) + 2147483648.0) / 4294967295.0;
        let r = r * 4294967296.0 - 2147483648.0;
        floor(r) as i32
    }
}

/// `rtl_dist_*` of the standard (IEEE 1800-2017 annex N): the value and a warning for
/// arguments out of range.
fn dist(kind: crate::Dist, seed: &mut i32, a: i32, b: i32) -> (i32, Option<&'static str>) {
    use crate::Dist as D;
    // (a real result rounded to the nearest integer, halves away from zero)
    let round = |r: f64| if r >= 0.0 { (r + 0.5) as i32 } else { -((-r + 0.5) as i32) };
    match kind {
        D::Uniform => (rtl_dist_uniform(seed, a, b), None),
        D::Normal => (round(normal(seed, a, b)), None),
        D::Exponential if a > 0 => (round(exponential(seed, a)), None),
        D::Exponential => (0, Some("Exponential distribution must have a positive mean")),
        D::Poisson if a > 0 => (poisson(seed, a), None),
        D::Poisson => (0, Some("Poisson distribution must have a positive mean")),
        D::ChiSquare if a > 0 => (round(chi_square(seed, a)), None),
        D::ChiSquare => (0, Some("Chi_square distribution must have positive degree of freedom")),
        D::T if a > 0 => {
            let chi2 = chi_square(seed, a);
            let root = (chi2 / a as f64).sqrt();
            (round(normal(seed, 0, 1) / root), None)
        }
        D::T => (0, Some("t distribution must have positive degree of freedom")),
        D::Erlang if a > 0 => {
            let mut x = 1.0;
            for _ in 0..a {
                x *= uniform(seed, 0.0, 1.0);
            }
            (round(-(b as f64) * x.ln() / a as f64), None)
        }
        D::Erlang => (0, Some("k-stage erlangian distribution must have positive k")),
    }
}

/// A normally distributed value (IEEE 1364-2005 17.9.3, `$dist_normal`).
fn normal(seed: &mut i32, mean: i32, deviation: i32) -> f64 {
    let (mut v1, mut s) = (0.0, 1.0);
    while s >= 1.0 || s == 0.0 {
        v1 = uniform(seed, -1.0, 1.0);
        let v2 = uniform(seed, -1.0, 1.0);
        s = v1 * v1 + v2 * v2;
    }
    let s = v1 * (-2.0 * s.ln() / s).sqrt();
    s * deviation as f64 + mean as f64
}

/// An exponentially distributed value (`$dist_exponential`).
fn exponential(seed: &mut i32, mean: i32) -> f64 {
    let n = uniform(seed, 0.0, 1.0);
    if n != 0.0 { -n.ln() * mean as f64 } else { n }
}

/// A Poisson distributed value (`$dist_poisson`).
fn poisson(seed: &mut i32, mean: i32) -> i32 {
    let mut n = 0;
    let p = (-(mean as f64)).exp();
    let mut q = uniform(seed, 0.0, 1.0);
    while p < q {
        n += 1;
        q *= uniform(seed, 0.0, 1.0);
    }
    n
}

/// A chi-square distributed value (`$dist_chi_square`).
fn chi_square(seed: &mut i32, deg_of_free: i32) -> f64 {
    let mut x = if deg_of_free % 2 != 0 {
        let x = normal(seed, 0, 1);
        x * x
    } else {
        0.0
    };
    let mut k = 2;
    while k <= deg_of_free {
        x += 2.0 * exponential(seed, 1);
        k += 2;
    }
    x
}

/// The value an array element is sorted by (`HeapOp::Order`).
#[derive(PartialEq, PartialOrd)]
enum SortKey {
    /// a vector element (its words, most significant first)
    Vec(Vec<u64>),
    /// a real element
    Real(f64),
    /// a string element
    Str(Rc<[u8]>),
}

/// $urandom / $urandom_range as Icarus computes them: uniform over [start, end + 1).
fn urandom(seed: &mut i32, start: u32, end: u32) -> u32 {
    if start >= end {
        return start;
    }
    let r = uniform(seed, start as f64, end as f64 + 1.0);
    (r as u64).min(end as u64) as u32
}

/// Evaluate straight-line/branching code without a scheduler (constant expressions and
/// constant functions at elaboration time). Stores update memory without notifications.
pub fn eval_const(code: &[Instr], mem: &mut [u64], sigs: &[SignalInfo]) -> Result<(), String> {
    let index = |m: &[u64], ix: &Index| -> Option<i64> {
        let v = ops::read_index(m, ix.slot as usize, ix.w, ix.signed)?;
        Some(if ix.neg { ix.k.saturating_sub(v) } else { v.saturating_add(ix.k) })
    };
    let mut pc = 0usize;
    let mut steps = 0u64;
    let mut frames: Vec<Frame> = Vec::new();
    while pc < code.len() {
        steps += 1;
        if steps > 50_000_000 {
            return Err("constant evaluation does not terminate".into());
        }
        let ins = &code[pc];
        pc += 1;
        let m = &mut *mem;
        match ins {
            Instr::Copy { d, s, w } => ops::copy(m, *d as usize, *s as usize, *w),
            Instr::Resize { d, s, sw, dw, sign } => ops::resize(m, *d as usize, *s as usize, *sw, *dw, *sign),
            Instr::Un { op, d, s, w } => ops::unop(m, *op, *d as usize, *s as usize, *w),
            Instr::Red { op, d, s, w } => ops::redop(m, *op, *d as usize, *s as usize, *w),
            Instr::Bin { op, d, a, b, w } => ops::binop(m, *op, *d as usize, *a as usize, *b as usize, *w),
            Instr::Cmp { op, d, a, b, w } => ops::cmpop(m, *op, *d as usize, *a as usize, *b as usize, *w),
            Instr::Shift { op, d, a, w, b, bw } => ops::shift(m, *op, *d as usize, *a as usize, *w, *b as usize, *bw),
            Instr::Pow { d, a, b, w, bw, signed } => ops::pow(m, *d as usize, *a as usize, *b as usize, *w, *bw, *signed),
            Instr::Mux { d, c, cw, t, f, w } => ops::mux(m, *d as usize, *c as usize, *cw, *t as usize, *f as usize, *w),
            Instr::Concat { d, w, parts } => ops::concat(m, *d as usize, *w, parts),
            Instr::Insert { d, dw, s, sw, off } => ops::insert(m, *d as usize, *dw, *s as usize, *sw, *off),
            Instr::Slice { d, s, sw, lsb, w } => ops::extract(m, *d as usize, *s as usize, *sw, *lsb as i64, *w),
            Instr::DynSlice { d, s, sw, ix, w } => match index(m, ix) {
                Some(off) => ops::extract(m, *d as usize, *s as usize, *sw, off, *w),
                None => ops::set_x(m, *d as usize, *w),
            },
            Instr::ArrRead { d, sig, ix } => {
                let r = &sigs[*sig as usize];
                match index(m, ix) {
                    Some(e) if e >= 0 && e < r.depth as i64 => {
                        let n = 2 * nw(r.width);
                        let src = r.slot as usize + e as usize * n;
                        m.copy_within(src..src + n, *d as usize);
                    }
                    _ => ops::set_x(m, *d as usize, r.width),
                }
            }
            Instr::Clog2 { d, s, w } => ops::clog2(m, *d as usize, *s as usize, *w),
                Instr::Ones { d, s, w, mode } => ops::ones(m, *d as usize, *s as usize, *w, *mode),
                Instr::CountBits { d, s, w, ctl } => ops::count_bits(m, *d as usize, *s as usize, *w, ctl),
            Instr::IToR { .. }
            | Instr::RToI { .. }
            | Instr::RBin { .. }
            | Instr::RNeg { .. }
            | Instr::RCmp { .. }
            | Instr::RToTicks { .. } => {
                ops::exec_real(ins, m);
            }
            Instr::Jmp { to } => pc = *to as usize,
            Instr::Jz { c, w, to } => {
                if ops::truth(m, *c as usize, *w) != Some(true) {
                    pc = *to as usize;
                }
            }
            Instr::SaveFrame { ranges } => {
                let saved: Vec<(u32, Vec<u64>)> =
                    ranges.iter().map(|&(lo, n)| (lo, m[lo as usize..(lo + n) as usize].to_vec())).collect();
                frames.push(Frame { saved, ret: 0, dsts: Box::new([]) });
                if frames.len() > 100_000 {
                    return Err("constant function recursion too deep".into());
                }
            }
            Instr::CallSub { entry, dsts } => {
                if let Some(f) = frames.last_mut() {
                    f.ret = pc as u32;
                    f.dsts = dsts.clone();
                }
                pc = *entry as usize;
            }
            Instr::RetSub { srcs } => {
                let Some(f) = frames.pop() else { break };
                let vals: Vec<Vec<u64>> = srcs.iter().map(|&(s, n)| m[s as usize..(s + n) as usize].to_vec()).collect();
                for (lo, v) in &f.saved {
                    m[*lo as usize..*lo as usize + v.len()].copy_from_slice(v);
                }
                for (d, v) in f.dsts.iter().zip(&vals) {
                    m[*d as usize..*d as usize + v.len()].copy_from_slice(v);
                }
                pc = f.ret as usize;
            }
            Instr::Halt => break,
            Instr::Reset { d, s, n } => m.copy_within(*s as usize..(*s + *n) as usize, *d as usize),
            Instr::Store { t, s, mode: StoreMode::Blocking } => {
                let s = *s as usize;
                match *t {
                    Target::Whole { sig } => {
                        let r = &sigs[sig as usize];
                        ops::copy(m, r.slot as usize, s, r.width);
                    }
                    Target::Part { sig, lsb, w } => {
                        let r = &sigs[sig as usize];
                        let (n, ns) = (nw(r.width), nw(w));
                        for p in 0..2 {
                            let mut i = 0;
                            while i < w {
                                let len = (w - i).min(64);
                                let v = ops::get_bits(m, s + p * ns, i, len);
                                ops::set_bits(m, r.slot as usize + p * n, lsb + i, len, v);
                                i += len;
                            }
                        }
                    }
                    Target::DynPart { sig, ix, w } => {
                        let r = &sigs[sig as usize];
                        if let Some(off) = index(m, &ix) {
                            let (n, ns) = (nw(r.width), nw(w));
                            for i in 0..w as i64 {
                                let dst = off + i;
                                if dst < 0 || dst >= r.width as i64 {
                                    continue;
                                }
                                for p in 0..2 {
                                    let v = ops::get_bits(m, s + p * ns, i as u32, 1);
                                    ops::set_bits(m, r.slot as usize + p * n, dst as u32, 1, v);
                                }
                            }
                        }
                    }
                    Target::ElemK { sig, e } => {
                        let r = &sigs[sig as usize];
                        let n = 2 * nw(r.width);
                        ops::copy(m, r.slot as usize + e as usize * n, s, r.width);
                    }
                    Target::Elem { sig, ix } => {
                        let r = &sigs[sig as usize];
                        if let Some(e) = index(m, &ix) {
                            if e >= 0 && e < r.depth as i64 {
                                let n = 2 * nw(r.width);
                                ops::copy(m, r.slot as usize + e as usize * n, s, r.width);
                            }
                        }
                    }
                    _ => return Err("unsupported assignment in constant function".into()),
                }
            }
            // (IEEE 1364-2005 10.4.5: system tasks are ignored in constant functions)
            Instr::Sys(t) if matches!(**t, SysTask::Display { .. } | SysTask::Finish { .. }) => {}
            // (no fork branches: nothing to give up memory to)
            Instr::Evict { .. } => {}
            _ => return Err("not a constant expression".into()),
        }
    }
    Ok(())
}

/// Ranks of the processes that can be evaluated in the combinational settle queue: level-sensitive
/// processes whose only suspension is one `Wait` (assigns, always @*, always_comb, ...). A process
/// gets a rank above every ranked process that writes a signal it reads. Processes in loops (and
/// everything else) get NONE and are scheduled through the normal active queue.
fn comb_ranks(prog: &Program) -> Vec<u32> {
    comb_graph(prog).0
}

/// (ranks, combinational successors of each eligible process, eligibility)
pub(crate) fn comb_graph(prog: &Program) -> (Vec<u32>, Vec<Vec<u32>>, Vec<bool>) {
    let n = prog.procs.len();
    let mut eligible = vec![false; n];
    // reads and writes are (signal, array element or NONE = whole signal); an alias of an array
    // element counts as that element
    let norm = |s: u32, e: u32| -> (u32, u32) {
        match prog.signals[s as usize].alias_of {
            Some(ae) if e == NONE => ae,
            _ => (s, e),
        }
    };
    let mut reads: Vec<Vec<(u32, u32)>> = vec![Vec::new(); n];
    for c in &prog.ctls {
        if c.proc == NONE || c.proc == UNIT_PROC {
            continue;
        }
        reads[c.proc as usize].extend(c.triggers.iter().map(|t| norm(t.0, t.2)));
    }
    let mut level = vec![true; n];
    for c in &prog.ctls {
        if c.proc != NONE && c.proc != UNIT_PROC && c.triggers.iter().any(|t| t.1 != Edge::Any) {
            level[c.proc as usize] = false;
        }
    }
    let mut writes: Vec<Vec<(u32, u32)>> = vec![Vec::new(); n];
    for (i, p) in prog.procs.iter().enumerate() {
        if p.class != ProcClass::Normal || !level[i] {
            continue;
        }
        let mut waits = 0;
        let mut ok = true;
        for ins in &p.code {
            match ins {
                Instr::Wait { .. } => waits += 1,
                // (a shared subroutine's stores are not seen here)
                Instr::Delay { .. } | Instr::Halt | Instr::Proc { .. } | Instr::Ev { .. } | Instr::WaitFork | Instr::CallUnit { .. } => ok = false,
                Instr::Sys(t) if matches!(**t, SysTask::Finish { .. } | SysTask::Monitor { .. } | SysTask::Strobe { .. }) => {
                    ok = false
                }
                Instr::Store { t, mode, .. } => {
                    if matches!(mode, StoreMode::NbaDelay(_)) {
                        ok = false;
                    }
                    let w = match t {
                        Target::ElemK { sig, e } => (*sig, *e),
                        Target::Whole { sig }
                        | Target::Part { sig, .. }
                        | Target::DynPart { sig, .. }
                        | Target::Elem { sig, .. }
                        | Target::ElemPart { sig, .. }
                        | Target::ElemDynPart { sig, .. } => (*sig, NONE),
                    };
                    writes[i].push(norm(w.0, w.1));
                }
                _ => {}
            }
        }
        // (a fused group waits twice on its control: still evaluated in the settle, before
        // the processes reading what it writes)
        eligible[i] = ok && (waits == 1 || (p.fused && waits == 2));
    }
    // signal -> eligible readers
    let mut readers: Vec<Vec<(u32, u32)>> = vec![Vec::new(); prog.signals.len()];
    for i in 0..n {
        if eligible[i] {
            for &(s, e) in &reads[i] {
                readers[s as usize].push((i as u32, e));
            }
        }
    }
    // edges between eligible processes (Kahn's algorithm, longest path)
    let mut succ: Vec<Vec<u32>> = vec![Vec::new(); n];
    let mut indeg = vec![0u32; n];
    for i in 0..n {
        if !eligible[i] {
            continue;
        }
        let mut targets: Vec<u32> = Vec::new();
        for &(s, we) in &writes[i] {
            for &(r, re) in &readers[s as usize] {
                let overlap = we == NONE || re == NONE || we == re;
                if overlap && r as usize != i {
                    targets.push(r);
                }
            }
        }
        targets.sort_unstable();
        targets.dedup();
        for &t in &targets {
            indeg[t as usize] += 1;
        }
        succ[i] = targets;
    }
    let mut rank = vec![NONE; n];
    let mut ready: Vec<u32> = (0..n as u32).filter(|&i| eligible[i as usize] && indeg[i as usize] == 0).collect();
    for &i in &ready {
        rank[i as usize] = 0;
    }
    while let Some(i) = ready.pop() {
        let next = rank[i as usize] + 1;
        for &t in &succ[i as usize] {
            let t = t as usize;
            if rank[t] == NONE || rank[t] < next {
                rank[t] = next;
            }
            indeg[t] -= 1;
            if indeg[t] == 0 {
                ready.push(t as u32);
            }
        }
    }
    // processes left with indegree > 0 are in (or behind) a loop: schedule them normally
    for i in 0..n {
        if eligible[i] && indeg[i] > 0 {
            rank[i] = NONE;
        }
    }
    (rank, succ, eligible)
}

// ---------------------------------------------------------------------------------------------
// callbacks from JIT-compiled code

/// JIT callback: a change of `sig` (`old`: the two-bit code of its old bit 0).
#[cfg(feature = "jit")]
unsafe extern "C" fn cb_notify(sim: *mut Sim, sig: u32, old: u32) {
    (*sim).notify(sig, old as u8);
}

/// JIT callback: a ≤64-bit NBA of a whole signal.
#[cfg(feature = "jit")]
unsafe extern "C" fn cb_nba(sim: *mut Sim, sig: u32, slot: u32, a: u64, b: u64) {
    (*sim).push_small(sig, slot, a, b);
}

/// JIT callback: a blocking store of a ≤64-bit array element.
#[cfg(feature = "jit")]
unsafe extern "C" fn cb_store_elem(sim: *mut Sim, sig: u32, ea: u64, eb: u64, a: u64, b: u64) {
    (*sim).store_elem(sig, ea, eb, a, b);
}

/// JIT callback: a blocking store of bits of a ≤64-bit array element (`lw`: lsb | width << 8).
#[cfg(feature = "jit")]
unsafe extern "C" fn cb_store_elem_part(sim: *mut Sim, sig: u32, ea: u64, eb: u64, lw: u32, a: u64, b: u64) {
    (*sim).store_elem_part(sig, ea, eb, lw as u8, (lw >> 8) as u8, a, b);
}

/// JIT callback: an NBA of a ≤64-bit array element.
#[cfg(feature = "jit")]
unsafe extern "C" fn cb_nba_elem(sim: *mut Sim, sig: u32, ea: u64, eb: u64, a: u64, b: u64) {
    (*sim).nba_elem(sig, ea, eb, a, b);
}

/// JIT callback: a blocking store of ≤64 bits of a wide signal (`lw`: width | lsb << 8).
#[cfg(feature = "jit")]
unsafe extern "C" fn cb_store_part_wide(sim: *mut Sim, sig: u32, slot: u32, lw: u32, n: u32, a: u64, b: u64) {
    (*sim).store_part_wide(sig, slot, lw >> 8, lw as u8, n as u8, a, b);
}

/// JIT callback: an NBA of a wide whole signal.
#[cfg(feature = "jit")]
unsafe extern "C" fn cb_nba_wide(sim: *mut Sim, sig: u32, s: u32, w: u32) {
    let sim = &mut *sim;
    let s = s as usize;
    let n = 2 * nw(w);
    let off = sim.nba_vals.len() as u32;
    sim.nba_vals.extend_from_slice(&sim.mem[s..s + n]);
    sim.push_generic(Nba { sig, res: Res::Whole, off, sw: w });
}

/// JIT callback: run the generic instruction at `pc` of process `p`; returns the next pc, or
/// u64::MAX when the process suspended.
#[cfg(feature = "jit")]
unsafe extern "C" fn cb_gen(sim: *mut Sim, p: u32, pc: u32) -> u64 {
    let sim = &mut *sim;
    let code: &Code = &*Rc::as_ptr(&sim.code);
    let ins = &code.orig[sim.def(p) as usize][pc as usize];
    let mut npc = pc as usize + 1;
    if sim.exec_gen(p, ins, &mut npc) {
        u64::MAX
    } else {
        npc as u64
    }
}

/// JIT callback: process `p` is delayed by the ticks at slot `s`, continuing at `pc`.
#[cfg(feature = "jit")]
#[cfg(feature = "jit")]
unsafe extern "C" fn cb_delay(sim: *mut Sim, p: u32, s: u32, pc: u32) {
    let sim = &mut *sim;
    let s = s as usize;
    let d = if sim.mem[s + 1] == 0 { sim.mem[s] } else { 0 };
    sim.delay(p, d);
    sim.procs[p as usize].pc = pc;
}

/// JIT callback: process `p` ends at `pc` (`Instr::Halt`).
#[cfg(feature = "jit")]
unsafe extern "C" fn cb_halt(sim: *mut Sim, p: u32, pc: u32) {
    let sim = &mut *sim;
    let pr = &mut sim.procs[p as usize];
    pr.pc = pc;
    pr.wait = NONE;
    sim.proc_done(p);
}

/// Convert a plusarg value for $value$plusargs.
/// An open file: a writer, or the whole contents of a file opened for reading.
enum FileH {
    /// a file opened for writing
    W(BufWriter<std::fs::File>),
    /// a file opened for reading
    R {
        /// its contents
        data: Vec<u8>,
        /// the read position
        pos: usize,
        /// a read went past the end
        eof: bool,
    },
}

/// $fscanf/$sscanf over `inp` from `*pos`. Returns the number of conversions assigned, or -1
/// when the input ends before the first one.
/// `out`, `who`: where and as which call (`file:line: $fscanf()`) to warn about input that
/// ends inside a %u / %z value.
/// `strs`: the characters for the `string` variables among `outs` (slot, text).
#[allow(clippy::too_many_arguments)]
fn scan(m: &mut [u64], inp: &[u8], pos: &mut usize, eof: &mut bool, fmt: &str, outs: &[ScanOut], strs: &mut Vec<(u32, Vec<u8>)>, scope: &str, out: &mut dyn Write, who: &str) -> i32 {
    for o in outs {
        m[o.ok as usize] = 0;
        m[o.ok as usize + 1] = 0;
    }
    let f = fmt.as_bytes();
    let (mut fi, mut n, mut oi) = (0usize, 0i32, 0usize);
    let ws = |c: u8| c.is_ascii_whitespace();
    let at_end = |p: usize, eof: &mut bool| {
        if p >= inp.len() {
            *eof = true;
            true
        } else {
            false
        }
    };
    let mut ret_eof = false;
    let pos0 = *pos;
    while fi < f.len() {
        let c = f[fi];
        if ws(c) {
            while fi < f.len() && ws(f[fi]) {
                fi += 1;
            }
            while *pos < inp.len() && ws(inp[*pos]) {
                *pos += 1;
            }
            continue;
        }
        if c != b'%' || f.get(fi + 1) == Some(&b'%') {
            if c == b'%' {
                fi += 1;
            }
            if at_end(*pos, eof) {
                ret_eof = n == 0 && *pos == pos0;
                break;
            }
            if inp[*pos] != c {
                break;
            }
            *pos += 1;
            fi += 1;
            continue;
        }
        // a conversion: %[*][width]conv
        fi += 1;
        let skip = f.get(fi) == Some(&b'*');
        if skip {
            fi += 1;
        }
        let mut width = 0usize;
        while fi < f.len() && f[fi].is_ascii_digit() {
            width = width * 10 + (f[fi] - b'0') as usize;
            fi += 1;
        }
        let Some(&conv) = f.get(fi) else { break };
        fi += 1;
        let conv = conv.to_ascii_lowercase();
        let width = if width == 0 { usize::MAX } else { width };
        if conv == b'm' {
            if !skip {
                if let Some(o) = outs.get(oi) {
                    string_to_bits(m, o.val as usize, o.w, scope.as_bytes());
                    m[o.ok as usize] = 1;
                    oi += 1;
                    n += 1;
                }
            }
            continue;
        }
        // %u / %z (IEEE 1800 21.3.4.3): binary 32-bit words, as $fwrite writes them
        if conv == b'u' || conv == b'z' {
            // (a field width is the number of bits, also of a skipped value)
            let w = match width {
                usize::MAX => outs.get(oi).filter(|_| !skip).map(|o| if o.real { 64 } else { o.w }).unwrap_or(32),
                k => k as u32,
            };
            let need = w.div_ceil(32) as usize * if conv == b'z' { 8 } else { 4 };
            let have = inp.len().saturating_sub(*pos);
            if have < need {
                if have > 0 {
                    let _ = writeln!(out, "WARNING: {who} only found {have} of {need} bytes needed by %{} format code.", conv as char);
                    *pos = inp.len();
                }
                *eof = true;
                ret_eof = n == 0;
                break;
            }
            let bytes = &inp[*pos..*pos + need];
            *pos += need;
            if skip {
                continue;
            }
            let Some(o) = outs.get(oi) else { break };
            oi += 1;
            // the variable gets the bits that fit in it (and those read: the rest are 0)
            let (d, ow) = (o.val as usize, if o.real { 64 } else { o.w });
            let nwords = nw(ow);
            for i in 0..2 * nwords {
                m[d + i] = 0;
            }
            let word = |k: usize| u32::from_le_bytes(bytes[4 * k..4 * k + 4].try_into().unwrap()) as u64;
            let bits = w.min(ow);
            for k in 0..bits.div_ceil(32) as usize {
                let (a, b) = if conv == b'z' { (word(2 * k), word(2 * k + 1)) } else { (word(k), 0) };
                m[d + k / 2] |= a << (32 * (k % 2));
                m[d + nwords + k / 2] |= b << (32 * (k % 2));
            }
            let top = (bits - 1) / 64;
            for k in top as usize..nwords {
                let keep = if k == top as usize && bits % 64 != 0 { ops::mask(bits % 64) } else if k == top as usize { !0 } else { 0 };
                m[d + k] &= keep;
                m[d + nwords + k] &= keep;
            }
            m[o.ok as usize] = 1;
            n += 1;
            continue;
        }
        if conv != b'c' {
            while *pos < inp.len() && ws(inp[*pos]) {
                *pos += 1;
            }
        }
        if at_end(*pos, eof) {
            ret_eof = n == 0 && *pos == pos0;
            break;
        }
        let start = *pos;
        let take = |pos: &mut usize, ok: &dyn Fn(usize, u8) -> bool| {
            while *pos < inp.len() && *pos - start < width && ok(*pos - start, inp[*pos]) {
                *pos += 1;
            }
        };
        match conv {
            b'c' => *pos += 1,
            b's' => take(pos, &|_, c| !ws(c)),
            b'd' => {
                let first = inp[start];
                if matches!(first, b'x' | b'X' | b'z' | b'Z' | b'?') {
                    *pos += 1;
                } else {
                    take(pos, &|i, c| c.is_ascii_digit() || c == b'_' || (i == 0 && (c == b'-' || c == b'+')));
                }
            }
            b'b' => take(pos, &|_, c| matches!(c, b'0' | b'1' | b'x' | b'X' | b'z' | b'Z' | b'?' | b'_')),
            b'o' => take(pos, &|_, c| matches!(c, b'0'..=b'7' | b'x' | b'X' | b'z' | b'Z' | b'?' | b'_')),
            b'h' | b'x' => take(pos, &|_, c| c.is_ascii_hexdigit() || matches!(c, b'x' | b'X' | b'z' | b'Z' | b'?' | b'_')),
            b'e' | b'f' | b'g' | b't' => {
                // [+-]digits[.digits][e[+-]digits]
                take(pos, &|_, c| c.is_ascii_digit() || matches!(c, b'+' | b'-' | b'.' | b'e' | b'E'));
            }
            _ => break,
        }
        let tok = &inp[start..*pos];
        let digits = tok.iter().any(|c| c.is_ascii_alphanumeric() || *c == b'?') || conv == b'c';
        if !digits {
            *pos = start;
            break;
        }
        if skip {
            continue;
        }
        let Some(o) = outs.get(oi) else { break };
        oi += 1;
        let text = String::from_utf8_lossy(tok).into_owned();
        let d = o.val as usize;
        if o.str {
            // (IEEE 1800-2017 21.3.4.3: %s and %c read characters into a string)
            if !matches!(conv, b's' | b'c') {
                let _ = writeln!(out, "ERROR: {who}: a %{} conversion into a string variable is not supported", conv as char);
                break;
            }
            strs.push((o.val, tok.to_vec()));
            m[o.ok as usize] = 1;
            n += 1;
            continue;
        }
        match conv {
            b'c' => {
                if o.real {
                    ops::wr_real(m, d, tok[0] as f64);
                } else {
                    string_to_bits(m, d, o.w, tok);
                }
            }
            b's' => string_to_bits(m, d, o.w, tok),
            b'e' | b'f' | b'g' | b't' => {
                // the longest prefix that parses as a number
                let v = (1..=text.len()).rev().find_map(|k| text[..k].parse::<f64>().ok()).unwrap_or(0.0);
                if o.real {
                    ops::wr_real(m, d, v);
                } else {
                    ops::real_to_int(m, d, o.w, v);
                }
            }
            _ => {
                let radix = match conv {
                    b'b' => 1,
                    b'o' => 3,
                    b'h' | b'x' => 4,
                    _ => 0,
                };
                let text = text.replace('_', "");
                if o.real {
                    let v = if radix == 0 {
                        text.parse::<f64>().unwrap_or(0.0)
                    } else {
                        u64::from_str_radix(&text, 1 << radix).map(|v| v as f64).unwrap_or(0.0)
                    };
                    ops::wr_real(m, d, v);
                } else {
                    scan_int(m, d, o.w, radix, &text);
                }
            }
        }
        m[o.ok as usize] = 1;
        n += 1;
    }
    if ret_eof {
        -1
    } else {
        n
    }
}

/// An integer read by $scanf into the `w`-bit value at `d`: `bits` per digit (1, 3, 4), or
/// decimal (0). x/z digits set the unknown bits.
fn scan_int(m: &mut [u64], d: usize, w: u32, bits: u32, text: &str) {
    let n = nw(w);
    for i in 0..2 * n {
        m[d + i] = 0;
    }
    let set = |m: &mut [u64], bit: u32, a: bool, b: bool| {
        if bit < w {
            let (wi, sh) = ((bit / 64) as usize, bit % 64);
            m[d + wi] |= (a as u64) << sh;
            m[d + n + wi] |= (b as u64) << sh;
        }
    };
    if bits == 0 {
        let first = text.bytes().next().unwrap_or(b'0');
        if matches!(first, b'x' | b'X' | b'z' | b'Z' | b'?') {
            let z = first != b'x' && first != b'X';
            for bit in 0..w {
                set(m, bit, !z, true);
            }
            return;
        }
        let (neg, digits) = match text.strip_prefix('-') {
            Some(r) => (true, r),
            None => (false, text.strip_prefix('+').unwrap_or(text)),
        };
        // multiply-add over the value words
        for c in digits.bytes() {
            let mut carry = (c - b'0') as u128;
            for i in 0..n {
                let v = m[d + i] as u128 * 10 + carry;
                m[d + i] = v as u64;
                carry = v >> 64;
            }
        }
        if neg {
            let mut carry = 1u128;
            for i in 0..n {
                let v = (!m[d + i]) as u128 + carry;
                m[d + i] = v as u64;
                carry = v >> 64;
            }
        }
        m[d + n - 1] &= ops::mask(if w.is_multiple_of(64) { 64 } else { w % 64 });
        return;
    }
    for (k, c) in text.bytes().rev().enumerate() {
        let (a, b) = match c {
            b'x' | b'X' => (u32::MAX, u32::MAX),
            b'z' | b'Z' | b'?' => (0, u32::MAX),
            _ => ((c as char).to_digit(16).unwrap_or(0), 0),
        };
        for j in 0..bits {
            set(m, k as u32 * bits + j, a >> j & 1 != 0, b >> j & 1 != 0);
        }
    }
}

/// `$value$plusargs`: convert `text` by `conv` into the destination at `d`.
fn plusarg_value(m: &mut [u64], d: usize, w: u32, real: bool, conv: char, text: &str) {
    let text = text.trim();
    match conv {
        'f' | 'e' | 'g' => {
            // the longest prefix that is a real number (`9.825units` -> 9.825)
            let v = (1..=text.len()).rev().filter(|&k| text.is_char_boundary(k)).find_map(|k| text[..k].parse::<f64>().ok()).unwrap_or(0.0);
            if real {
                ops::wr_real(m, d, v);
            } else {
                ops::real_to_int(m, d, w, v);
            }
        }
        's' => string_to_bits(m, d, w, text.as_bytes()),
        _ => {
            let radix = match conv {
                'h' | 'x' => 16,
                'o' => 8,
                'b' => 2,
                _ => 10,
            };
            if real {
                // (an integer into a real variable; x and z bits read as 0)
                let n = nw(w.max(64));
                let mut tmp = vec![0u64; 2 * n];
                int_text_bits(&mut tmp, 0, 64, radix, text);
                let v = if tmp[n] != 0 { 0.0 } else { tmp[0] as i64 as f64 };
                ops::wr_real(m, d, v);
            } else {
                int_text_bits(m, d, w, radix, text);
            }
        }
    }
}

/// An integer in text (`_` separators, a leading `-`; x/z digits in binary, octal and hex,
/// a lone x or z in decimal) as a w-bit value; text that is no number gives x.
fn int_text_bits(m: &mut [u64], d: usize, w: u32, radix: u32, text: &str) {
    let n = nw(w);
    let (neg, digits) = match text.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, text),
    };
    let digits: Vec<char> = digits.chars().filter(|&c| c != '_').collect();
    let mut a = vec![0u64; n];
    let mut b = vec![0u64; n];
    let all = |v: &mut Vec<u64>| {
        for x in v.iter_mut() {
            *x = !0;
        }
    };
    let ok = !digits.is_empty();
    let mut bad = !ok;
    if radix == 10 {
        match digits.as_slice() {
            ['x' | 'X'] => {
                all(&mut a);
                all(&mut b);
            }
            ['z' | 'Z' | '?'] => all(&mut b),
            _ => {
                for &c in &digits {
                    let Some(v) = c.to_digit(10) else {
                        bad = true;
                        break;
                    };
                    // a = a * 10 + v
                    let mut carry = v as u128;
                    for x in a.iter_mut() {
                        let t = *x as u128 * 10 + carry;
                        *x = t as u64;
                        carry = t >> 64;
                    }
                }
            }
        }
    } else {
        let bits = radix.trailing_zeros();
        for &c in &digits {
            // shift left by one digit
            for v in [&mut a, &mut b] {
                for k in (0..n).rev() {
                    let lo = if k > 0 { v[k - 1] >> (64 - bits) } else { 0 };
                    v[k] = (v[k] << bits) | lo;
                }
            }
            let mask = (1u64 << bits) - 1;
            match c {
                'x' | 'X' => {
                    a[0] |= mask;
                    b[0] |= mask;
                }
                'z' | 'Z' | '?' => b[0] |= mask,
                _ => match c.to_digit(radix) {
                    Some(v) => a[0] |= v as u64,
                    None => {
                        bad = true;
                        break;
                    }
                },
            }
        }
    }
    if bad {
        all(&mut a);
        all(&mut b);
    } else if neg && b.iter().all(|&x| x == 0) {
        // two's complement
        let mut carry = 1u128;
        for x in a.iter_mut() {
            let t = (!*x) as u128 + carry;
            *x = t as u64;
            carry = t >> 64;
        }
    }
    // the top word keeps only the bits of the width
    let top = if w.is_multiple_of(64) { !0 } else { ops::mask(w % 64) };
    a[n - 1] &= top;
    b[n - 1] &= top;
    m[d..d + n].copy_from_slice(&a);
    m[d + n..d + 2 * n].copy_from_slice(&b);
}

/// $fread of one w-bit value at `d`: up to ceil(w/8) bytes of `src`, the first one the most
/// significant (of a whole number of bytes, truncated to w bits); bits no byte reaches keep
/// their value. Returns the number of bytes used.
fn fread_bits(m: &mut [u64], d: usize, w: u32, src: &[u8]) -> usize {
    let n = nw(w);
    let bytes = w.div_ceil(8) as usize;
    let got = bytes.min(src.len());
    for (k, &byte) in src[..got].iter().enumerate() {
        // the bits of byte k: [top - 8, top) of the byte-aligned value
        let top = 8 * (bytes - k) as u32;
        for j in 0..8 {
            let bit = top - 8 + j;
            if bit >= w {
                continue;
            }
            let (i, s) = ((bit / 64) as usize, bit % 64);
            m[d + i] = (m[d + i] & !(1 << s)) | (((byte as u64 >> j) & 1) << s);
            m[d + n + i] &= !(1 << s);
        }
    }
    got
}

/// Store a string as Verilog characters (last character in the low byte) in a w-bit value.
fn string_to_bits(m: &mut [u64], d: usize, w: u32, s: &[u8]) {
    let n = nw(w);
    for i in 0..2 * n {
        m[d + i] = 0;
    }
    // (as any vector truncated to w bits: a character that only partly fits keeps its low bits)
    for (k, &b) in s.iter().rev().enumerate() {
        let bit = 8 * k as u32;
        if bit >= w {
            break;
        }
        let b = b as u64 & ops::mask((w - bit).min(8));
        m[d + (bit / 64) as usize] |= b << (bit % 64);
        if bit % 64 > 56 {
            m[d + (bit / 64) as usize + 1] |= b >> (64 - bit % 64);
        }
    }
}

/// Edge groups: clocked processes of the form `top: Wait ctl; body; Jmp top` (no other
/// suspension) with identical event-control triggers. When the triggers fire, all members run in
/// process order as one activation, which is the order they would have been woken in. Returns
/// the groups (their member processes) and the group of each process (or NONE).
fn edge_groups(prog: &Program, ranks: &[u32]) -> (Vec<Vec<u32>>, Vec<u32>) {
    let n = prog.procs.len();
    let waits = unit_waits(prog);
    let mut by_trig: HashMap<Vec<Trigger>, Vec<u32>> = HashMap::new();
    let mut order: Vec<Vec<Trigger>> = Vec::new();
    for p in 0..n {
        let pd = &prog.procs[p];
        if pd.class != ProcClass::Normal || ranks[p] != NONE || pd.code.len() < 2 {
            continue;
        }
        let ctl = match (&pd.code[0], &pd.code[pd.code.len() - 1]) {
            (Instr::Wait { ctl }, Instr::Jmp { to: 0 }) => *ctl,
            _ => continue,
        };
        let simple = pd.code[1..].iter().all(|i| match i {
            Instr::Wait { .. } | Instr::Delay { .. } | Instr::Halt => false,
            Instr::CallUnit { unit, .. } => !waits[*unit as usize],
            _ => true,
        });
        let c = &prog.ctls[ctl as usize];
        if !simple || c.triggers.is_empty() || c.triggers.iter().all(|t| t.1 == Edge::Any) {
            continue;
        }
        let e = by_trig.entry(c.triggers.clone()).or_default();
        if e.is_empty() {
            order.push(c.triggers.clone());
        }
        e.push(p as u32);
    }
    let mut groups = Vec::new();
    let mut group_of = vec![NONE; n];
    for key in order {
        let members = by_trig.remove(&key).unwrap();
        if members.len() < 2 {
            continue;
        }
        let g = groups.len() as u32;
        for &m in &members {
            group_of[m as usize] = g;
        }
        groups.push(members);
    }
    (groups, group_of)
}

/// A pending inertial update of a continuous assignment with a delay.
struct PendingInertial {
    /// its generation (`Sim::inertial_seq` when it was scheduled)
    gen: u32,
    /// the value it writes
    val: Box<[u64]>,
}

/// `FX_GENSTATS`: prints the signals that more than 50 event controls wait on, with the
/// processes that wait (most frequent names first) and the edges.
fn report_fanout(prog: &Program) {
    /// The waiters of one signal.
    #[derive(Default)]
    struct Fanout {
        /// processes waiting (with repeats)
        procs: Vec<u32>,
        /// event controls waiting
        ctls: u32,
        /// waits on any change, posedge and negedge
        edges: [u32; 3],
    }
    let mut per: HashMap<u32, Fanout> = HashMap::new();
    for c in &prog.ctls {
        for &(sig, edge, _) in &c.triggers {
            let f = per.entry(sig).or_default();
            f.procs.push(c.proc);
            f.ctls += 1;
            f.edges[edge as usize] += 1;
        }
    }
    for (sig, mut f) in per {
        if f.ctls > 50 {
            f.procs.sort_unstable();
            f.procs.dedup();
            let mut names: HashMap<&str, u32> = HashMap::new();
            for pd in f.procs.iter().filter_map(|&p| prog.procs.get(p as usize)) {
                *names.entry(pd.name.as_str()).or_default() += 1;
            }
            let mut nv: Vec<_> = names.into_iter().collect();
            nv.sort_by_key(|x| std::cmp::Reverse(x.1));
            eprintln!("   {:?}", &nv[..nv.len().min(8)]);
            eprintln!("fan {} ctls {} procs {} any/pos/neg {:?}", prog.signals[sig as usize].name, f.ctls, f.procs.len(), f.edges);
        }
    }
}

/// Per shared subroutine: whether it can suspend (it waits, or calls one that can).
fn unit_waits(prog: &Program) -> Vec<bool> {
    let mut w: Vec<bool> = prog.units.iter().map(|u| u.code.iter().any(|i| matches!(i, Instr::Wait { .. } | Instr::Delay { .. } | Instr::Proc { .. }))).collect();
    loop {
        let mut changed = false;
        for (k, u) in prog.units.iter().enumerate() {
            if !w[k] && u.code.iter().any(|i| matches!(i, Instr::CallUnit { unit, .. } if w[*unit as usize])) {
                w[k] = true;
                changed = true;
            }
        }
        if !changed {
            return w;
        }
    }
}

/// Evaluate a UDP table: level rows first, then (for a changed input) edge rows. No matching row
/// gives x (combinational, or a sequential UDP whose inputs changed); otherwise the state stays.
fn udp_eval(t: &UdpTable, cur: &[u8], prev: &[u8], q: u8) -> u8 {
    let level_ok = |row: &UdpRow| row.ins.iter().zip(cur).all(|(s, &v)| s.edge || s.cur & v != 0);
    let state_ok = |row: &UdpRow| !t.sequential || row.state & q != 0;
    let result = |row: &UdpRow| -> u8 {
        match row.out {
            0 => UDP_0,
            1 => UDP_1,
            3 => q,
            _ => UDP_X,
        }
    };
    for row in &t.rows {
        if !row.has_edge && level_ok(row) && state_ok(row) {
            return result(row);
        }
    }
    let changed = cur.iter().zip(prev).any(|(a, b)| a != b);
    if t.sequential && changed {
        for row in &t.rows {
            if !row.has_edge || !state_ok(row) {
                continue;
            }
            let ok = row.ins.iter().enumerate().all(|(k, s)| {
                if s.edge {
                    prev[k] != cur[k] && s.prev & prev[k] != 0 && s.cur & cur[k] != 0
                } else {
                    s.cur & cur[k] != 0
                }
            });
            if ok {
                return result(row);
            }
        }
    }
    if t.sequential && !changed {
        q
    } else {
        UDP_X
    }
}

/// A queue or dynamic array on the heap: its elements' words, `2 * nw(w)` per element; an
/// associative array: its entries by key.
#[derive(Clone, Default)]
struct HObj {
    /// the elements (a queue or dynamic array), each `2 * nw(w)` words
    data: Vec<u64>,
    /// the entries of an associative array by key
    map: BTreeMap<AKey, Vec<u64>>,
    /// an associative array: the value of keys without an entry, if one was given
    dflt: Option<Vec<u64>>,
    /// a class object: its class (`Program::classes`)
    class: u32,
    /// a class object: the state of its random number generator (IEEE 1800-2017 18.14.1)
    rng: i32,
    /// a class object: the values the current cycle of each `randc` property has given
    randc: HashMap<u32, HashSet<u64>>,
}

/// An event object (`Instr::Ev`).
#[derive(Default)]
struct EvObj {
    /// the time of the last trigger (`.triggered`)
    trig: Option<u64>,
    /// the processes waiting for it: (process, its `ProcRt::wseq` when it started waiting);
    /// one woken otherwise (or waiting again since) has another `wseq`
    waiters: Vec<(u32, u64)>,
}

/// A stochastic queue (IEEE 1364-2005 17.6) and its statistics, times in ticks.
#[derive(Default)]
struct StochQueue {
    /// a LIFO queue (else FIFO)
    lifo: bool,
    /// the most jobs it holds
    max: usize,
    /// (job_id, inform_id, time added)
    jobs: VecDeque<(i32, i32, u64)>,
    /// the most jobs it has held
    max_seen: usize,
    /// when the last job was added
    last_add: Option<u64>,
    /// the sum of the times between additions
    arrival_sum: u64,
    /// the number of those times
    arrivals: u64,
    /// the shortest wait of a removed job
    min_wait: Option<u64>,
    /// the sum of the waits of the removed jobs
    wait_sum: u64,
    /// the number of removed jobs
    removed: u64,
}

/// A key of an associative array (integer keys in numeric order, strings lexicographic).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum AKey {
    /// an integer key (up to 64 bits, signed or not)
    Int(i128),
    /// a string key
    Str(Rc<[u8]>),
    /// an integer key wider than 64 bits, or a value key without arrays (`akey`)
    Wide(Rc<[u64]>),
    /// a value key with array members
    Value(Rc<ValKey>),
}

/// A key of an associative array that is a value with array members (`KeyKind::Value`).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ValKey {
    /// the value's words (2-state), the array handles 0
    words: Vec<u64>,
    /// the contents of each array member (`Program::key_layouts` order): the elements of a
    /// queue or dynamic array, the entries of an associative array
    arrs: Vec<ArrContents>,
}

/// The contents of an array in a `ValKey`: the elements of a queue or dynamic array, the
/// entries of an associative array.
type ArrContents = (Vec<u64>, BTreeMap<AKey, Vec<u64>>);
