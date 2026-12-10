//! The event scheduler (IEEE 1364 stratified regions) and the bytecode interpreter.

use crate::fast::{self, Op};
use crate::ops;
use crate::history::History;
use crate::vcd::Vcd;
use crate::*;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::{BufWriter, Write};
use std::rc::Rc;

mod sched;
mod exec;
mod unit;
mod heap;
mod systask;
mod dist;
mod foreign;
mod vpi;
pub(crate) use vpi::{vpi_sim, VpiPut, VpiWhen};
pub use foreign::{fx_dpi_export, svAckDisabledState, svIsDisabledState};
mod sparse;

pub(crate) use sched::comb_graph;
use self::{dist::*, sched::*, unit::*};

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

/// A suspended process: it does not run until it is resumed. (A process that can get its
/// own handle calls a shared unit that may suspend: it is never in an edge group or the
/// combinational settle.)
#[derive(Clone, Copy)]
struct Susp {
    /// the incarnation that was suspended
    gen: u32,
    /// the event control it was waiting on, parked (its `wait` is `PARKED` meanwhile, so
    /// that nothing wakes it), or NONE
    wait: u32,
    /// it was woken (or suspended itself) while suspended: it runs when resumed
    held: bool,
}

/// `ProcRt::wait` of a suspended process that was waiting: no event control has this id.
const PARKED: u32 = 0x8000_0000;

/// Process state. `pc`, `wait` and `wseq` are written directly by JIT code (offsets 0, 4, 8).
#[derive(Clone, Copy)]
#[repr(C)]
struct ProcRt {
    /// next instruction to run
    pc: u32,
    /// the event control waited on (NONE: not waiting)
    wait: u32,
    /// when the process started waiting (Hot::wseq): waiters woken together run newest first
    /// (4.7: the order is open; the rule is fixed so runs repeat)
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
    /// a VPI callback (key) due at this time, in the region of its kind
    Vpi(u32, VpiWhen),
    /// a delayed write of foreign code (`vpi_put_value` with a transport delay)
    Put {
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
        /// the target: (signal, element (u32::MAX: none), lsb)
        key: (u32, u32, u32),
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
    /// how each process incarnation that a handle was made for ended (see `proc_handles`)
    proc_ends: HashMap<(u32, u32), u8>,
    /// process incarnations a handle was made for (`process::self()`) that have not ended:
    /// only their ends are recorded
    handed: HashSet<(u32, u32)>,
    /// processes awaiting another one's end (see `proc_handles`)
    awaiters: Vec<(u32, u32, u32, u32)>,
    /// suspended processes (`process::suspend`, IEEE 1800-2017 9.7)
    suspended: HashMap<u32, Susp>,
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
    /// per unit: the fork branches with captured variables (`ProcDef::capture`) whose frames
    /// overlap the unit's frame (a swap of the unit's frame evicts them first)
    unit_branches: Vec<Box<[u32]>>,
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
    /// the text of strings exported functions gave foreign code, alive until the outermost
    /// foreign call returns
    dpi_texts: Vec<std::ffi::CString>,
    /// imported tasks waiting inside exported tasks they called, by process
    dpi_tasks: HashMap<u32, Box<foreign::ForeignTask>>,
    /// processes suspended inside a shared subroutine: (generation, pc of the `CallUnit`,
    /// active calls)
    unit_susp: HashMap<u32, (u32, u32, Vec<UAct>)>,
    /// per event control of a shared subroutine (`UNIT_PROC`): the processes waiting on it
    unit_waiters: HashMap<u32, Vec<u32>>,
    /// per signal: the processes whose wait (process, control) a change of it ends, besides
    /// its fan-out (`Instr::WatchRef`); an entry whose process waits elsewhere is stale
    dyn_waiters: HashMap<u32, Vec<(u32, u32)>>,
    /// fork branches started inside a shared subroutine: the unit and activation whose
    /// frame they use (in memory while they run)
    ubinds: HashMap<u32, (u32, u64)>,
    /// per activation with bound branches: their number, and whether the call has ended
    /// (its frame is dropped when the last of them ends)
    unit_refs: HashMap<u64, (u32, bool)>,
    /// pending inertial (continuous-assignment delay) updates: target -> current generation
    /// and the pending value
    inertial: HashMap<(u32, u32, u32), PendingInertial>,
    /// generations of inertial updates (never reused: a stale update must not match)
    inertial_seq: u32,
    /// a $dumpvars block is due at the end of the current time step
    dump_pending: bool,
    /// a force store is writing (the mask does not apply)
    force_bypass: bool,
    /// for the next `apply`: the bits that keep their value (instead of the forced ones)
    keep_override: Option<Vec<u64>>,
    /// forced nets: the value their drivers give the forced bits (planes), which a release
    /// restores at once (10.6.2: a released net takes its drivers' value immediately)
    driven_shadow: HashMap<u32, Vec<u64>>,
    /// per group: run the members last to first next time
    group_rev: Vec<bool>,
    /// (array, element) -> virtual signal of that element
    elem_sig: HashMap<(u32, u32), u32>,
    /// the written pages of sparse arrays, by the array's slot (`sparse.rs`)
    sparse: HashMap<u32, sparse::Pages>,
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
    /// processes waiting for the Observed region of this time step (assertions giving the
    /// end points of sequences): (process, its generation)
    observed: Vec<(u32, u32)>,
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
    /// what `$dumpvars` named so far (None: not called; empty: everything)
    dump_items: Option<Vec<DumpItem>>,
    /// the VCD writer once `$dumpvars` ran
    vcd: Option<Vcd>,
    /// VCD dumping is on (`$dumpon` / `$dumpoff`)
    dumping: bool,
    /// signal changes are collected in `dirty` (dumping or recording history)
    track: bool,
    /// a VPI value-change callback watches some signal (`vpi`)
    vpi_on: bool,
    /// VPI callbacks wait to run in the active region (`vpi.changed`, `vpi.now`)
    vpi_pending: bool,
    /// the VPI callbacks the simulator calls
    vpi: vpi::VpiHooks,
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

impl Sim {
    /// A simulator for `prog`: fuses combinational processes, builds the fan-out tables and the
    /// edge groups, and lowers (and JIT-compiles) the code.
    pub fn new(mut prog: Program) -> Sim {
        if !prog.no_fuse {
            crate::fuse::fuse(&mut prog);
        }
        // (every instance is a scope foreign code may name, `svGetScopeFromName`)
        if crate::dpi::any_loaded() {
            let mut names: Vec<&String> = prog.cells.keys().collect();
            names.sort();
            for n in names {
                crate::dpi::scope_id(n);
            }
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
                // (a sparse array's elements have no memory of their own: the array wakes)
                if e != NONE && !prog.signals[sig as usize].sparse && !elem_sig.contains_key(&(sig, e)) {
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
                let sig = if e != NONE && !prog.signals[sig as usize].sparse { elem_sig[&(sig, e)] } else { sig };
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
            unit_branches: prog
                .units
                .iter()
                .map(|u| {
                    let overlaps = |f: &[(u32, u32)]| f.iter().any(|&(lo, n)| u.frame.iter().any(|&(ul, un)| lo < ul + un && ul < lo + n));
                    (0..prog.procs.len() as u32).filter(|&d| prog.procs[d as usize].capture && overlaps(&prog.procs[d as usize].frame)).collect()
                })
                .collect(),
            unit_saved: HashMap::new(),
            unit_saved_words: 0,
            unit_next: 0,
            unit_pending: Vec::new(),
            unit_chain: Vec::new(),
            dpi_texts: Vec::new(),
            dpi_tasks: HashMap::new(),
            unit_susp: HashMap::new(),
            unit_waiters: HashMap::new(),
            dyn_waiters: HashMap::new(),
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
            handed: HashSet::new(),
            awaiters: Vec::new(),
            suspended: HashMap::new(),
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
            sparse: HashMap::new(),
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
            observed: Vec::new(),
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
            dump_items: None,
            vcd: None,
            dumping: false,
            track: false,
            vpi_on: false,
            vpi_pending: false,
            vpi: Default::default(),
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
        // VPI: the libraries' startup routines, then cbEndOfCompile / cbStartOfSimulation
        if crate::dpi::any_loaded() {
            self.vpi_start();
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
            if !self.vpi.next.is_empty() {
                // (cbNextSimTime: before the events of the new time)
                let ks = std::mem::take(&mut self.vpi.next);
                self.vpi_fire(ks);
                if self.finished {
                    return RunState::Finished;
                }
            }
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
                    Fut::Vpi(k, w) => self.vpi_schedule(k, w, 0),
                    Fut::Put { sig, res, sw, val } => self.apply(sig, res, &val, sw),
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
        if !self.vpi.end_of_sim.is_empty() {
            let ks = std::mem::take(&mut self.vpi.end_of_sim);
            self.vpi_fire(ks);
        }
        if let (Some(v), true) = (&mut self.vcd, self.dumping) {
            v.end(self.time);
        }
        let finals: Vec<u32> =
            (0..self.procs.len() as u32).filter(|&p| self.procs[p as usize].class == ProcClass::Final).collect();
        self.finished = false;
        for p in finals {
            self.exec(p);
            // `$finish` in a final block: the others do not run (9.2.3 leaves it open)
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

    /// Whether a signal holds a `real` (its value word is the bit pattern of an f64).
    pub fn signal_is_real(&self, sig: u32) -> bool {
        self.prog.signals[sig as usize].real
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
            f.flush();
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

    /// Plusargs from the command line (without the leading '+').
    pub fn set_plusargs(&mut self, args: Vec<String>) {
        self.plusargs = args;
    }

    /// Run-time warnings start with their source location (`-pfileline=1`).
    pub fn set_fileline(&mut self, on: bool) {
        self.fileline = on;
    }

    /// `$finish` was called.
    pub fn finished(&self) -> bool {
        self.finished
    }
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

/// An open file: a writer, or the whole contents of a file opened for reading.
enum FileH {
    /// a file opened for writing
    W(BufWriter<std::fs::File>),
    /// a file opened for reading (and for writing with `r+`, `w+`, `a+`)
    R {
        /// its contents (with the writes of a file opened for both)
        data: Vec<u8>,
        /// the read (and write) position
        pos: usize,
        /// a read went past the end
        eof: bool,
        /// opened for writing too: the file the contents are written back to
        rw: Option<RwFile>,
    },
}

/// The file of a file opened for reading and writing; the contents are written back when
/// they changed (at a flush or close).
struct RwFile {
    /// the file
    file: std::fs::File,
    /// `a+`: every write goes to the end
    append: bool,
    /// written since the last write-back
    dirty: bool,
}

impl FileH {
    /// Write `s` (to a file open for writing; nothing for one open for reading only).
    fn write_bytes(&mut self, s: &[u8]) {
        match self {
            FileH::W(f) => {
                let _ = f.write_all(s);
            }
            FileH::R { data, pos, rw: Some(rw), .. } => {
                if rw.append {
                    *pos = data.len();
                }
                let end = *pos + s.len();
                if data.len() < end {
                    data.resize(end, 0);
                }
                data[*pos..end].copy_from_slice(s);
                *pos = end;
                rw.dirty = true;
            }
            FileH::R { .. } => {}
        }
    }

    /// Write out what is buffered.
    fn flush(&mut self) {
        match self {
            FileH::W(f) => {
                let _ = f.flush();
            }
            FileH::R { data, rw: Some(rw), .. } if rw.dirty => {
                use std::io::Seek;
                rw.dirty = false;
                let _ = rw.file.set_len(0);
                let _ = rw.file.rewind();
                let _ = rw.file.write_all(data);
            }
            FileH::R { .. } => {}
        }
    }
}

/// A pending inertial update of a continuous assignment with a delay.
struct PendingInertial {
    /// its generation (`Sim::inertial_seq` when it was scheduled)
    gen: u32,
    /// the value it writes
    val: Box<[u64]>,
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
    /// an array: the references to its elements (`HeapOp::Ref`, their objects)
    refs: Vec<usize>,
    /// a reference: the array object and the element it refers to (None: it has its own)
    link: Option<(usize, usize)>,
    /// a reference to bits of a signal (`Instr::SigRef`): the signal, the bits, their width
    sig: Option<(u32, Res, u32)>,
    /// a reference to an array element: the array variable a write through it changes
    /// (`Instr::RefHome`)
    home: Option<u32>,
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
