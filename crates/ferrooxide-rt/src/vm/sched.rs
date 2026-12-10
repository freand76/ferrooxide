//! The scheduler: time steps, notification of changes, stores and their updates (NBA, inertial), settling combinational processes, ranks and edge groups.

use super::*;

impl Sim {
    /// A released signal takes its drivers' value again: re-run the waiting processes that drive
    /// `sig`, or let it float (z) when nothing drives it.
    pub(super) fn kick(&mut self, sig: u32) {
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

    /// Run the current time step to its end: active, inactive, NBA, reactive and postponed regions,
    /// until nothing is left in them.
    pub(super) fn timestep(&mut self) {
        loop {
            // Combinational processes settle before the next active process runs (4.7 leaves
            // the order of active events open): continuous assignments propagate
            // "immediately", which decides the common `data = x; clk = 1;` testbench race in
            // the expected way, and at time 0 every combinational process reaches its first
            // wait before initial blocks change its inputs.
            if self.vpi_pending {
                // (VPI callbacks of value changes and delays: between active processes)
                self.vpi_run_pending();
                if self.finished {
                    return;
                }
            }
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
                // the time-0 run of always_comb blocks (9.2.2.2.2): after the inactive events
                // the first active pass scheduled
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
            // (IEEE 1800-2017 4.4.2.7: the Observed region finds the end points of sequences;
            // the Reactive region runs assertion action blocks, then the active regions again)
            if !self.observed.is_empty() {
                for (p, g) in std::mem::take(&mut self.observed) {
                    if self.procs[p as usize].gen == g {
                        self.push_active(p);
                    }
                }
                continue;
            }
            if !self.reactive.is_empty() {
                for (p, g) in std::mem::take(&mut self.reactive) {
                    if self.procs[p as usize].gen == g {
                        self.push_active(p);
                    }
                }
                continue;
            }
            if !self.vpi.rw.is_empty() {
                // (cbReadWriteSynch: when the regions that write are empty; they may run again)
                let ks = std::mem::take(&mut self.vpi.rw);
                self.vpi_fire(ks);
                if self.finished {
                    return;
                }
                continue;
            }
            break;
        }
        if !self.vpi.ro.is_empty() {
            // (cbReadOnlySynch: the values at the end of the time step)
            let ks = std::mem::take(&mut self.vpi.ro);
            self.vpi_fire(ks);
            if self.finished {
                return;
            }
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
    pub(super) fn record_history(&mut self) {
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

    /// Wake process `p` in the active region (FIFO).
    #[inline]
    pub(super) fn push_active(&mut self, p: u32) {
        let g = self.procs[p as usize].gen;
        self.active.push_back((p, self.seq, g));
        self.seq += 1;
    }

    /// Suspend `p` for `d` ticks (0: the inactive region of this time step).
    #[inline]
    pub(super) fn delay(&mut self, p: u32, d: u64) {
        let g = self.procs[p as usize].gen;
        if d == 0 {
            self.inactive.push((p, g));
        } else {
            self.future.entry(self.time + d).or_default().push(Fut::Wake(p, g));
        }
    }

    /// Bits [lsb, lsb + w) of `sig` are no longer forced; a net takes its drivers' value again
    /// at once.
    pub(super) fn unforce(&mut self, sig: u32, lsb: u32, w: u32) {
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

    /// A combinational process became pending: the settle is ordered by its first wake.
    #[inline]
    pub(super) fn comb_wake(&mut self) {
        if self.comb_seq == u64::MAX {
            self.comb_seq = self.seq;
            self.seq += 1;
        }
    }

    /// Run pending combinational processes in rank order. Returns true on $finish.
    #[inline]
    pub(super) fn settle(&mut self) -> bool {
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
    pub(super) fn dump_dirty(&mut self) {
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
    pub(super) fn push_small(&mut self, sig: u32, slot: u32, a: u64, b: u64) {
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
    pub(super) fn push_generic(&mut self, e: Nba) {
        let i = self.nba.len() as u32;
        self.nba.push(e);
        self.push_small(NONE, i, 0, 0);
    }

    /// The NBA region: apply the queued nonblocking stores in order.
    pub(super) fn apply_nba(&mut self) {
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
    pub(super) fn notify_insts(&mut self, lo: u32, hi: u32, vector: bool, old: u8, new: u8) {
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
    pub(super) fn notify(&mut self, sig: u32, old: u8) {
        let r = self.sigs[sig as usize];
        if let Some(st) = &mut self.genstats {
            let name = if (sig as usize) < self.prog.signals.len() { self.prog.signals[sig as usize].name.clone() } else { format!("vsig{sig}") };
            *st.entry(format!("notify {name} fan={} cfan={}", r.fan_hi - r.fan_lo, r.cfan_hi - r.cfan_lo)).or_default() += 1;
        }
        if r.parent != NONE {
            self.notify(r.parent, 0);
        }
        if self.vpi_on {
            self.vpi_changed(sig);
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
                if Some(f.ctl) == self.prog.watch_ctl {
                    self.wake_dyn_waiters(sig);
                } else if r.depth != 0 || edge_fires(f.edge, old, new) {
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
                // newest waiter first (4.7: the order is open)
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

    /// Signal `sig` changed (a trigger of `Program::watch_ctl`): the waits that
    /// `Instr::WatchRef` tied to it end (newest waiter first, as in `notify`).
    #[cold]
    #[inline(never)]
    fn wake_dyn_waiters(&mut self, sig: u32) {
        let Some(ws) = self.dyn_waiters.remove(&sig) else { return };
        let mut buf = Vec::new();
        for (q, ctl) in ws {
            let pr = &mut self.procs[q as usize];
            if pr.wait == ctl {
                pr.wait = NONE;
                if pr.class == ProcClass::Postponed {
                    self.postponed.push(q);
                } else {
                    buf.push((pr.wseq, q));
                }
            }
        }
        buf.sort_unstable_by_key(|w| std::cmp::Reverse(w.0));
        for (_, q) in buf {
            self.push_active(q);
        }
    }

    /// Process `p`'s wait on `ctl`, which comes next, also ends when what the reference
    /// in slot `r` refers to may have changed (`Instr::WatchRef`).
    #[cold]
    #[inline(never)]
    pub(super) fn watch_ref(&mut self, p: u32, r: u32, ctl: u32) {
        let o = self.hobj(r);
        let target = o.and_then(|o| o.sig.map(|s| s.0).or(o.home));
        let Some(mut sig) = target.or(self.prog.obj_sig) else { return };
        // (the outermost signal: a change of an element or alias notifies it too)
        while self.sigs[sig as usize].parent != NONE {
            sig = self.sigs[sig as usize].parent;
        }
        let procs = &self.procs;
        let w = self.dyn_waiters.entry(sig).or_default();
        // (entries of waits that have ended go)
        w.retain(|&(q, c)| procs[q as usize].wait == c);
        w.push((p, ctl));
    }

    /// Write `src` (planes of a `sw`-bit value) into a signal, notifying on change.
    pub(super) fn apply(&mut self, sig: u32, res: Res, src: &[u64], sw: u32) {
        if matches!(res, Res::Elem(_) | Res::ElemBits { .. }) && self.is_sparse(sig) {
            self.sparse_apply(sig, res, src, nw(sw));
            return;
        }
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
    pub(super) fn res_bits(&self, sig: u32, res: Res) -> Option<(u32, u32)> {
        match res {
            Res::Whole => Some((0, self.sigs[sig as usize].width)),
            Res::Bits { lsb, w, .. } => Some((lsb, w)),
            _ => None,
        }
    }

    /// An element of an array changed: notify its own signal if it has one, else the array.
    #[inline]
    pub(super) fn notify_elem(&mut self, sig: u32, e: u32) {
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
    pub(super) fn store_elem_part(&mut self, sig: u32, ea: u64, eb: u64, lsb: u8, w: u8, a: u64, b: u64) {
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
    pub(super) fn nba_elem(&mut self, sig: u32, ea: u64, eb: u64, a: u64, b: u64) {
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
    pub(super) fn store_part_wide(&mut self, sig: u32, slot: u32, lsb: u32, w: u8, n: u8, a: u64, b: u64) {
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
    pub(super) fn store_elem(&mut self, sig: u32, ea: u64, eb: u64, a: u64, b: u64) {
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
    pub(super) fn index(&self, ix: &Index) -> Option<i64> {
        let v = ops::read_index(&self.mem, ix.slot as usize, ix.w, ix.signed)?;
        Some(if ix.neg { ix.k.saturating_sub(v) } else { v.saturating_add(ix.k) })
    }

    /// Resolve a target to (signal, destination, source width).
    pub(super) fn resolve(&self, t: &Target) -> Option<(u32, Res, u32)> {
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
    pub(super) fn store(&mut self, t: &Target, s: u32, mode: StoreMode) {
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
                // (a sparse array's element: a copy of it)
                let held: Option<Vec<u64>> = match res {
                    Res::Elem(e) | Res::ElemBits { e, .. } if self.is_sparse(sig) => Some(self.sparse_elem(sig, e).to_vec()),
                    _ => None,
                };
                let (base, lsb0) = match res {
                    _ if held.is_some() => (0, match res {
                        Res::ElemBits { lsb, soff, .. } => lsb as i64 - soff as i64,
                        _ => 0,
                    }),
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
                    let old = held.as_deref().unwrap_or(&self.mem);
                    let (oa, ob) = if tb >= 0 && (tb as u32) < rs.width {
                        (ops::get_bits(old, base, tb as u32, 1), ops::get_bits(old, base + nws, tb as u32, 1))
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
                // the target: (signal, element (u32::MAX: none), lowest bit)
                let key = match res {
                    Res::Whole => (sig, u32::MAX, 0),
                    Res::Bits { lsb, .. } => (sig, u32::MAX, lsb),
                    Res::Elem(e) => (sig, e, 0),
                    Res::ElemBits { e, lsb, .. } => (sig, e, lsb),
                };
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

    /// Sampled values for the next time step (`Program::samples`).
    pub(super) fn sample(&mut self) {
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
}

/// The two-bit code (value, unknown) of bit 0 of a signal: for edge detection.
#[inline(always)]
pub(super) fn lsb_code(mem: &[u64], slot: u32, width: u32) -> u8 {
    let s = slot as usize;
    let n = nw(width);
    ((mem[s] & 1) | ((mem[s + n] & 1) << 1)) as u8
}

/// codes: 0=0, 1=1, 2=z, 3=x
#[inline(always)]
pub(super) fn edge_fires(edge: Edge, old: u8, new: u8) -> bool {
    match edge {
        Edge::Any => true,
        Edge::Pos => (old == 0 && new != 0) || (old >= 2 && new == 1),
        Edge::Neg => (old == 1 && new != 1) || (old >= 2 && new == 0),
    }
}

/// Ranks of the processes that can be evaluated in the combinational settle queue: level-sensitive
/// processes whose only suspension is one `Wait` (assigns, always @*, always_comb, ...). A process
/// gets a rank above every ranked process that writes a signal it reads. Processes in loops (and
/// everything else) get NONE and are scheduled through the normal active queue.
pub(super) fn comb_ranks(prog: &Program) -> Vec<u32> {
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
                // (an imported task may wait inside an exported task it calls)
                Instr::Sys(t) if matches!(&**t, SysTask::Finish { .. } | SysTask::Monitor { .. } | SysTask::Strobe { .. }) || matches!(&**t, SysTask::Dpi(c) if c.is_task) => {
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

/// Edge groups: clocked processes of the form `top: Wait ctl; body; Jmp top` (no other
/// suspension) with identical event-control triggers. When the triggers fire, all members run in
/// process order as one activation, which is the order they would have been woken in. Returns
/// the groups (their member processes) and the group of each process (or NONE).
pub(super) fn edge_groups(prog: &Program, ranks: &[u32]) -> (Vec<Vec<u32>>, Vec<u32>) {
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
            Instr::Sys(t) => !matches!(&**t, SysTask::Dpi(c) if c.is_task),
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

/// `FX_GENSTATS`: prints the signals that more than 50 event controls wait on, with the
/// processes that wait (most frequent names first) and the edges.
pub(super) fn report_fanout(prog: &Program) {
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
