//! The simulator's side of VPI (IEEE 1800-2017 clauses 36-38, `crate::vpi`): objects by
//! name, their values read and written.

use super::*;
use std::sync::atomic::{AtomicPtr, Ordering};

/// The simulator foreign code runs in (null: none): set while a DPI-C call runs, on the
/// simulator's thread, and kept while an imported task's thread runs (the simulator then
/// waits for it).
static VPI_SIM: AtomicPtr<Sim> = AtomicPtr::new(std::ptr::null_mut());

/// Make `s` the simulator VPI calls reach; the previous one.
pub(super) fn vpi_enter(s: *mut Sim) -> *mut Sim {
    VPI_SIM.swap(s, Ordering::SeqCst)
}

/// The simulator VPI calls reach, if foreign code runs in one.
///
/// # Safety
/// Only while the foreign code it runs makes the call: the simulator touches nothing of its
/// own until the call returns (`dpi_call`, `dpi_task_call`).
pub(crate) unsafe fn vpi_sim<'x>() -> Option<&'x mut Sim> {
    let p = VPI_SIM.load(Ordering::SeqCst);
    // SAFETY: (the caller's)
    (!p.is_null()).then(|| unsafe { &mut *p })
}

/// How `vpi_write` changes a value.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum VpiPut {
    /// as a blocking assignment would (vpiNoDelay)
    Deposit,
    /// force until released (vpiForceFlag)
    Force,
    /// release a force (vpiReleaseFlag)
    Release,
}

/// When the simulator calls a VPI callback (`crate::vpi::vpi_register_cb`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum VpiWhen {
    /// when this signal changes (cbValueChange; the callback compares the value)
    Change(u32),
    /// in the active region (cbAfterDelay)
    Now,
    /// before the events of its time (cbAtStartOfSimTime)
    Start,
    /// once the regions that write are empty (cbReadWriteSynch)
    ReadWrite,
    /// at the end of the time step (cbReadOnlySynch)
    ReadOnly,
    /// when the time next moves (cbNextSimTime)
    NextTime,
    /// before the processes start (cbEndOfCompile, cbStartOfSimulation)
    StartOfSim,
    /// at the end (cbEndOfSimulation)
    EndOfSim,
}

/// The VPI callbacks the simulator calls, by key, per kind.
#[derive(Default)]
pub(crate) struct VpiHooks {
    /// value-change callbacks per signal
    watch: HashMap<u32, Vec<u32>>,
    /// value-change callbacks whose signal changed (each once)
    changed: Vec<u32>,
    /// the watched signals that changed, in order (each once)
    changed_sigs: Vec<u32>,
    /// the signals of the changes whose callbacks are being called that have not had their
    /// turn yet, in order: a callback registered for one of them sees its change
    unseen: Vec<u32>,
    /// callbacks for the active region
    now: Vec<u32>,
    /// cbReadWriteSynch callbacks of this time step
    pub(super) rw: Vec<u32>,
    /// cbReadOnlySynch callbacks of this time step
    pub(super) ro: Vec<u32>,
    /// cbNextSimTime callbacks
    pub(super) next: Vec<u32>,
    /// cbStartOfSimulation callbacks
    pub(super) start_of_sim: Vec<u32>,
    /// cbEndOfSimulation callbacks
    pub(super) end_of_sim: Vec<u32>,
}

impl Sim {
    /// Call callback `key` at `w`, `delay` ticks from now (a time-step region only).
    pub(crate) fn vpi_schedule(&mut self, key: u32, w: VpiWhen, delay: u64) {
        if delay > 0 {
            self.future.entry(self.time + delay).or_default().push(Fut::Vpi(key, w));
            return;
        }
        let h = &mut self.vpi;
        match w {
            VpiWhen::Change(sig) => {
                h.watch.entry(sig).or_default().push(key);
                self.vpi_on = true;
            }
            VpiWhen::Now | VpiWhen::Start => {
                h.now.push(key);
                self.vpi_pending = true;
            }
            VpiWhen::ReadWrite => h.rw.push(key),
            VpiWhen::ReadOnly => h.ro.push(key),
            VpiWhen::NextTime => h.next.push(key),
            VpiWhen::StartOfSim => h.start_of_sim.push(key),
            VpiWhen::EndOfSim => h.end_of_sim.push(key),
        }
    }

    /// Callback `key` is removed: no longer called (a delayed one is dropped when due).
    pub(crate) fn vpi_unschedule(&mut self, key: u32) {
        let h = &mut self.vpi;
        for l in [&mut h.changed, &mut h.now, &mut h.rw, &mut h.ro, &mut h.next, &mut h.start_of_sim, &mut h.end_of_sim] {
            l.retain(|&k| k != key);
        }
        h.watch.retain(|_, l| {
            l.retain(|&k| k != key);
            !l.is_empty()
        });
        self.vpi_on = !h.watch.is_empty();
    }

    /// Signal `sig` changed: its value-change callbacks are due.
    #[cold]
    pub(super) fn vpi_changed(&mut self, sig: u32) {
        let Some(l) = self.vpi.watch.get(&sig) else { return };
        if !self.vpi.changed_sigs.contains(&sig) {
            self.vpi.changed_sigs.push(sig);
        }
        for &k in l {
            if !self.vpi.changed.contains(&k) {
                self.vpi.changed.push(k);
            }
        }
        self.vpi_pending = true;
    }

    /// Call the callbacks due in the active region.
    pub(super) fn vpi_run_pending(&mut self) {
        while self.vpi_pending && !self.finished {
            self.vpi_pending = false;
            let mut ks = std::mem::take(&mut self.vpi.changed);
            ks.append(&mut self.vpi.now);
            self.vpi.unseen = std::mem::take(&mut self.vpi.changed_sigs);
            self.vpi_fire(ks);
            self.vpi.unseen.clear();
        }
    }

    /// Whether `sig` changed and the callbacks of its change are still to come (when
    /// called as each signal changes, a callback registered now would see it).
    pub(crate) fn vpi_unseen(&self, sig: u32) -> bool {
        self.vpi.unseen.contains(&sig)
    }

    /// Value-change callback `key` is due now (registered for a change still to come).
    pub(crate) fn vpi_due(&mut self, key: u32) {
        self.vpi.changed.push(key);
        self.vpi_pending = true;
    }

    /// Call callbacks `ks`, in order; a value-change callback that stays registered keeps
    /// its watch.
    pub(super) fn vpi_fire(&mut self, ks: Vec<u32>) {
        let outer = vpi_enter(self as *mut Sim);
        for k in ks {
            // (the changes before this callback's have had their turn)
            if !self.vpi.unseen.is_empty() {
                let w = &self.vpi.watch;
                if let Some(i) = self.vpi.unseen.iter().position(|s| w.get(s).is_some_and(|l| l.contains(&k))) {
                    self.vpi.unseen.drain(..=i);
                }
            }
            let keep = crate::vpi::fire(k);
            if !keep && self.vpi.watch.values().any(|l| l.contains(&k)) {
                self.vpi_unschedule(k);
            }
            if self.finished {
                break;
            }
        }
        vpi_enter(outer);
    }

    /// Call system task or function `c` (`vpi_register_systf`): its result first 0.
    pub(super) fn vpi_systf(&mut self, c: &crate::vpi::VpiCall) {
        if let Some(r) = c.ret {
            let n = if r.real { 1 } else { nw(r.width) };
            self.mem[r.slot as usize..r.slot as usize + 2 * n].fill(0);
        }
        let outer = vpi_enter(self as *mut Sim);
        crate::vpi::call(c);
        vpi_enter(outer);
    }

    /// The words at `slot` (`n` of them).
    pub(crate) fn vpi_slot(&self, slot: u32, n: usize) -> Vec<u64> {
        self.mem[slot as usize..slot as usize + n].to_vec()
    }

    /// Set the words at `slot`.
    pub(crate) fn vpi_set_slot(&mut self, slot: u32, v: &[u64]) {
        self.mem[slot as usize..slot as usize + v.len()].copy_from_slice(v);
    }

    /// The text of the string at `slot`.
    pub(crate) fn vpi_str_at(&mut self, slot: u32) -> Vec<u8> {
        self.str_at(slot).to_vec()
    }

    /// The calls of VPI system tasks and functions in the design.
    pub(super) fn vpi_calls(&self) -> Vec<*const crate::vpi::VpiCall> {
        let mut v = Vec::new();
        for code in self.prog.procs.iter().map(|p| &p.code).chain(self.prog.units.iter().map(|u| &u.code)) {
            for i in code.iter() {
                if let Instr::Sys(t) = i {
                    if let crate::SysTask::Vpi(c) = &**t {
                        v.push(c as *const _);
                    }
                }
            }
        }
        v
    }

    /// Before the processes start: the libraries' registrations made before the simulator
    /// existed, the compiletf routines of the calls, then cbEndOfCompile and
    /// cbStartOfSimulation.
    pub(super) fn vpi_start(&mut self) {
        for (k, w, d) in crate::vpi::take_pending() {
            self.vpi_schedule(k, w, d);
        }
        let calls = self.vpi_calls();
        if !calls.is_empty() {
            let outer = vpi_enter(self as *mut Sim);
            for c in calls {
                // SAFETY: the program's code, which lives as long as the simulator
                crate::vpi::compile(unsafe { &*c });
            }
            vpi_enter(outer);
        }
        let ks = std::mem::take(&mut self.vpi.start_of_sim);
        self.vpi_fire(ks);
    }

    /// The signal named `name` (full hierarchical name).
    pub(crate) fn vpi_signal(&self, name: &str) -> Option<u32> {
        self.prog.names.iter().find(|(n, _)| n == name).map(|x| x.1)
    }

    /// Port `k`.
    pub(crate) fn vpi_port(&self, k: u32) -> &crate::PortInfo {
        &self.prog.vpi_ports[k as usize]
    }

    /// The ports of instance `scope`, in order.
    pub(crate) fn vpi_ports_of(&self, scope: &str) -> Vec<u32> {
        (0..self.prog.vpi_ports.len() as u32).filter(|&k| self.prog.vpi_ports[k as usize].scope == scope).collect()
    }

    /// Parameter `k`.
    pub(crate) fn vpi_param(&self, k: u32) -> &crate::ParamInfo {
        &self.prog.params[k as usize]
    }

    /// The parameter named `name` (full hierarchical name).
    pub(crate) fn vpi_param_named(&self, name: &str) -> Option<u32> {
        self.prog.params.iter().position(|p| p.name == name).map(|k| k as u32)
    }

    /// The parameters declared directly in scope `scope`.
    pub(crate) fn vpi_params_in(&self, scope: &str) -> Vec<u32> {
        let pre = format!("{scope}.");
        (0..self.prog.params.len() as u32).filter(|&k| self.prog.params[k as usize].name.strip_prefix(&pre).is_some_and(|r| !r.contains('.'))).collect()
    }

    /// Whether `name` is an instance (or a top module).
    pub(crate) fn vpi_is_scope(&self, name: &str) -> bool {
        self.prog.cells.contains_key(name) || self.prog.vpi_scopes.contains_key(name)
    }

    /// Whether scope `name` is a package.
    pub(crate) fn vpi_is_package(&self, name: &str) -> bool {
        self.prog.vpi_packages.contains(name)
    }

    /// Whether scope `name` is a generate block (Some(true)) or a named block (Some(false)).
    pub(crate) fn vpi_block(&self, name: &str) -> Option<bool> {
        self.prog.vpi_scopes.get(name).copied()
    }

    /// The module of instance `name`.
    pub(crate) fn vpi_module_of(&self, name: &str) -> Option<&str> {
        self.prog.cells.get(name).map(|s| s.as_str())
    }

    /// The instances and top modules.
    pub(crate) fn vpi_scopes(&self) -> Vec<String> {
        let mut v: Vec<String> = self.prog.cells.keys().chain(self.prog.vpi_scopes.keys()).cloned().collect();
        v.sort();
        v
    }

    /// The identifier of `sig` when it was declared with an escaped identifier that is no
    /// simple one (with its dots and brackets, without the backslash).
    pub(crate) fn vpi_escaped(&self, sig: u32) -> Option<&str> {
        self.prog.vpi_escaped.get(&sig).map(|s| s.as_str())
    }

    /// Whether `sig` is a vector of one bit (declared with a range).
    pub(crate) fn vpi_vector1(&self, sig: u32) -> bool {
        self.prog.vpi_vectors.contains(&sig)
    }

    /// Whether `sig` is a 2-state variable.
    pub(crate) fn vpi_two_state(&self, sig: u32) -> bool {
        self.prog.vpi_two_state.contains(&sig)
    }

    /// The names and signals of all nets and variables (one name per signal: its own; not
    /// the results of functions).
    pub(crate) fn vpi_names(&self) -> Vec<(String, u32)> {
        self.prog.names.iter().filter(|(_, s)| !self.prog.vpi_results.contains(s)).cloned().collect()
    }

    /// The unpacked dimensions of array `sig`, (left, right) each, outermost first (none
    /// for a signal that is no array).
    pub(crate) fn vpi_dims(&self, sig: u32) -> Vec<(i64, i64)> {
        let i = &self.prog.signals[sig as usize];
        match self.prog.vpi_dims.get(&sig) {
            Some(d) => d.clone(),
            None if i.depth > 0 => vec![(i.arr_lo, i.arr_lo + i.depth as i64 - 1)],
            None => Vec::new(),
        }
    }

    /// The packed dimensions of vector `sig` (of an element of an array), (left, right)
    /// each, outermost first.
    pub(crate) fn vpi_packed(&self, sig: u32) -> Vec<(i64, i64)> {
        let i = &self.prog.signals[sig as usize];
        self.prog.vpi_packed.get(&sig).cloned().unwrap_or_else(|| vec![(i.msb, i.lsb)])
    }

    /// A signal's declaration.
    pub(crate) fn vpi_info(&self, sig: u32) -> &SignalInfo {
        &self.prog.signals[sig as usize]
    }

    /// The value and unknown planes of `sig` (element `elem` of an array).
    pub(crate) fn vpi_read(&mut self, sig: u32, elem: Option<u32>) -> Vec<u64> {
        let r = self.sigs[sig as usize];
        let n = 2 * nw(r.width);
        match elem {
            Some(e) if self.is_sparse(sig) => self.sparse_elem(sig, e)[..n].to_vec(),
            Some(e) => {
                let s = r.slot as usize + e as usize * n;
                self.mem[s..s + n].to_vec()
            }
            None => self.mem[r.slot as usize..r.slot as usize + n].to_vec(),
        }
    }

    /// The text of string variable `sig`.
    pub(crate) fn vpi_read_str(&mut self, sig: u32) -> Vec<u8> {
        let slot = self.sigs[sig as usize].slot;
        self.str_at(slot).to_vec()
    }

    /// The handle of string `b` (for a string variable's value).
    pub(crate) fn vpi_intern(&mut self, b: &[u8]) -> u64 {
        self.intern(b)
    }

    /// Change `sig` (element `elem` of an array) to the value with planes `planes`: deposit,
    /// force or release (a whole signal only).
    pub(crate) fn vpi_write(&mut self, sig: u32, elem: Option<u32>, planes: &[u64], how: VpiPut) -> Result<(), String> {
        let w = self.sigs[sig as usize].width;
        match (how, elem) {
            (VpiPut::Deposit, None) => self.apply(sig, Res::Whole, planes, w),
            (VpiPut::Deposit, Some(e)) => self.apply(sig, Res::Elem(e), planes, w),
            (VpiPut::Force, None) => {
                if !self.prog.signals[sig as usize].forced {
                    return Err("it cannot be forced (load foreign code that calls vpi_put_value)".into());
                }
                // (the value goes through the scratch words, which a process running a
                // DPI-C call may still need: kept)
                let n = 2 * nw(w);
                let saved = self.mem[..n].to_vec();
                self.mem[..n].copy_from_slice(&planes[..n]);
                self.store(&Target::Whole { sig }, 0, StoreMode::Force);
                self.mem[..n].copy_from_slice(&saved);
            }
            (VpiPut::Release, None) => self.release(sig),
            _ => return Err("an element of an array cannot be forced or released".into()),
        }
        Ok(())
    }

    /// Write `planes` to `sig` (element `elem`, bits `pos`: lowest, count) `delay` ticks from now
    /// (none: in this time step's NBA region); an inertial write replaces the pending inertial
    /// write of the same place.
    pub(crate) fn vpi_write_later(&mut self, sig: u32, elem: Option<u32>, pos: Option<(u32, u32)>, planes: &[u64], delay: u64, inertial: bool) {
        let w = self.sigs[sig as usize].width;
        let (res, sw) = match (elem, pos) {
            (None, None) => (Res::Whole, w),
            (Some(e), None) => (Res::Elem(e), w),
            (None, Some((b, pw))) => (Res::Bits { lsb: b, w: pw, soff: 0 }, pw),
            (Some(e), Some((b, pw))) => (Res::ElemBits { e, lsb: b, w: pw, soff: 0 }, pw),
        };
        let val: Box<[u64]> = planes.into();
        let at = self.time + delay;
        if delay == 0 {
            if inertial {
                self.inertial.remove(&(sig, elem.unwrap_or(u32::MAX), pos.map_or(0, |p| p.0)));
            }
            let off = self.nba_vals.len() as u32;
            self.nba_vals.extend_from_slice(&val);
            self.push_generic(super::Nba { sig, res, off, sw });
        } else if inertial {
            let key = (sig, elem.unwrap_or(u32::MAX), pos.map_or(0, |p| p.0));
            self.inertial_seq = self.inertial_seq.wrapping_add(1);
            let gen = self.inertial_seq;
            self.inertial.insert(key, PendingInertial { gen, val: val.clone() });
            self.future.entry(at).or_default().push(Fut::Inertial { key, gen, sig, res, sw, val });
        } else {
            self.future.entry(at).or_default().push(Fut::Put { sig, res, sw, val });
        }
    }

    /// The simulation time in ticks of the precision, and the precision (a power of 10 of
    /// seconds).
    pub(crate) fn vpi_time(&self) -> (u64, i32) {
        (self.time, self.prog.precision)
    }

    /// Text from foreign code to the simulation's output (`vpi_printf`).
    pub(crate) fn vpi_print(&mut self, text: &[u8]) {
        let _ = self.out.write_all(text);
        let _ = self.out.flush();
    }

    /// `vpi_control(vpiFinish)` / `vpiStop`: the simulation ends when the call returns.
    pub(crate) fn vpi_finish(&mut self) {
        self.finished = true;
    }
}
