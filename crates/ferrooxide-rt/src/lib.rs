//! ferrooxide runtime: compiled program representation, 4-state ops, scheduler and VM.
//!
//! Value layout: a value of width `w` occupies `2*nw(w)` consecutive words of the flat memory:
//! `nw` words of aval followed by `nw` words of bval (VPI encoding: 00=0, 10=1, 01=Z, 11=X).
//! Bits above `w` in the top word are always zero in both planes.

pub mod assert;
pub mod dpi;
#[cfg(feature = "jit")]
mod dpi_tramp;
pub mod fast;
pub mod fmt;
pub mod fuse;
pub mod history;
#[cfg(feature = "jit")]
pub mod jit;
pub mod ops;
pub mod vcd;
pub mod vpi;
pub mod vm;

pub use vm::{RunState, Sim};

/// "No such id": no signal, process, element or control.
pub const NONE: u32 = u32::MAX;
/// The process of an event control in a shared subroutine (`EventCtl::proc`): whichever
/// process calls it waits there (a dynamic waiter).
pub const UNIT_PROC: u32 = NONE - 1;

/// The number of 64-bit words per plane of a `w`-bit value.
#[inline(always)]
pub fn nw(w: u32) -> usize {
    ((w as usize) + 63) >> 6
}

/// Mask for the top word of a `w`-bit value.
#[inline(always)]
pub fn tmask(w: u32) -> u64 {
    let r = w & 63;
    if r == 0 {
        !0
    } else {
        (1u64 << r) - 1
    }
}

/// Number of memory words for a `w`-bit value (both planes).
#[inline(always)]
pub fn words(w: u32) -> u32 {
    2 * nw(w) as u32
}

/// The edge an event control waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Edge {
    /// any change
    Any,
    /// `posedge`
    Pos,
    /// `negedge`
    Neg,
}

/// What kind of declaration a signal comes from (for VCD).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SigKind {
    /// a net
    Wire,
    /// a variable
    Reg,
    /// an `integer`
    Integer,
}

/// A signal of the flat memory: a net or variable (or an array of them).
#[derive(Clone, Debug)]
pub struct SignalInfo {
    /// its hierarchical name
    pub name: String,
    /// the first word of its value in `Program::mem`
    pub slot: u32,
    /// width in bits (of one element for an array)
    pub width: u32,
    /// signed (`$signed` arithmetic, sign extension)
    pub signed: bool,
    /// number of array elements, 0 for a plain vector
    pub depth: u32,
    /// declared [msb:lsb] for VCD
    pub msb: i64,
    /// (see `msb`)
    pub lsb: i64,
    /// declared index of the first array element and direction (for $readmem)
    pub arr_lo: i64,
    /// the kind of its declaration
    pub kind: SigKind,
    /// this signal is another name for element `e` of array `a` (a port connected to `a[e]`):
    /// it shares the element's memory and stands for it in sensitivity
    pub alias_of: Option<(u32, u32)>,
    /// a `real` variable: the value word holds f64 bits, the unknown word is 0
    pub real: bool,
    /// the target of a force or procedural assign: stores take the generic path (force mask)
    pub forced: bool,
    /// a `string` variable: 64 bits holding a string handle (`Program::strings`)
    pub string: bool,
    /// a named event (a 1-bit signal toggled by each trigger)
    pub event: bool,
    /// a large array stored sparsely: `slot` holds one element, the initial value of every
    /// element not yet written; written ones live in pages outside the memory
    /// (`vm::Sim`'s sparse store, keyed by `slot`)
    pub sparse: bool,
    /// its VPI type when its kind does not tell (vpiIntVar, vpiBitVar, ...; 0: none)
    pub vpi_type: u16,
}

impl SignalInfo {
    /// The number of elements the signal's memory holds (one for a sparse array).
    pub fn stored_elems(&self) -> usize {
        if self.sparse {
            1
        } else {
            self.depth.max(1) as usize
        }
    }
}

/// One trigger of an event control: (signal, edge, array element or NONE for the whole
/// signal).
pub type Trigger = (u32, Edge, u32);

/// An event control (`@(...)`, or the implicit sensitivity of a combinational process).
#[derive(Clone, Debug)]
pub struct EventCtl {
    /// the process that waits through it (or `UNIT_PROC`)
    pub proc: u32,
    /// what wakes it
    pub triggers: Vec<Trigger>,
    /// a level-sensitive wait (`wait (cond)`): the process evaluates the condition again
    /// whenever it is woken, so waking it without a trigger is harmless
    pub level: bool,
}

/// How and when a process is started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcClass {
    /// started at time 0
    Normal,
    /// not started automatically, runs in the postponed region when woken ($monitor/$strobe)
    Postponed,
    /// final block: runs at the end of simulation
    Final,
    /// a fork branch: started by its parent's `Fork`, not at time 0
    Spawned,
}

/// A process: an initial or always block, a continuous assignment, a fork branch, ...
#[derive(Clone, Debug)]
pub struct ProcDef {
    /// its name (scope path and kind, for traces and diagnostics)
    pub name: String,
    /// its bytecode
    pub code: Vec<Instr>,
    /// how and when it starts
    pub class: ProcClass,
    /// for a fork branch: the process that forked it (NONE otherwise)
    pub parent: u32,
    /// a pure combinational process (assign, always @*, always_comb) whose sensitivity is its
    /// full read set: re-evaluating it is harmless, so it may be fused with others
    pub fusible: bool,
    /// woken once at time 0 after every process has started (always_comb, always_latch)
    pub kick0: bool,
    /// for a fork branch: its private memory (slot, words): temporaries that live across
    /// waits and the frames of automatic subroutines it calls. Several instances of the
    /// branch running at once take turns holding it.
    pub frame: Vec<(u32, u32)>,
    /// the frame holds automatic variables of the fork block: their values when the branch
    /// is started (set by the forking process) are its instance's own
    pub capture: bool,
    /// fused combinational processes (`fuse.rs`): a time-0 evaluation, then the loop; both
    /// end in a wait on the same control
    pub fused: bool,
}

/// A port of an instance, for VPI.
#[derive(Clone, Debug)]
pub struct PortInfo {
    /// the instance's hierarchical path
    pub scope: String,
    /// the port's name
    pub name: String,
    /// its position (from 0)
    pub index: u32,
    /// vpiInput (1), vpiOutput (2), vpiInout (3), or 0 when not known
    pub dir: u8,
    /// the signal inside the instance (None: an interface or other port without one)
    pub sig: Option<u32>,
}

/// A parameter's value, for VPI.
#[derive(Clone, Debug)]
pub struct ParamInfo {
    /// its hierarchical name
    pub name: String,
    /// the value and unknown planes (a real: its bits)
    pub planes: Vec<u64>,
    /// its width
    pub width: u32,
    /// signed
    pub signed: bool,
    /// a real
    pub real: bool,
    /// a string (the text as a vector)
    pub string: bool,
    /// a `localparam`
    pub local: bool,
}

/// The compiled design: everything the simulator needs.
#[derive(Default, Clone, Debug)]
pub struct Program {
    /// the start image of the flat memory (all values, constants and temporaries)
    pub mem: Vec<u64>,
    /// all signals
    pub signals: Vec<SignalInfo>,
    /// all processes
    pub procs: Vec<ProcDef>,
    /// all event controls (`Instr::Wait`)
    pub ctls: Vec<EventCtl>,
    /// all hierarchical names (including port aliases) for VCD: (name, signal)
    pub names: Vec<(String, u32)>,
    /// the module of each instance, by hierarchical path (`%l`)
    pub cells: std::collections::HashMap<String, String>,
    /// the parameters of instances and packages (VPI)
    pub params: Vec<ParamInfo>,
    /// the generate blocks (true) and named blocks (false), by hierarchical path (VPI)
    pub vpi_scopes: std::collections::HashMap<String, bool>,
    /// the packages (among `cells`)
    pub vpi_packages: std::collections::HashSet<String>,
    /// the ports of the instances, in order (VPI)
    pub vpi_ports: Vec<PortInfo>,
    /// the unpacked dimensions of each array signal as declared, (left, right) each,
    /// outermost first (VPI); its elements are stored with the last dimension varying
    /// fastest, each dimension from its lowest index
    pub vpi_dims: std::collections::HashMap<u32, Vec<(i64, i64)>>,
    /// the packed dimensions of each vector that has several, (left, right) each,
    /// outermost first (VPI); its bits are stored as one vector [W-1:0]
    pub vpi_packed: std::collections::HashMap<u32, Vec<(i64, i64)>>,
    /// the identifier of each net or variable declared with an escaped identifier that is
    /// not a simple one (`\a.b `), as the simulator names it (`a.b`; VPI)
    pub vpi_escaped: std::collections::HashMap<u32, String>,
    /// the results of functions: variables of the function's scope, not of its instance's
    /// (VPI)
    pub vpi_results: std::collections::HashSet<u32>,
    /// the 2-state variables (bit, int, ...): x and z written to them become 0 (VPI)
    pub vpi_two_state: std::collections::HashSet<u32>,
    /// the vectors of one bit (`logic [0:0]`), which are no scalars (VPI)
    pub vpi_vectors: std::collections::HashSet<u32>,
    /// the functions exported to foreign code (`export "DPI-C"`), each instance
    pub dpi_exports: Vec<dpi::DpiExport>,
    /// the order in which the processes start at time 0 (empty: by index)
    pub start_order: Vec<u32>,
    /// strings known at compile time; a handle is an index (0: the empty string)
    pub strings: Vec<Vec<u8>>,
    /// the layouts of `KeyKind::Value` keys: the bit offsets of the array handles (queue,
    /// dynamic or associative array members) in the key value, whose contents are the key
    pub key_layouts: Vec<Vec<u32>>,
    /// source locations ("file:line") of the instructions that can warn at run time
    pub locs: Vec<String>,
    /// packages with variables (not dumped; `$dumpvars` warns about them)
    pub packages: Vec<String>,
    /// memory words [0, scratch_words) are the shared scratch region for process temporaries
    pub scratch_words: u32,
    /// disable fusion of combinational processes (debugging)
    pub no_fuse: bool,
    /// simulation precision as a power of ten of seconds (one tick)
    pub precision: i32,
    /// named blocks and task bodies that `disable` can end
    pub blocks: Vec<BlockDef>,
    /// `Disable { target }`: the blocks each target names
    pub disables: Vec<Vec<u32>>,
    /// user-defined primitive tables (Instr::Udp)
    pub udps: Vec<UdpTable>,
    /// classes (`Instr::Obj`): the words of a new object (its properties' start values)
    pub classes: Vec<ClassDef>,
    /// a signal every write of an object property touches (for `wait` on conditions that
    /// read objects), if some code waits on it
    pub obj_sig: Option<u32>,
    /// the control (of `UNIT_PROC`, no `Wait` uses it) whose triggers are the signals a
    /// reference may refer to (`Instr::WatchRef`): its fan-out entries wake the processes
    /// that watch them (`Sim::dyn_waiters`)
    pub watch_ctl: Option<u32>,
    /// concurrent assertions (`Instr::Assert`)
    pub asserts: Vec<assert::AssertDef>,
    /// per procedure with procedural assertions: those assertions (`AssertOp::Flush`)
    pub flushes: Vec<Vec<u32>>,
    /// sampled values (IEEE 1800-2017 16.5.1): (from, to, words, signal of `to`) copied
    /// before each time step, so that `to` holds the values of `from` from before the step
    /// (Preponed region)
    pub samples: Vec<(u32, u32, u32, u32)>,
    /// subroutines compiled once and called from any process (`Instr::CallUnit`)
    pub units: Vec<UnitDef>,
}

/// A shared subroutine: a function that cannot wait, compiled once. Its code ends in
/// `RetUnit`; jumps are within it. `frame`: the memory (lo, words) a recursive call saves
/// (its automatic variables and the memory its body uses).
#[derive(Clone, Debug, Default)]
pub struct UnitDef {
    /// its name (for diagnostics)
    pub name: String,
    /// its bytecode
    pub code: Vec<Instr>,
    /// the memory a recursive call saves: (first word, words)
    pub frame: Vec<(u32, u32)>,
}

/// A class: an object holds its properties flat, `nw(width)` value words then as many
/// unknown words (as a vector of `width` bits); reals and strings take 64 bits each.
#[derive(Clone, Debug, Default)]
pub struct ClassDef {
    /// its name
    pub name: String,
    /// the width of all its properties together, in bits
    pub width: u32,
    /// the words of a new object
    pub init: Vec<u64>,
    /// bit offsets of its event properties: each gets a new event object (`EvOp`)
    pub events: Vec<u32>,
}

/// Value masks of UDP table symbols: bit 0 = 0, bit 1 = 1, bit 2 = x (z reads as x).
pub const UDP_0: u8 = 1;
/// (see `UDP_0`)
pub const UDP_1: u8 = 2;
/// (see `UDP_0`)
pub const UDP_X: u8 = 4;

/// One input entry of a UDP row: a level (`prev` unused) or an edge (prev -> cur, a change).
#[derive(Clone, Copy, Debug)]
pub struct UdpSym {
    /// an edge (`prev` -> `cur`) instead of a level
    pub edge: bool,
    /// the value mask before the edge
    pub prev: u8,
    /// the value mask of the level, or after the edge
    pub cur: u8,
}

/// A row of a UDP table.
#[derive(Clone, Debug)]
pub struct UdpRow {
    /// one entry per input
    pub ins: Vec<UdpSym>,
    /// current-state mask (sequential), 7 = any
    pub state: u8,
    /// 0, 1, 2 = x, 3 = no change ('-')
    pub out: u8,
    /// some input entry is an edge
    pub has_edge: bool,
}

/// The table of a user-defined primitive.
#[derive(Clone, Debug, Default)]
pub struct UdpTable {
    /// a sequential UDP (it has a current state)
    pub sequential: bool,
    /// its rows, in source order
    pub rows: Vec<UdpRow>,
}

/// A named block (or inlined task body): code range [start, end) of `proc`, and the fork
/// branches started inside it (ended too when the block is disabled).
#[derive(Clone, Debug, Default)]
pub struct BlockDef {
    /// the process the block is in
    pub proc: u32,
    /// its first instruction
    pub start: u32,
    /// the instruction after its last one
    pub end: u32,
    /// the fork branches started inside it
    pub children: Vec<u32>,
}

/// Calls `f` on every signal id an instruction refers to.
pub fn instr_sigs_mut(ins: &mut Instr, f: &mut impl FnMut(&mut u32)) {
    fn target(t: &mut Target, f: &mut impl FnMut(&mut u32)) {
        match t {
            Target::Whole { sig }
            | Target::Part { sig, .. }
            | Target::DynPart { sig, .. }
            | Target::Elem { sig, .. }
            | Target::ElemK { sig, .. }
            | Target::ElemPart { sig, .. }
            | Target::ElemDynPart { sig, .. } => f(sig),
        }
    }
    match ins {
        Instr::Store { t, .. } | Instr::Unforce { t } | Instr::SigRef { t, .. } => target(t, f),
        Instr::ArrRead { sig, .. } | Instr::Kick { sig } | Instr::Touch { sig, .. } | Instr::RefHome { sig, .. } => f(sig),
        Instr::SysF { f: SysFn::RandomSeed(sig) | SysFn::UrandomSeed(sig) | SysFn::Dist { seed: sig, .. }, .. } => f(sig),
        Instr::Sys(t) => match &mut **t {
            SysTask::ReadMem { sig, .. } | SysTask::WriteMem { sig, .. } => f(sig),
            SysTask::FileRead { kind: FileRead::FreadMem { sig, .. }, .. } => f(sig),
            _ => {}
        },
        _ => {}
    }
}

/// Every memory slot an instruction reads or writes (value base slots).
pub fn instr_slots(ins: &Instr) -> Vec<u32> {
    let ix = |i: &Index| i.slot;
    match ins {
        Instr::Copy { d, s, .. } | Instr::Resize { d, s, .. } | Instr::Un { d, s, .. } | Instr::Red { d, s, .. } => {
            vec![*d, *s]
        }
        Instr::Clog2 { d, s, .. } | Instr::Ones { d, s, .. } => vec![*d, *s],
        Instr::CountBits { d, s, ctl, .. } => [*d, *s].into_iter().chain(ctl.iter().copied()).collect(),
        Instr::IToR { d, s, .. } | Instr::RToI { d, s, .. } | Instr::RNeg { d, s } | Instr::RToTicks { d, s, .. } => {
            vec![*d, *s]
        }
        Instr::RBin { d, a, b, .. } | Instr::RCmp { d, a, b, .. } => vec![*d, *a, *b],
        Instr::Bin { d, a, b, .. } | Instr::Cmp { d, a, b, .. } => vec![*d, *a, *b],
        Instr::Shift { d, a, b, .. } | Instr::Pow { d, a, b, .. } => vec![*d, *a, *b],
        Instr::Mux { d, c, t, f, .. } => vec![*d, *c, *t, *f],
        Instr::Concat { d, parts, .. } => std::iter::once(*d).chain(parts.iter().map(|p| p.0)).collect(),
        Instr::Insert { d, s, .. } => vec![*d, *s],
        Instr::Slice { d, s, .. } => vec![*d, *s],
        Instr::DynSlice { d, s, ix: i, .. } => vec![*d, *s, ix(i)],
        Instr::ArrRead { d, ix: i, .. } => vec![*d, ix(i)],
        Instr::Store { t, s, mode } => {
            let mut v = vec![*s];
            match t {
                Target::DynPart { ix: i, .. } | Target::Elem { ix: i, .. } | Target::ElemPart { ix: i, .. } => {
                    v.push(ix(i))
                }
                Target::ElemDynPart { ix: i, bix, .. } => {
                    v.push(ix(i));
                    v.push(ix(bix));
                }
                _ => {}
            }
            if let StoreMode::NbaDelay(d) | StoreMode::Inertial(d) = mode {
                v.push(*d);
            }
            v
        }
        Instr::Jz { c, .. } => vec![*c],
        Instr::Delay { s } => vec![*s],
        Instr::SysF { d, f: SysFn::UrandomRange(a, b) } => vec![*d, *a, *b],
        Instr::SysF { d, f: SysFn::RandRange { lo, hi, obj, .. } | SysFn::RandcPick { lo, hi, obj, .. } } => [*d, *lo, *hi, *obj].into_iter().filter(|&x| x != NONE).collect(),
        Instr::SysF { d, f: SysFn::RandcFree { v, obj, .. } | SysFn::RandcMark { v, obj, .. } } => [*d, *v, *obj].into_iter().filter(|&x| x != NONE).collect(),
        Instr::SysF { d, f: SysFn::Dist { a, b, .. } } => [*d, *a, *b].into_iter().filter(|&x| x != NONE).collect(),
        Instr::CallSub { dsts, .. } | Instr::CallUnit { dsts, .. } => dsts.to_vec(),
        Instr::RetSub { srcs } | Instr::RetUnit { srcs } => srcs.iter().map(|x| x.0).collect(),
        Instr::SaveUnit { .. } => vec![],
        Instr::Reset { d, s, .. } => vec![*d, *s],
        Instr::SaveFrame { .. } | Instr::Stash { .. } | Instr::Unstash | Instr::Bind { .. } => vec![],
        Instr::ResolveStr { d, drv, .. } => std::iter::once(*d).chain(drv.iter().map(|x| x.0)).collect(),
        Instr::SysF { d, .. } => vec![*d],
        Instr::Jmp { .. }
        | Instr::Wait { .. }
        | Instr::Halt
        | Instr::Fork { .. }
        | Instr::WaitFork
        | Instr::Evict { .. }
        | Instr::Disable { .. }
        | Instr::Kick { .. }
        | Instr::Touch { .. } => vec![],
        Instr::Udp { ins, prev, q, .. } => ins.iter().chain(prev.iter()).copied().chain(std::iter::once(*q)).collect(),
        Instr::Str { d, a, b, c, .. } | Instr::Heap { d, a, b, c, .. } | Instr::Assoc { d, a, b, c, .. } => {
            [*d, *a, *b, *c].into_iter().filter(|&x| x != NONE).collect()
        }
        Instr::Obj { d, a, b, .. } => [*d, *a, *b].into_iter().filter(|&x| x != NONE).collect(),
        Instr::Ev { d, a, .. } => [*d, *a].into_iter().filter(|&x| x != NONE).collect(),
        Instr::Proc { d, a, .. } => [*d, *a].into_iter().filter(|&x| x != NONE).collect(),
        Instr::Assert(AssertOp::Tick { leaves, start, .. }) => [*leaves, *start].into_iter().filter(|&x| x != NONE).collect(),
        Instr::Assert(AssertOp::Begin { start, .. }) => [*start].into_iter().filter(|&x| x != NONE).collect(),
        Instr::Assert(AssertOp::Feed { leaves, .. }) => vec![*leaves],
        Instr::Assert(AssertOp::Run { done: x, .. } | AssertOp::Next { got: x, .. } | AssertOp::Call { which: x, .. } | AssertOp::Outcome { which: x, .. }) => vec![*x],
        Instr::Assert(AssertOp::Abort { pass, fail, .. }) => vec![*pass, *fail],
        Instr::Assert(_) => vec![],
        Instr::RefHome { d, .. } => vec![*d],
        Instr::WatchRef { r, .. } => vec![*r],
        Instr::SigRef { d, t } => {
            let mut v = vec![*d];
            match t {
                Target::DynPart { ix, .. } | Target::Elem { ix, .. } | Target::ElemPart { ix, .. } => v.push(ix.slot),
                Target::ElemDynPart { ix, bix, .. } => v.extend([ix.slot, bix.slot]),
                _ => {}
            }
            v
        }
        Instr::Unforce { t } => match t {
            Target::DynPart { ix, .. } | Target::Elem { ix, .. } | Target::ElemPart { ix, .. } => vec![ix.slot],
            Target::ElemDynPart { ix, bix, .. } => vec![ix.slot, bix.slot],
            _ => vec![],
        },
        Instr::Sys(t) => {
            let fa = |args: &Vec<FmtArg>| -> Vec<u32> {
                args.iter()
                    .filter_map(|a| match a {
                        FmtArg::Val { s, .. } | FmtArg::Str { s, .. } | FmtArg::Time { s } | FmtArg::Real { s, .. } | FmtArg::SVar { s } | FmtArg::Agg { s, .. } => Some(*s),
                        _ => None,
                    })
                    .collect()
            };
            match &**t {
                SysTask::Display { args, fd, .. } => {
                    let mut v = fa(args);
                    if let Some((s, _)) = fd {
                        v.push(*s);
                    }
                    v
                }
                SysTask::MonitorPrint { args, .. } => fa(args),
                SysTask::ReadMem { start, end, file, .. } | SysTask::WriteMem { start, end, file, .. } => {
                    let mut v: Vec<u32> = start.iter().chain(end.iter()).map(|x| x.0).collect();
                    if let FileName::Val { s, .. } | FileName::SVar { s } = file {
                        v.push(*s);
                    }
                    v
                }
                SysTask::FOpen { d, file, .. } => {
                    let mut v = vec![*d];
                    if let FileName::Val { s, .. } | FileName::SVar { s } = file {
                        v.push(*s);
                    }
                    v
                }
                SysTask::TestPlusargs { d, prefix: f } | SysTask::ValuePlusargs { d, fmt: f, .. } => {
                    let mut v = vec![*d];
                    if let SysTask::ValuePlusargs { val, .. } = &**t {
                        v.push(*val);
                    }
                    if let FileName::Val { s, .. } | FileName::SVar { s } = f {
                        v.push(*s);
                    }
                    v
                }
                SysTask::SFormat { d, args, .. } => {
                    let mut v = fa(args);
                    v.push(*d);
                    v
                }
                SysTask::FClose { s, .. } => vec![*s],
                SysTask::StochQ { ins, outs, .. } => ins.iter().chain(outs).copied().collect(),
                SysTask::Dpi(c) => c.args.iter().chain(&c.ret).map(|a| a.slot).collect(),
                SysTask::Vpi(c) => c
                    .args
                    .iter()
                    .filter_map(|a| match a {
                        vpi::VpiArg::Val { s, .. } | vpi::VpiArg::Real { s } | vpi::VpiArg::SVar { s } => Some(*s),
                        _ => None,
                    })
                    .chain(c.ret.map(|r| r.slot))
                    .collect(),
                SysTask::FileRead { kind, d, src, .. } => {
                    let mut v = vec![*d, src.0];
                    match kind {
                        FileRead::Ungetc { c } => v.push(*c),
                        FileRead::Gets { val, .. } | FileRead::Fread { val, .. } | FileRead::Error { val, .. } => v.push(*val),
                        FileRead::FreadMem { start, count, .. } => v.extend(start.iter().chain(count).map(|x| x.0)),
                        FileRead::Seek { off, op } => v.extend([*off, *op]),
                        FileRead::Scan { outs, fmt, .. } => {
                            for o in outs {
                                v.extend([o.val, o.ok]);
                            }
                            if let FileName::Val { s, .. } | FileName::SVar { s } = fmt {
                                v.push(*s);
                            }
                        }
                        _ => {}
                    }
                    v
                }
                _ => vec![],
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Instructions

/// Unary operations (`Instr::Un`): d = op s.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnOp {
    /// bitwise `~`
    Not,
    /// two's complement `-`
    Neg,
    /// to a 2-state value: x and z bits become 0 (stores into bit/int/byte/... variables)
    To2,
}

/// Reduction operations (`Instr::Red`): d (1 bit) = op over the bits of s.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RedOp {
    /// `&`
    And,
    /// `|`
    Or,
    /// `^`
    Xor,
    /// `~&`
    Nand,
    /// `~|`
    Nor,
    /// `~^`
    Xnor,
    /// truthiness: same as Or
    Bool,
}

/// Binary operations on vectors (`Instr::Bin`): d = a op b, all `w` bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    /// `&`
    And,
    /// `|`
    Or,
    /// `^`
    Xor,
    /// `~^`
    Xnor,
    /// `+`
    Add,
    /// `-`
    Sub,
    /// `*`
    Mul,
    /// `/` (unsigned)
    Div,
    /// `%` (unsigned)
    Mod,
    /// `/` (signed)
    DivS,
    /// `%` (signed)
    ModS,
    /// wire resolution of two drivers (z yields, conflicts give x)
    Resolve,
    /// wired-AND / wired-OR resolution (wand, wor): z yields, then 0 (AND) or 1 (OR) dominates
    ResolveAnd,
    /// (see `ResolveAnd`)
    ResolveOr,
    /// z bits of a take the value of b (tri0/tri1/pullup/pulldown nets)
    PullZ,
}

/// Comparisons (`Instr::Cmp`): d (1 bit) = a op b.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CmpOp {
    /// `==`
    Eq,
    /// `!=`
    Ne,
    /// `===`
    CaseEq,
    /// `!==`
    CaseNe,
    /// casez match (z / ? in either operand is a wildcard)
    ZEq,
    /// casex match (x or z in either operand is a wildcard)
    XEq,
    /// ==? (x/z in rhs are wildcards)
    WildEq,
    /// `!=?`
    WildNe,
    /// `<` (unsigned)
    Lt,
    /// `<=` (unsigned)
    Le,
    /// `>` (unsigned)
    Gt,
    /// `>=` (unsigned)
    Ge,
    /// `<` (signed)
    LtS,
    /// `<=` (signed)
    LeS,
    /// `>` (signed)
    GtS,
    /// `>=` (signed)
    GeS,
}

/// Shifts (`Instr::Shift`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShOp {
    /// `<<` / `<<<`
    Shl,
    /// `>>`
    Shr,
    /// `>>>` (arithmetic: the sign bit fills)
    AShr,
}

/// A runtime index: `offset = (neg ? -v : v) + k` where `v` is the (possibly signed) value in
/// `slot`.
#[derive(Clone, Copy, Debug)]
pub struct Index {
    /// slot of the value
    pub slot: u32,
    /// its width
    pub w: u32,
    /// a signed value
    pub signed: bool,
    /// negate the value
    pub neg: bool,
    /// the constant added
    pub k: i64,
}

/// The destination of a store (`Instr::Store`).
#[derive(Clone, Copy, Debug)]
pub enum Target {
    /// the whole signal
    Whole {
        /// the signal
        sig: u32,
    },
    /// bits `[lsb +: w]`
    Part {
        /// the signal
        sig: u32,
        /// the lowest bit
        lsb: u32,
        /// the number of bits
        w: u32,
    },
    /// bits `[ix +: w]` (a run-time offset; bits outside are not written)
    DynPart {
        /// the signal
        sig: u32,
        /// the lowest bit
        ix: Index,
        /// the number of bits
        w: u32,
    },
    /// an array element (none outside the array)
    Elem {
        /// the array
        sig: u32,
        /// the element offset
        ix: Index,
    },
    /// array element with a constant (in-range) element offset
    ElemK {
        /// the array
        sig: u32,
        /// the element offset
        e: u32,
    },
    /// bits `[lsb +: w]` of an array element
    ElemPart {
        /// the array
        sig: u32,
        /// the element offset
        ix: Index,
        /// the lowest bit
        lsb: u32,
        /// the number of bits
        w: u32,
    },
    /// `mem[i][b +: w]`: bits at a run-time offset `bix` of element `ix`
    ElemDynPart {
        /// the array
        sig: u32,
        /// the element offset
        ix: Index,
        /// the lowest bit
        bix: Index,
        /// the number of bits
        w: u32,
    },
}

/// How a store writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreMode {
    /// at once (`=`)
    Blocking,
    /// in the NBA region (`<=`)
    Nba,
    /// NBA with intra-assignment delay; delay value is in the slot
    NbaDelay(u32),
    /// force / procedural assign: writes the bits and marks them forced (other stores keep them)
    Force,
    /// a force's process keeping the forced value up to date: writes only the bits that are
    /// still forced (a part may have been released)
    Reforce,
    /// continuous assignment / gate output with an (inertial) delay: the store happens after the
    /// delay unless a newer value for the same target replaces it first. The slot holds a
    /// 192-bit value whose words are the rise, fall and turn-off delays in ticks.
    Inertial(u32),
}

/// System functions in `Instr::SysF`: d = the function's value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SysFn {
    /// $time in units of the calling module: simulation ticks / 10^exp, rounded
    Time(u8),
    /// $realtime: ticks / 10^exp as a real
    RealTime(u8),
    /// `$random` (32 bits, signed)
    Random,
    /// $random(seed) where the seed variable is a signal
    RandomSeed(u32),
    /// `$urandom` (32 bits)
    Urandom,
    /// $urandom(seed) where the seed variable is a signal
    UrandomSeed(u32),
    /// $urandom_range(max, min): slots of the two 32-bit bounds
    UrandomRange(u32, u32),
    /// a random `w`-bit value between the 64-bit bounds in slots lo and hi (`signed`
    /// bounds; lo > hi gives lo; more than 64 bits: all bits random) for `randomize`
    /// `obj`: the slot of the handle of the object whose generator gives the value (18.14.1;
    /// NONE: the process's)
    RandRange {
        /// slot of the lower bound
        lo: u32,
        /// slot of the upper bound
        hi: u32,
        /// width of the bounds and the value
        w: u32,
        /// signed bounds
        signed: bool,
        /// slot of the object handle whose generator is used (NONE: the process's)
        obj: u32,
    },
    /// a `randc` variable's value between the bounds (as `RandRange`; at most 64 bits) that
    /// its current cycle has not given yet (IEEE 1800-2017 18.4.2); when every value between
    /// them has been given, a new cycle starts for them. `key` names the variable in the
    /// object `obj` (from 1 << 31: a static one); the value is marked given by `RandcMark`.
    RandcPick {
        /// slot of the lower bound
        lo: u32,
        /// slot of the upper bound
        hi: u32,
        /// width of the bounds and the value
        w: u32,
        /// signed bounds
        signed: bool,
        /// slot of the object handle (NONE: a static variable)
        obj: u32,
        /// the variable (see above)
        key: u32,
    },
    /// 1 when the `w`-bit value in slot `v` has not been given in the current cycle of the
    /// `randc` variable (`RandcPick`)
    RandcFree {
        /// slot of the value
        v: u32,
        /// width of the value
        w: u32,
        /// slot of the object handle (NONE: a static variable)
        obj: u32,
        /// the variable (as for `RandcPick`)
        key: u32,
    },
    /// marks the `w`-bit value in slot `v` given in the current cycle of the `randc`
    /// variable; a value given already starts a new cycle with it
    RandcMark {
        /// slot of the value
        v: u32,
        /// width of the value
        w: u32,
        /// slot of the object handle (NONE: a static variable)
        obj: u32,
        /// the variable (as for `RandcPick`)
        key: u32,
    },
    /// `$dist_*(seed, a[, b])` (IEEE 1800-2017 20.15): the seed variable is a signal, `a` and
    /// `b` slots of 32-bit signed arguments (`b` NONE when the function has one)
    Dist {
        /// which distribution
        kind: Dist,
        /// the seed variable (a signal)
        seed: u32,
        /// slot of the first argument
        a: u32,
        /// slot of the second argument (NONE: none)
        b: u32,
    },
}

/// The distribution of a `SysFn::Dist`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dist {
    /// `$dist_uniform`
    Uniform,
    /// `$dist_normal`
    Normal,
    /// `$dist_exponential`
    Exponential,
    /// `$dist_poisson`
    Poisson,
    /// `$dist_chi_square`
    ChiSquare,
    /// `$dist_t`
    T,
    /// `$dist_erlang`
    Erlang,
}

/// An argument of a formatting system task (`$display` & co.).
#[derive(Clone, Debug)]
pub enum FmtArg {
    /// string literal: used as a format string if it appears where a format is expected
    Lit(String),
    /// a vector value
    Val {
        /// slot of the value
        s: u32,
        /// its width
        w: u32,
        /// signed (`%d` prints a sign)
        signed: bool,
    },
    /// a string value (characters, the first in the high byte; NUL bytes are not
    /// characters): an enum's `.name()`
    Str {
        /// slot of the value
        s: u32,
        /// its width
        w: u32,
    },
    /// value produced by $time
    Time {
        /// slot of the 64-bit time
        s: u32,
    },
    /// a `string` value (a handle): printed, or used as a format, like a literal
    SVar {
        /// slot of the handle
        s: u32,
    },
    /// a real value (f64 bits); without a format `%#g`, or with `fixed` decimals (a bare
    /// `$realtime`: the digits of the module's time precision below its unit; 21.2.1.3 leaves
    /// the default format open)
    Real {
        /// slot of the value
        s: u32,
        /// decimals of the default format (None: `%#g`)
        fixed: Option<u8>,
    },
    /// a queue or dynamic array (its handle in slot s, `w`-bit elements) printed as an
    /// assignment pattern (`%p`, IEEE 1800-2017 21.2.1.7)
    Agg {
        /// slot of the handle
        s: u32,
        /// width of the elements
        w: u32,
        /// the array's type
        t: HeapTy,
        /// signed vector elements
        signed: bool,
    },
    /// a one-dimensional fixed-size array printed as an assignment pattern, its elements
    /// from left to right (`desc`: the highest index first)
    ArrAgg {
        /// the array
        sig: u32,
        /// the highest index first
        desc: bool,
        /// signed vector elements
        signed: bool,
        /// the element type
        elem: ElemKind,
    },
    /// a value formatted already (`'{1, 2}`: what the simulator makes of `Agg`, `ArrAgg`)
    Pattern(String),
    /// an empty argument (`$display(a,,b)`): prints a space
    Empty,
}

/// A file name: a string literal, or a variable holding the characters.
#[derive(Clone, Debug)]
pub enum FileName {
    /// a string literal
    Lit(String),
    /// a vector holding the characters (the last one in the low byte)
    Val {
        /// slot of the value
        s: u32,
        /// its width
        w: u32,
    },
    /// a string value (handle)
    SVar {
        /// slot of the handle
        s: u32,
    },
}

/// What one argument of `$dumpvars` names (IEEE 1800-2017 21.7.1.2): a scope with the
/// levels below it to dump, or a variable.
#[derive(Clone, Debug)]
pub enum DumpItem {
    /// a scope: its variables, and those of the scopes `levels - 1` deep below it
    Scope {
        /// the scope's full name
        name: String,
        /// how many levels of scopes, from this one down (0: all of them)
        levels: u32,
    },
    /// a variable by full name
    Var(String),
}

impl DumpItem {
    /// Whether the variable of full name `n` is dumped for this item.
    pub fn covers(&self, n: &str) -> bool {
        match self {
            DumpItem::Var(v) => n == v,
            DumpItem::Scope { name, levels } => {
                let Some(rest) = n.strip_prefix(name.as_str()).and_then(|r| r.strip_prefix('.')) else { return false };
                *levels == 0 || (rest.matches('.').count() as u32) < *levels
            }
        }
    }
}

/// A system task (`Instr::Sys`).
#[derive(Clone, Debug)]
pub enum SysTask {
    /// $display/$write/$strobe/$monitor body printing; `nl` adds newline. `fd` = None → stdout
    /// `texp`: %t scales a time in module units by 10^texp to simulation ticks
    /// `radix`: default for arguments without a format ('d', 'h', 'b', 'o': $displayh ...)
    Display {
        /// print a newline at the end
        nl: bool,
        /// the arguments
        args: Vec<FmtArg>,
        /// the scope path (`%m`)
        scope: String,
        /// the file descriptor (slot, width); None: stdout
        fd: Option<(u32, u32)>,
        /// the time unit exponent of the calling module
        texp: u8,
        /// default radix of arguments without a format
        radix: char,
    },
    /// mark the given postponed process as the active monitor and wake it
    Monitor {
        /// the monitor process
        proc: u32,
    },
    /// only print if this proc is the active monitor
    MonitorPrint {
        /// the monitor process
        proc: u32,
        /// the arguments
        args: Vec<FmtArg>,
        /// the scope path (`%m`)
        scope: String,
        /// the time unit exponent of the calling module
        texp: u8,
        /// default radix of arguments without a format
        radix: char,
    },
    /// `$monitoron` (true) / `$monitoroff` (false)
    MonitorOn(bool),
    /// `$fflush`: write out buffered output (of all files)
    Flush,
    /// `$strobe`: schedule the postponed process `proc` (it prints)
    Strobe {
        /// the process that prints
        proc: u32,
    },
    /// `$finish` / `$stop` (`loc`: print the message), `$fatal` (`fatal`: exit status 1)
    Finish {
        /// "file:line" for the message (empty: no message)
        loc: String,
        /// `$stop` (else `$finish`)
        stop: bool,
        /// `$fatal`: exit status 1
        fatal: bool,
    },
    /// `$dumpfile`: the VCD file name
    DumpFile(String),
    /// `$dumpvars`: start dumping (at the end of the time step) what the arguments name;
    /// no arguments: everything
    DumpVars(Vec<DumpItem>),
    /// `$dumpon` (true) / `$dumpoff` (false)
    DumpOn(bool),
    /// $dumpall: a block with every traced value
    DumpAll,
    /// $dumpflush: write out what the VCD buffer holds
    DumpFlush,
    /// `$readmemh` / `$readmemb`
    ReadMem {
        /// hexadecimal (else binary)
        hex: bool,
        /// the file name
        file: FileName,
        /// the array
        sig: u32,
        /// the first address: (slot, width)
        start: Option<(u32, u32)>,
        /// the last address: (slot, width)
        end: Option<(u32, u32)>,
        /// "file:line" for warnings
        loc: String,
    },
    /// $writememh / $writememb
    WriteMem {
        /// hexadecimal (else binary)
        hex: bool,
        /// the file name
        file: FileName,
        /// the array
        sig: u32,
        /// the first address: (slot, width)
        start: Option<(u32, u32)>,
        /// the last address: (slot, width)
        end: Option<(u32, u32)>,
    },
    /// `mode`: "r", "w", "a" (+ "b"/"+"); without a mode the file is opened for writing
    FOpen {
        /// slot of the descriptor
        d: u32,
        /// width of the descriptor
        dw: u32,
        /// the file name
        file: FileName,
        /// the mode (empty: none given)
        mode: String,
    },
    /// `$fclose`
    FClose {
        /// slot of the descriptor
        s: u32,
        /// "file:line" for warnings
        loc: String,
    },
    /// `$timeformat(units, precision, suffix, min_width)`; None resets the default
    TimeFormat(Option<fmt::TimeFormat>),
    /// d (1 bit) = some plusarg starts with `prefix`
    TestPlusargs {
        /// the destination slot
        d: u32,
        /// the prefix
        prefix: FileName,
    },
    /// d (1 bit) = a plusarg `<prefix><value>` exists; its value, converted by `conv`
    /// (d h o b s f e g), goes to `val` (`w` bits, or f64 bits if `real`; w = 0: a string
    /// variable's handle, the text after the prefix)
    /// `fmt`: the prefix and a conversion (`"name=%d"`), read when the call runs
    ValuePlusargs {
        /// the destination slot (1 bit)
        d: u32,
        /// the prefix and the conversion
        fmt: FileName,
        /// slot of the variable that gets the value
        val: u32,
        /// width of the variable
        w: u32,
        /// a real variable
        real: bool,
    },
    /// format into the `w`-bit value at `d` (characters right-aligned)
    /// `nul_warn`: `file:line: $sformat` of the task forms, which warn about a result with a
    /// NUL byte (empty for $sformatf)
    SFormat {
        /// the destination slot
        d: u32,
        /// its width
        w: u32,
        /// the arguments
        args: Vec<FmtArg>,
        /// the scope path (`%m`)
        scope: String,
        /// the time unit exponent of the calling module
        texp: u8,
        /// default radix of arguments without a format
        radix: char,
        /// the call's name for the warning about a NUL byte (see above)
        nul_warn: String,
    },
    /// file input: the 32-bit result goes to `d`; `src` is the descriptor (or, for $sscanf,
    /// the string) as (slot, width)
    /// `loc`: file:line of the call (for warnings)
    FileRead {
        /// what is read
        kind: FileRead,
        /// the destination slot (32 bits)
        d: u32,
        /// the descriptor or string: (slot, width)
        src: (u32, u32),
        /// the scope path (`%m` in a scan format)
        scope: String,
        /// "file:line" of the call
        loc: String,
    },
    /// a call of an imported DPI-C subroutine (IEEE 1800-2017 35.5)
    Dpi(dpi::DpiCall),
    /// a call of a system task or function foreign code registered (`vpi_register_systf`)
    Vpi(vpi::VpiCall),
    /// the stochastic queue tasks (IEEE 1364-2005 17.6): 32-bit inputs `ins` and outputs
    /// `outs` (the status last); times in units of 10^texp ticks
    StochQ {
        /// which task
        op: StochOp,
        /// slots of the 32-bit inputs
        ins: Vec<u32>,
        /// slots of the 32-bit outputs
        outs: Vec<u32>,
        /// the time unit exponent of the calling module
        texp: u8,
    },
}

/// A stochastic queue task: its inputs -> outputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StochOp {
    /// $q_initialize: q_id, q_type, max_length -> status
    Init,
    /// $q_add: q_id, job_id, inform_id -> status
    Add,
    /// $q_remove: q_id -> job_id, inform_id, status
    Remove,
    /// $q_full: q_id -> full (the function's value), status
    Full,
    /// $q_exam: q_id, q_stat_code -> q_stat_value, status
    Exam,
}

/// What a file input task reads (`SysTask::FileRead`); the 32-bit result goes to `d`.
#[derive(Clone, Debug)]
pub enum FileRead {
    /// `$fgetc`: a character (-1 at the end)
    Getc,
    /// `$ungetc`: push character c back
    Ungetc {
        /// slot of the character
        c: u32,
    },
    /// a line into the `w`-bit value at `val`
    Gets {
        /// slot of the destination
        val: u32,
        /// its width
        w: u32,
    },
    /// `$feof`
    Eof,
    /// `$ftell`
    Tell,
    /// `$fseek`
    Seek {
        /// slot of the offset
        off: u32,
        /// slot of the origin (0 start, 1 current, 2 end)
        op: u32,
    },
    /// `$rewind`
    Rewind,
    /// $fscanf / $sscanf (`string`): conversions go to `outs`
    Scan {
        /// `$sscanf` (else `$fscanf`)
        string: bool,
        /// the format
        fmt: FileName,
        /// the outputs, one per conversion that assigns
        outs: Vec<ScanOut>,
    },
    /// $fread into the `w`-bit value at `val` (holding the variable's value): the bytes
    /// read replace its bits from the most significant end
    Fread {
        /// slot of the variable's value
        val: u32,
        /// width of the variable
        w: u32,
    },
    /// $fread into the elements of array `sig` from address `start` (default: the lowest),
    /// at most `count` of them
    FreadMem {
        /// the array
        sig: u32,
        /// the first address: (slot, width)
        start: Option<(u32, u32)>,
        /// the most elements read: (slot, width)
        count: Option<(u32, u32)>,
    },
    /// $ferror: the description of the last file error into `val` (`w` 0: a string handle)
    Error {
        /// the destination slot
        val: u32,
        /// its width (0: a string handle)
        w: u32,
    },
}

/// One $scanf output: the converted value (`w` bits, or f64 if `real`) and a 1-bit flag set
/// when the conversion happened.
#[derive(Clone, Debug)]
pub struct ScanOut {
    /// slot of the converted value
    pub val: u32,
    /// width of the value
    pub w: u32,
    /// a real value (f64 bits)
    pub real: bool,
    /// a `string` variable: `val` gets a string handle
    pub str: bool,
    /// slot of the 1-bit flag set when the conversion happened
    pub ok: u32,
}

/// Operations on reals in `Instr::RBin`: d = a op b (f64 bits).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RealOp {
    /// the bits of a as a shortreal (IEEE 754 single precision) in the low 32 bits
    ToShortBits,
    /// the shortreal whose bits are the low 32 bits of a
    FromShortBits,
    /// a + b
    Add,
    /// a - b
    Sub,
    /// a * b
    Mul,
    /// a / b
    Div,
    /// a ** b
    Pow,
    // math system functions (one argument: `b` is ignored)
    /// `$sqrt`
    Sqrt,
    /// `$ln`
    Ln,
    /// `$log10`
    Log10,
    /// `$exp`
    Exp,
    /// `$floor`
    Floor,
    /// `$ceil`
    Ceil,
    /// `$sin`
    Sin,
    /// `$cos`
    Cos,
    /// `$tan`
    Tan,
    /// `$asin`
    Asin,
    /// `$acos`
    Acos,
    /// `$atan`
    Atan,
    /// `$sinh`
    Sinh,
    /// `$cosh`
    Cosh,
    /// `$tanh`
    Tanh,
    /// `$asinh`
    Asinh,
    /// `$acosh`
    Acosh,
    /// `$atanh`
    Atanh,
    /// `$atan2`
    Atan2,
    /// `$hypot`
    Hypot,
}

/// Operations on queues and dynamic arrays in `Instr::Heap`. Such an array is an object on the
/// simulator's heap; a variable holds its 64-bit handle, 0 being the empty array. `a` is the
/// slot of a handle: the operations that change the array change the object in place (an
/// empty array gets a new object, whose handle is written to `a`). Indexes are 32-bit signed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeapOp {
    /// d (32 bits) = the number of elements of a
    Size,
    /// d = a[b]; outside the array or for an unknown index the default value
    Get,
    /// a[b] = c; b == size appends; outside: no change
    Set,
    /// d = a new array of b elements: those of array c (NONE: none) as far as it has them,
    /// the rest default values (`new[b](c)`)
    New,
    /// d = a copy of array a
    Copy,
    /// the array of handle a is no longer used
    Free,
    /// append element c / put it in front
    PushBack,
    /// (as `PushBack`)
    PushFront,
    /// d = the last / first element of a, removed (the default value when a is empty)
    PopBack,
    /// (as `PopBack`)
    PopFront,
    /// insert element c before index b (b == size appends)
    Insert,
    /// remove element b (NONE: all elements)
    Delete,
    /// d = a new array of the elements b..=c of a (those inside it)
    Slice,
    /// d = a reference to element b of a (IEEE 1800-2017 13.5.2): an array of one element
    /// whose element is that of a (`Get`/`Set` with index 0) while it is in a; when it leaves
    /// a (a method removes it, a is freed) the reference keeps its value (7.10.3). Outside
    /// a: an element of its own with the default value
    Ref,
    /// append the elements of array c
    Append,
    /// d (1 bit) = arrays a and b have the same size and elements
    Eq,
    /// keep at most `bound` elements of the array at a (an array assigned to a bounded queue)
    Truncate,
    /// reorder the elements of a in place (`sort`, `rsort`, `reverse`, `shuffle`)
    Order(OrderOp),
    /// d (1 bit) = array a has an element equal to c (all bits, x and z too)
    Contains,
    /// d (1 bit) = array a has as many elements as the 32-bit value in c (else an error
    /// message: a fixed-size array of that many elements cannot take it)
    SizeIs,
    // bit streams (streaming concatenations of queues and dynamic arrays, IEEE 1800-2017
    // 11.4.14) are arrays of 1-bit elements, the stream's first bit first
    /// d = the stream of the bits of array a, whose elements are `from` bits wide (each
    /// element's msb first)
    ToBits {
        /// width of the elements of a
        from: u32,
    },
    /// d = an array of `w`-bit elements made from stream a: its bits in order, each
    /// element's msb first; the last element is filled up with 0 bits
    FromBits,
    /// append the bits of the `vw`-bit vector at c to stream a (msb first)
    PushBits {
        /// width of the vector
        vw: u32,
    },
    /// d (`vw` bits) = the first `vw` bits of stream a, removed (the msb first; bits the
    /// stream does not have are 0)
    TakeBits {
        /// width of the vector
        vw: u32,
    },
    /// d = an array of the 32-bit value in c `w`-bit elements made from the first bits of
    /// stream a, removed (as `FromBits`)
    TakeElems,
    /// reorder stream a in place for `<< k`: cut into blocks of `k` bits from its right end
    /// (`from_left`: from its left end, which undoes it), the blocks in reverse order
    Blocks {
        /// the block size in bits
        k: u32,
        /// reorder from the left end (undoes the reordering)
        from_left: bool,
    },
    /// a[b + i] = c[i] for each element of array c; a grows as needed (new elements are
    /// default values)
    Place,
}

/// The ordering methods of `HeapOp::Order` (IEEE 1800-2017 7.12.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderOp {
    /// ascending (`desc`: descending) by value; `signed` vector elements
    Sort {
        /// descending
        desc: bool,
        /// signed vector elements
        signed: bool,
    },
    /// `sort with (e)` / `rsort with (e)`: by the keys in array b (`kw`-bit elements of
    /// kind `key`, one per element of a)
    SortBy {
        /// descending
        desc: bool,
        /// signed vector keys
        signed: bool,
        /// the kind of the keys
        key: ElemKind,
        /// width of the keys
        kw: u32,
    },
    /// reverse array a in place
    Reverse,
    /// shuffle array a in place (the process's random number generator)
    Shuffle,
}

/// Operations on strings (handles, `Program::strings`) in `Instr::Str`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrOp {
    /// d = the string of the `w`-bit vector at a (its characters, NUL bytes dropped)
    FromVec,
    /// d (`w` bits) = the characters of a, the last one in the low byte
    ToVec,
    /// d = a b
    Concat,
    /// d = a repeated b (32-bit) times
    Repl,
    /// d = the strings of the queue or dynamic array a, one after another (a stream of them,
    /// IEEE 1800-2017 11.4.14)
    Join,
    /// d (1 bit) = a op b, lexicographic
    Cmp(CmpOp),
    /// d (32 bits) = a.len()
    Len,
    /// d (8 bits) = a[b] (b: 32-bit signed), 0 outside
    Getc,
    /// d = a with character b (32-bit signed) set to c (8 bits); unchanged outside or for 0
    Putc,
    /// d = a in upper case
    Upper,
    /// d = a in lower case
    Lower,
    /// d = a.substr(b, c) (32-bit signed bounds)
    Substr,
    /// d (32 bits, signed) = a.compare(b) / a.icompare(b)
    Compare,
    /// (as `Compare`, ignoring case)
    Icompare,
    /// d (`w` bits) = a.atoi() and co.
    Atoi,
    /// (as `Atoi`, hexadecimal)
    Atohex,
    /// (as `Atoi`, octal)
    Atooct,
    /// (as `Atoi`, binary)
    Atobin,
    /// d (real) = a.atoreal()
    Atoreal,
    /// d = the digits of the `w`-bit value a (c = 1: signed)
    Itoa,
    /// (as `Itoa`, hexadecimal)
    Hextoa,
    /// (as `Itoa`, octal)
    Octtoa,
    /// (as `Itoa`, binary)
    Bintoa,
    /// d = a (real) as text
    Realtoa,
}

/// A bytecode instruction. Operands are slots: word offsets of values in the flat memory
/// (`Program::mem`); a `w`-bit value takes `nw(w)` value words and as many unknown words.
#[derive(Clone, Debug)]
pub enum Instr {
    /// d = s
    Copy {
        /// destination slot
        d: u32,
        /// source slot
        s: u32,
        /// width in bits
        w: u32,
    },
    /// d (`dw` bits) = s (`sw` bits), extended or truncated
    Resize {
        /// destination slot
        d: u32,
        /// source slot
        s: u32,
        /// width of the source
        sw: u32,
        /// width of the destination
        dw: u32,
        /// sign-extend (else zero-extend)
        sign: bool,
    },
    /// d = op s
    Un {
        /// the operation
        op: UnOp,
        /// destination slot
        d: u32,
        /// source slot
        s: u32,
        /// width in bits
        w: u32,
    },
    /// d (1 bit) = reduction op of s
    Red {
        /// the operation
        op: RedOp,
        /// destination slot
        d: u32,
        /// source slot
        s: u32,
        /// width in bits
        w: u32,
    },
    /// d = a op b
    Bin {
        /// the operation
        op: BinOp,
        /// destination slot
        d: u32,
        /// first operand slot
        a: u32,
        /// second operand slot
        b: u32,
        /// width in bits
        w: u32,
    },
    /// d (1 bit) = a op b
    Cmp {
        /// the operation
        op: CmpOp,
        /// destination slot
        d: u32,
        /// first operand slot
        a: u32,
        /// second operand slot
        b: u32,
        /// width in bits
        w: u32,
    },
    /// d = a shifted by b
    Shift {
        /// the operation
        op: ShOp,
        /// destination slot
        d: u32,
        /// value slot
        a: u32,
        /// width of the value and the result
        w: u32,
        /// shift amount slot
        b: u32,
        /// width of the shift amount
        bw: u32,
    },
    /// d = a ** b
    Pow {
        /// destination slot
        d: u32,
        /// base slot
        a: u32,
        /// exponent slot
        b: u32,
        /// width of the base and the result
        w: u32,
        /// width of the exponent
        bw: u32,
        /// signed base and exponent
        signed: bool,
    },
    /// d = c ? t : f (an unknown c merges t and f bit by bit)
    Mux {
        /// destination slot
        d: u32,
        /// condition slot
        c: u32,
        /// width of the condition
        cw: u32,
        /// slot of the value when true
        t: u32,
        /// slot of the value when false
        f: u32,
        /// width of the values
        w: u32,
    },
    /// d = the concatenation of the parts
    Concat {
        /// destination slot
        d: u32,
        /// width of the result
        w: u32,
        /// the parts, most significant first: (slot, width)
        parts: Box<[(u32, u32)]>,
    },
    /// deposit the `sw`-bit value `s` at bit `off` of the `dw`-bit value `d` (other bits kept)
    Insert {
        /// the value written into
        d: u32,
        /// width of the destination
        dw: u32,
        /// the value deposited
        s: u32,
        /// width of the source
        sw: u32,
        /// bit offset in `d`
        off: u32,
    },
    /// d (`w` bits) = s[lsb +: w]
    Slice {
        /// destination slot
        d: u32,
        /// source slot
        s: u32,
        /// width of the source
        sw: u32,
        /// the lowest bit taken
        lsb: u32,
        /// width of the result
        w: u32,
    },
    /// d (`w` bits) = s[ix +: w] (x outside `s`)
    DynSlice {
        /// destination slot
        d: u32,
        /// source slot
        s: u32,
        /// width of the source
        sw: u32,
        /// the lowest bit taken (run time)
        ix: Index,
        /// width of the result
        w: u32,
    },
    /// d = sig[ix] (x outside the array)
    ArrRead {
        /// destination slot
        d: u32,
        /// the array
        sig: u32,
        /// the element index
        ix: Index,
    },
    /// store s into the target
    Store {
        /// the destination
        t: Target,
        /// slot of the value
        s: u32,
        /// how it stores
        mode: StoreMode,
    },
    /// jump
    Jmp {
        /// the jump target (pc)
        to: u32,
    },
    /// jump if the value is not true (zero, x or z)
    Jz {
        /// condition slot
        c: u32,
        /// width of the condition
        w: u32,
        /// the jump target (pc)
        to: u32,
    },
    /// suspend for s ticks
    Delay {
        /// slot of the delay (64-bit ticks)
        s: u32,
    },
    /// suspend until the event control fires
    Wait {
        /// the event control (`Program::ctls`)
        ctl: u32,
    },
    /// the process ends (it stays at this instruction)
    Halt,
    /// d = a system function's value
    SysF {
        /// the function
        f: SysFn,
        /// destination slot
        d: u32,
    },
    /// d (32 bits) = $clog2(s)
    Clog2 {
        /// destination slot
        d: u32,
        /// source slot
        s: u32,
        /// width in bits
        w: u32,
    },
    /// number of 1 bits (x/z bits do not count): `$countones` (32 bits), `$onehot` (mode 1:
    /// exactly one), `$onehot0` (mode 2: at most one)
    Ones {
        /// destination slot
        d: u32,
        /// source slot
        s: u32,
        /// width in bits
        w: u32,
        /// 0 `$countones`, 1 `$onehot`, 2 `$onehot0`
        mode: u8,
    },
    /// `$countbits`: the number of bits of `s` equal to one of the (1-bit, 4-state) control
    /// values in `ctl` (32 bits)
    CountBits {
        /// destination slot
        d: u32,
        /// source slot
        s: u32,
        /// width in bits
        w: u32,
        /// slots of the control values
        ctl: Box<[u32]>,
    },
    /// start the fork branches; join: 0 = join (all), 1 = join_any, 2 = join_none, 3 = as
    /// join_none, and a branch that starts with a `Wait` is waiting at once (the thread of an
    /// event-controlled nonblocking assignment: the event control counts from the statement)
    Fork {
        /// the branch processes
        children: Box<[u32]>,
        /// the join kind (see above)
        join: u8,
    },
    /// `wait fork`: suspend until the fork branches this process started have all ended
    WaitFork,
    /// before a fork block sets its automatic variables: the branches' frames (holding them)
    /// are saved, so that the new values do not overwrite a running instance's
    Evict {
        /// the branch processes whose frames are saved
        defs: Box<[u32]>,
    },
    /// disable the named blocks / tasks of `Program::disables[target]`
    Disable {
        /// index into `Program::disables`
        target: u32,
    },
    /// the `std::process` class (IEEE 1800-2017 9.7), see `ProcOp`
    Proc {
        /// the operation
        op: ProcOp,
        /// destination slot
        d: u32,
        /// the process handle operand
        a: u32,
    },
    /// re-evaluate the waiting processes that write `sig` (a released net takes its drivers'
    /// value again)
    Kick {
        /// the net
        sig: u32,
    },
    /// net resolution with drive strengths: per bit the strongest non-z drivers decide (x if
    /// they disagree); `drv`: (value slot, strength0, strength1), levels 0 (highz) .. 7 (supply)
    ResolveStr {
        /// destination slot
        d: u32,
        /// width of the net
        w: u32,
        /// the drivers: (value slot, strength0, strength1)
        drv: Box<[(u32, u8, u8)]>,
    },
    /// recursion: save memory ranges (lo, words) on the process's frame stack
    SaveFrame {
        /// the ranges: (first word, words)
        ranges: Box<[(u32, u32)]>,
    },
    /// a fork that a recursive call reaches again: save the words at each `(dst, src, words)`
    /// on the process's frame stack, then copy the words at `src` there (the fork block's
    /// variables of this call into those the branches read); `Unstash` restores them
    Stash {
        /// (dst, src, words)
        pairs: Box<[(u32, u32, u32)]>,
    },
    /// restore the words saved by the last `Stash`
    Unstash,
    /// the branches the next `Fork` starts read the `n` words at `dst` (the variables of
    /// the outer call): while one of them runs, those words are the forking process's `n`
    /// words at `src` (this call's), shared with it (`share`, a fork that waits for its
    /// branches), or a copy of them made now, shared by the branches (a fork whose call may
    /// return before they end)
    Bind {
        /// the words the branches read
        dst: u32,
        /// the forking call's words
        src: u32,
        /// number of words
        n: u32,
        /// share the words with the forking process (else a copy)
        share: bool,
    },
    /// recursion: call a subroutine at `entry`; its results go to `dsts` on return
    CallSub {
        /// the subroutine's first instruction
        entry: u32,
        /// where the results go (one per `RetSub` source)
        dsts: Box<[u32]>,
    },
    /// recursion: return; the values (slot, words) in `srcs` go to the caller's `dsts` after the
    /// saved frame is restored
    RetSub {
        /// the results: (slot, words)
        srcs: Box<[(u32, u32)]>,
    },
    /// copy `n` words from `s` to `d`, without events: an automatic variable's default value
    /// at the start of a call
    Reset {
        /// first destination word
        d: u32,
        /// first source word
        s: u32,
        /// number of words
        n: u32,
    },
    /// a call of shared subroutine `unit` (`Program::units`) begins: if the unit is active
    /// (recursion), its frame is saved; before the arguments are stored
    SaveUnit {
        /// the shared subroutine (`Program::units`)
        unit: u32,
    },
    /// run shared subroutine `unit` to its end (it cannot wait); its results go to `dsts`
    CallUnit {
        /// the shared subroutine (`Program::units`)
        unit: u32,
        /// where the results go (one per `RetUnit` source)
        dsts: Box<[u32]>,
    },
    /// the end of a shared subroutine: the values (slot, words) in `srcs` go to the caller's
    /// `dsts` after the frame saved by `SaveUnit` is restored
    RetUnit {
        /// the results: (slot, words)
        srcs: Box<[(u32, u32)]>,
    },
    /// a change event on `sig`: from the value `old` (an lsb code: 0, 1, 2 = z, 3 = x; the
    /// time-0 events of initial values, which may be edges), or without an edge (None)
    Touch {
        /// the signal
        sig: u32,
        /// (see above)
        old: Option<u8>,
    },
    /// d (64 bits) = a reference to the bits of target `t` (as resolved now: its indexes are
    /// read once): an array of one element (`HeapOp::Get`/`Set` with index 0, `w` = the
    /// target's width) whose element is those bits; a write through it is a blocking store
    /// (IEEE 1800-2017 13.5.2). Outside the signal: an element of its own, x
    SigRef {
        /// the reference
        d: u32,
        /// the bits referred to
        t: Target,
    },
    /// a write through the reference to an array element in slot `d` (`HeapOp::Ref`) also
    /// changes `sig`, the array variable: its waiters wake
    RefHome {
        /// the reference
        d: u32,
        /// the array variable
        sig: u32,
    },
    /// the `Wait` on `ctl` that follows also ends when what the reference in slot `r`
    /// (`SigRef`, `HeapOp::Ref`) refers to may have changed: the signal it refers to, the
    /// array variable of its element, or else any property or element write (the wait is
    /// a loop that looks at the value again)
    WatchRef {
        /// the reference
        r: u32,
        /// the control of the wait
        ctl: u32,
    },
    /// release / deassign: the bits of the target are no longer forced
    Unforce {
        /// the released target
        t: Target,
    },
    /// evaluate UDP table `table` for the 1-bit inputs `ins` (previous values in `prev`, updated)
    /// and the state / output in `q` (updated)
    Udp {
        /// the table (`Program::udps`)
        table: u32,
        /// the input slots
        ins: Box<[u32]>,
        /// the slots of the inputs' previous values
        prev: Box<[u32]>,
        /// the state / output slot
        q: u32,
    },
    /// integer (w bits) -> real; x/z bits count as 0
    IToR {
        /// destination slot
        d: u32,
        /// source slot
        s: u32,
        /// width of the integer
        w: u32,
        /// a signed integer
        signed: bool,
    },
    /// real -> integer of w bits (rounded half away from zero, or truncated toward zero)
    RToI {
        /// destination slot
        d: u32,
        /// source slot
        s: u32,
        /// width of the result
        w: u32,
        /// truncate (else round)
        trunc: bool,
    },
    /// d = a op b (reals)
    RBin {
        /// the operation
        op: RealOp,
        /// destination slot
        d: u32,
        /// first operand slot
        a: u32,
        /// second operand slot
        b: u32,
    },
    /// d = -s (real)
    RNeg {
        /// destination slot
        d: u32,
        /// source slot
        s: u32,
    },
    /// real comparison (Eq, Ne, Lt, Le, Gt, Ge), 1-bit result
    RCmp {
        /// the operation
        op: CmpOp,
        /// destination slot
        d: u32,
        /// first operand slot
        a: u32,
        /// second operand slot
        b: u32,
    },
    /// a delay in module units (real) -> simulation ticks (64-bit integer):
    /// round(v * 10^exp) (the module's precision) * 10^post
    RToTicks {
        /// destination slot
        d: u32,
        /// source slot
        s: u32,
        /// the module's precision exponent
        exp: u8,
        /// the power of ten after rounding
        post: u8,
    },
    /// a system task (or one with side effects)
    Sys(Box<SysTask>),
    /// a string operation; unused operands are NONE
    Str {
        /// the operation
        op: StrOp,
        /// destination slot
        d: u32,
        /// first operand slot
        a: u32,
        /// second operand slot
        b: u32,
        /// third operand slot
        c: u32,
        /// width of a vector operand or result
        w: u32,
    },
    /// an operation on a queue or dynamic array of `w`-bit elements; unused operands are NONE;
    /// `at`: the source location for warnings (`Program::locs`)
    Heap {
        /// the operation
        op: HeapOp,
        /// destination slot
        d: u32,
        /// first operand slot
        a: u32,
        /// second operand slot
        b: u32,
        /// third operand slot
        c: u32,
        /// width of the elements
        w: u32,
        /// the element type
        t: HeapTy,
        /// source location for warnings (`Program::locs`)
        at: u32,
    },
    /// an operation on an associative array of `w`-bit elements with keys of type `key`
    /// (slot `b`); `x` as for `Heap`
    Assoc {
        /// the operation
        op: AssocOp,
        /// destination slot
        d: u32,
        /// first operand slot
        a: u32,
        /// second operand slot (the key)
        b: u32,
        /// third operand slot
        c: u32,
        /// width of the elements
        w: u32,
        /// the key type
        key: KeyKind,
        /// 4-state elements
        x: bool,
        /// source location for warnings (`Program::locs`)
        at: u32,
    },
    /// an operation on class objects; unused operands are NONE
    Obj {
        /// the operation
        op: ObjOp,
        /// destination slot
        d: u32,
        /// first operand slot
        a: u32,
        /// second operand slot
        b: u32,
        /// bit offset of the property in the object
        off: u32,
        /// width of the property (the class for `New`)
        w: u32,
    },
    /// an operation on event objects; unused operands are NONE
    Ev {
        /// the operation
        op: EvOp,
        /// destination slot
        d: u32,
        /// first operand slot
        a: u32,
    },
    /// concurrent assertions
    Assert(AssertOp),
}

/// Operations of concurrent assertions (`Instr::Assert`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssertOp {
    /// a tick of assertion `id` (`Program::asserts`) without local variables: its leaves
    /// are the bits of the `n`-bit value at `leaves`, its values in their variables
    /// (`AssertDef::values`); the counts go to `AssertDef::counts`
    Tick {
        /// the assertion (`Program::asserts`)
        id: u32,
        /// slot of the leaf bits
        leaves: u32,
        /// number of leaf bits
        n: u32,
        /// slot of a 1-bit value: a new attempt starts only if it is 1 (`expect`); NONE: at
        /// each tick
        start: u32,
    },
    /// a tick of assertion `id` with local variables begins (`Run`, `Next`, `Feed` follow)
    Begin {
        /// the assertion (`Program::asserts`)
        id: u32,
        /// as for `Tick`
        start: u32,
    },
    /// step the attempts of assertion `id`: the 1-bit `done` is 1 if the step completed
    /// (the counts are in `AssertDef::counts`), 0 if frames are to be evaluated first
    Run {
        /// the assertion (`Program::asserts`)
        id: u32,
        /// slot of the 1-bit result
        done: u32,
    },
    /// the next frame of assertion `id` to evaluate goes to its local variables; the 1-bit
    /// `got` is 0 if there is none
    Next {
        /// the assertion (`Program::asserts`)
        id: u32,
        /// slot of the 1-bit result
        got: u32,
    },
    /// the evaluation of the frame `Next` gave: the `n` leaf bits at `leaves`, the values
    /// in their variables
    Feed {
        /// the assertion (`Program::asserts`)
        id: u32,
        /// slot of the leaf bits
        leaves: u32,
        /// number of leaf bits
        n: u32,
    },
    /// the next subroutine call of a match item of assertion `id` to run: its arguments go
    /// to their values' variables, the 32-bit `which` gets the call's index plus one (0:
    /// none left)
    Call {
        /// the assertion (`Program::asserts`)
        id: u32,
        /// slot of the 32-bit result
        which: u32,
    },
    /// `disable iff`: the running attempts of assertion `id` end
    Disable {
        /// the assertion (`Program::asserts`)
        id: u32,
    },
    /// a procedural assertion `id` is reached (16.14.6.1): an attempt is queued, with the
    /// values of its captured variables (`AssertDef::captures`, in their local variables)
    Queue {
        /// the assertion (`Program::asserts`)
        id: u32,
    },
    /// the procedure of procedural assertions `ids` runs again: the attempts they queued
    /// in this time step are dropped (16.14.6.2)
    Flush {
        /// the assertions (`Program::flushes` index)
        ids: u32,
    },
    /// the next outcome of assertion `id` (with captured values) whose action block is to
    /// run: its frame goes to the local variables, the 32-bit `which` gets 1 (passed), 2
    /// (failed) or 0 (none left)
    Outcome {
        /// the assertion (`Program::asserts`)
        id: u32,
        /// slot of the 32-bit result
        which: u32,
    },
    /// the condition of asynchronous abort `k` (`PropDef::Abort`) of assertion `id` became
    /// true: the attempts it decides end; the numbers of passes and failures go to the
    /// 32-bit `pass` and `fail`
    Abort {
        /// the assertion (`Program::asserts`)
        id: u32,
        /// the abort
        k: u32,
        /// slot of the 32-bit number of passes
        pass: u32,
        /// slot of the 32-bit number of failures
        fail: u32,
    },
    /// simulation ends: the running attempts of assertion `id` end (strong sequences that
    /// have not matched fail); the counts go to `AssertDef::counts`
    Finish {
        /// the assertion (`Program::asserts`)
        id: u32,
    },
    /// the process waits for the Reactive region of this time step (action blocks)
    Reactive,
    /// the process waits for the Observed region of this time step (end points of sequences)
    Observed,
    /// action process `proc` of a deferred assertion runs (from its start) in the Reactive
    /// region, or the Postponed one: once, also when scheduled again before it runs
    Defer {
        /// the action process
        proc: u32,
        /// run in the Postponed region (else the Reactive one)
        postponed: bool,
    },
}

/// Operations of `Instr::Proc`. A process is named by a 64-bit id, (incarnation << 32) |
/// (process + 1): a fork branch started again is another process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcOp {
    /// d (64 bits) = the id of the running process
    Self_,
    /// d (32 bits) = the state of process a: 0 finished, 1 running, 2 waiting, 3
    /// suspended, 4 killed
    Status,
    /// end process a and the fork branches it started
    Kill,
    /// suspend until process a has ended
    Await,
    /// stop process a from running until it is resumed (IEEE 1800-2017 9.7)
    Suspend,
    /// let suspended process a run again
    Resume,
    /// seed the random number generator of process a with the 32-bit value d (IEEE
    /// 1800-2017 18.13.3)
    Srandom,
    /// d (a string) = the state of process a's random number generator (18.13.4)
    GetRandstate,
    /// the state of process a's random number generator = the string d, as
    /// `GetRandstate` gave it (18.13.5)
    SetRandstate,
}

/// Operations on event objects in `Instr::Ev` (IEEE 1800-2017 15.5.5). An event variable
/// that is no module's (a class property) holds a 64-bit handle of one, 0 being `null`;
/// assigning it makes both names refer to the same event. Event objects are never freed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvOp {
    /// d (64 bits) = a new event object
    New,
    /// trigger event a (null: nothing): the processes waiting for it wake
    Trigger,
    /// d (1 bit) = event a was triggered in this time step (`.triggered`)
    Triggered,
    /// the `Wait` that follows also ends when event a (null: never) is triggered
    Arm,
}

/// Operations on class objects in `Instr::Obj`. An object is on the simulator's heap; a
/// handle (64 bits) refers to it, 0 being `null`. Objects are shared, never freed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjOp {
    /// d = a new object of class `w` (`Program::classes`)
    New,
    /// d (`w` bits) = bits `off..off + w` of object a (x when a is null)
    Get,
    /// bits `off..off + w` of object a = b (no change when a is null)
    Set,
    /// d = a new object with the class and properties of object a (null: null)
    Copy,
    /// d (32 bits) = the class of object a (all ones for null)
    Class,
    /// d (`w` bits) = element b (a 32-bit index; x/z or outside 0..n: x) of the array of n
    /// `w`-bit elements at bit `off` of object a
    GetAt(u32),
    /// element d (a 32-bit index; x/z or outside 0..n: no change) of the array of n `w`-bit
    /// elements at bit `off` of object a = b
    SetAt(u32),
    /// seed the random number generator of object a with the 32-bit value b (IEEE
    /// 1800-2017 18.13.3)
    Srandom,
    /// d (a string) = the state of object a's random number generator (18.13.4)
    GetRandstate,
    /// the state of object a's random number generator = the string b (18.13.5)
    SetRandstate,
}

/// The array of an `Instr::Heap`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeapTy {
    /// the element type
    pub elem: ElemKind,
    /// a queue (its operations warn about indexes outside it: 7.10.1 makes them no-ops, the
    /// warning says so)
    pub queue: bool,
    /// the most elements a bounded queue (`[$:N]`, N + 1) holds; 0: unbounded
    pub bound: u32,
    /// an element outside the array reads as x (4-state vectors), else as 0
    pub x: bool,
}

/// The element type of an array.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ElemKind {
    /// a vector of up to 64 bits (or wider: the element width)
    Vec,
    /// a `real`
    Real,
    /// a `string` (handle)
    Str,
}

/// Operations on associative arrays in `Instr::Assoc` (objects on the heap as for
/// `HeapOp`; `HeapOp::Copy` and `Free` work on them too). `a` is the slot of a handle, `b`
/// of a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssocOp {
    /// d (32 bits) = the number of entries
    Num,
    /// d = a[b]; the default value for a key without an entry
    Get,
    /// a[b] = c
    Set,
    /// d (32 bits) = 1 if key b has an entry, else 0
    Exists,
    /// remove the entry of key b (NONE: all entries)
    Delete,
    /// c = the first / last key (d (32 bits) = 1), or c = b when there is none (d = 0)
    First,
    /// (as `First`)
    Last,
    /// c = the key after / before b (d = 1), or c = b when there is none (d = 0)
    Next,
    /// (as `Next`)
    Prev,
    /// c is the value read for keys without an entry (`'{default: v}`, IEEE 1800-2017 7.9.11)
    SetDefault,
}

/// The key type of an associative array.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyKind {
    /// a string (handle)
    Str,
    /// an integer of `w` (at most 64) bits
    Int {
        /// width in bits
        w: u32,
        /// signed (keys order as signed numbers)
        signed: bool,
    },
    /// a value of an unpacked type (a struct) of `w` bits: equal keys have equal bits and
    /// arrays with equal contents (string members are interned handles); keys order
    /// arbitrarily but consistently (IEEE 1800-2017 7.8.1)
    Value {
        /// width in bits
        w: u32,
        /// its layout (`Program::key_layouts`)
        layout: u32,
    },
}
