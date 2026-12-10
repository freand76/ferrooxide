//! Subroutines compiled once and called from any process (units): calls, their frames and waiters.

use super::*;

impl Sim {
    /// A call of shared subroutine `u` begins (before its arguments are stored): a new
    /// activation gets the unit's frame, the one in memory is saved. Returns true if the
    /// calls nest too deeply (the simulation stops).
    pub(super) fn save_unit(&mut self, u: u32) -> bool {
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
    pub(super) fn unit_resident(&mut self, u: u32, act: u64) {
        let r = self.unit_res[u as usize];
        if r == act {
            return;
        }
        // (a branch's captured variables inside the frame: saved before the swap overwrites
        // them)
        if !self.unit_branches[u as usize].is_empty() {
            for k in 0..self.unit_branches[u as usize].len() {
                let d = self.unit_branches[u as usize][k];
                let q = self.resident[d as usize];
                if q != FRAME_FREE && q != FRAME_OFF {
                    let v = self.frame_words(d);
                    self.saved_frames.insert(q, v);
                    self.resident[d as usize] = FRAME_FREE;
                }
            }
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
    pub(super) fn unit_end(&mut self, u: u32, act: u64) {
        if let Some(r) = self.unit_refs.get_mut(&act) {
            // (fork branches still use its frame)
            r.1 = true;
            return;
        }
        self.unit_drop(u, act);
    }

    /// Drop activation `act` of unit `u`: its frame is no longer in memory or saved.
    pub(super) fn unit_drop(&mut self, u: u32, act: u64) {
        if self.unit_res[u as usize] == act {
            self.unit_res[u as usize] = 0;
        }
        if let Some(v) = self.unit_saved.remove(&act) {
            self.unit_saved_words -= v.len();
        }
    }

    /// Every call of a shared subroutine is abandoned (the simulation stops).
    pub(super) fn unit_reset(&mut self) {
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
    pub(super) fn unit_unbind(&mut self, p: u32) {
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
    pub(super) fn wake_unit_waiters(&mut self, ctl: u32) {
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
    pub(super) fn call_unit(&mut self, p: u32, u: u32, dsts: &[u32], pc: usize) -> bool {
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
                        // (the results go to the caller's frame: its activation in memory,
                        // not another one that ran while this call waited)
                        match self.unit_chain.last() {
                            Some(c) => self.unit_resident(c.unit, c.act),
                            None => {
                                if let Some(&(bu, bact)) = self.ubinds.get(&p) {
                                    self.unit_resident(bu, bact);
                                }
                            }
                        }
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
                        // (a control without triggers: only `WatchRef` ends the wait)
                        if !self.prog.ctls[*ctl as usize].triggers.is_empty() {
                            self.unit_waiters.entry(*ctl).or_default().push(p);
                        }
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
    pub(super) fn unit_suspend(&mut self, p: u32, gen: u32, at: u32) -> bool {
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
}

/// Per shared subroutine: whether it can suspend (it waits, or calls one that can).
pub(super) fn unit_waits(prog: &Program) -> Vec<bool> {
    // (an imported task may wait in an exported task it calls)
    let mut w: Vec<bool> = prog
        .units
        .iter()
        .map(|u| u.code.iter().any(|i| matches!(i, Instr::Wait { .. } | Instr::Delay { .. } | Instr::Proc { .. }) || matches!(i, Instr::Sys(t) if matches!(&**t, crate::SysTask::Dpi(c) if c.is_task))))
        .collect();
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
