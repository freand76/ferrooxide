//! Process execution: instances and frames, the interpreter loop, fork, disable, process lifetime.

use super::*;

impl Sim {
    /// The process definition (code) that process or instance `p` runs.
    #[inline(always)]
    pub(super) fn def(&self, p: u32) -> u32 {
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
    pub(super) fn new_instance(&mut self, d: u32) -> Option<u32> {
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
    pub(super) fn make_resident(&mut self, d: u32, q: u32) {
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

    /// The current contents of branch `d`'s frame.
    pub(super) fn frame_words(&self, d: u32) -> Vec<u64> {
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
    pub(super) fn instance_done(&mut self, p: u32) {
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
    pub(super) fn proc_done(&mut self, p: u32) {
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
    pub(super) fn proc_end(&mut self, p: u32, state: u8) {
        let g = self.procs[p as usize].gen;
        if self.handed.remove(&(p, g)) {
            self.proc_ends.insert((p, g), state);
        }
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
    pub(super) fn proc_of(&self, id: u64) -> Option<(u32, u32)> {
        let p = (id & 0xffff_ffff) as u32;
        (p > 0 && (p as usize) <= self.procs.len()).then(|| (p - 1, (id >> 32) as u32))
    }

    /// `Instr::Proc` for process `p`. Returns true if `p` suspended or ended.
    pub(super) fn exec_proc(&mut self, p: u32, op: ProcOp, d: u32, a: u32, pc: usize) -> bool {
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
                self.handed.insert((p, self.procs[p as usize].gen));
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
                        None if self.suspended.get(&t.0).is_some_and(|su| su.gen == t.1) => 3,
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
                    if !self.dpi_tasks.is_empty() {
                        self.dpi_disable(q);
                    }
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
            ProcOp::Suspend => {
                let Some(t) = target.filter(|&t| ended(self, t).is_none()) else { return false };
                if self.suspended.get(&t.0).is_some_and(|su| su.gen == t.1) {
                    return false;
                }
                let pr = &mut self.procs[t.0 as usize];
                if t.0 == p {
                    // (it continues after the call when resumed)
                    pr.pc = pc as u32;
                    pr.wait = NONE;
                    self.suspended.insert(p, Susp { gen: t.1, wait: NONE, held: true });
                    return true;
                }
                let wait = if pr.wait != NONE && (pr.wait as usize) < self.prog.ctls.len() { pr.wait } else { NONE };
                if wait != NONE {
                    pr.wait = PARKED;
                }
                self.suspended.insert(t.0, Susp { gen: t.1, wait, held: false });
            }
            ProcOp::Resume => {
                let Some(t) = target else { return false };
                let Some(su) = self.suspended.get(&t.0).copied().filter(|su| su.gen == t.1) else { return false };
                self.suspended.remove(&t.0);
                if su.held {
                    self.push_active(t.0);
                } else if su.wait != NONE {
                    // waiting again on its event control; a `wait (cond)` evaluates the
                    // condition again at once (9.7)
                    let ctl = &self.prog.ctls[su.wait as usize];
                    let (level, unit) = (ctl.level, ctl.proc == UNIT_PROC);
                    let pr = &mut self.procs[t.0 as usize];
                    if level {
                        pr.wait = NONE;
                        self.push_active(t.0);
                    } else {
                        pr.wait = su.wait;
                        if unit {
                            self.unit_waiters.entry(su.wait).or_default().push(t.0);
                        }
                    }
                }
            }
        }
        false
    }

    /// Start fork branches. Returns true if the parent waits for them.
    pub(super) fn fork(&mut self, p: u32, children: &[u32], join: u8) -> bool {
        let no = self.procs[p as usize].forks.wrapping_add(1);
        self.procs[p as usize].forks = no;
        let bind = self.pending_bind.take();
        // IEEE leaves the order open (9.3.2); the branches start last to first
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
            // the fork block's automatic variables, as the forking process set them: the
            // branch holds them in place, shared with the forking process until its next
            // activation evicts them (`Instr::Evict`); a copy if another instance holds them
            if self.prog.procs[d as usize].capture {
                let r = self.resident[d as usize];
                if r == FRAME_FREE || r == c {
                    self.saved_frames.remove(&c);
                    self.resident[d as usize] = c;
                } else {
                    let v = self.frame_words(d);
                    self.saved_frames.insert(c, v);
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
    pub(super) fn disable(&mut self, p: u32, target: u32, pc: usize) -> (Option<usize>, bool) {
        let mut new_pc = None;
        let mut stopped = false;
        if target == NONE {
            // disable fork: every branch started by `p`, and their branches
            let mut stack = vec![p];
            let n = self.procs.len() as u32;
            let mut ended = Vec::new();
            while let Some(q) = stack.pop() {
                for c in (0..self.nprocs).chain(self.inst_base..n) {
                    let ch = &self.procs[c as usize];
                    if ch.parent == q && ch.class == ProcClass::Spawned && !ch.done {
                        // killed (IEEE 1800-2017 9.7): awaiters continue
                        if self.proc_handles {
                            self.proc_end(c, 4);
                        }
                        if !self.dpi_tasks.is_empty() {
                            self.dpi_disable(c);
                        }
                        let ch = &mut self.procs[c as usize];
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
                if !self.procs[c as usize].done {
                    if self.proc_handles {
                        self.proc_end(c, 4);
                    }
                    if !self.dpi_tasks.is_empty() {
                        self.dpi_disable(c);
                    }
                    let ch = &mut self.procs[c as usize];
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
            if inside && !self.dpi_tasks.is_empty() {
                self.dpi_disable(q);
            }
            let pr = &mut self.procs[q as usize];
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

    /// Execute process `p` until it suspends.
    pub(super) fn exec(&mut self, p: u32) {
        if p >= self.nprocs && p < self.inst_base {
            // an edge group: run every member (each from its wait), then wait again as a group
            // members run newest waiter first: they re-wait in the order they ran, so the order
            // alternates from one activation to the next (newest waiter first, as for single
            // processes)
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
        if !self.suspended.is_empty() {
            if let Some(su) = self.suspended.get_mut(&p) {
                if su.gen == self.procs[p as usize].gen {
                    // (woken by a delay, a join or an await: it continues when resumed)
                    su.held = true;
                    return;
                }
                self.suspended.remove(&p);
            }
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
    pub(super) fn exec_bound(&mut self, p: u32, b: Bind) {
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
    pub(super) fn unbind(&mut self, p: u32) {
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
    pub(super) fn home_words(&self, b: Bind) -> Option<(usize, ())> {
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
    pub(super) fn exec_body(&mut self, p: u32) {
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

    /// Execute one instruction through the generic path. `pc` already points past it.
    /// Returns true if the process suspended.
    #[inline(never)]
    pub(super) fn exec_gen(&mut self, p: u32, ins: &Instr, pc: &mut usize) -> bool {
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
        if let Instr::Assoc { op, d, a, b, c, w, key, x, at } = ins {
            self.exec_assoc(*op, *d, *a, *b, *c, *w, *key, *x, *at);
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
                        Some(e) if e >= 0 && e < r.depth as i64 && self.is_sparse(*sig) => {
                            let n = 2 * nw(r.width);
                            let v = self.sparse_elem(*sig, e as u32).to_vec();
                            self.mem[*d as usize..*d as usize + n].copy_from_slice(&v);
                        }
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
                Instr::SigRef { d, t } => self.sig_ref(*d, t),
                Instr::RefHome { d, sig } => {
                    let h = self.mem[*d as usize];
                    if let Some(o) = self.heap.get_mut((h as usize).wrapping_sub(1)).and_then(Option::as_mut) {
                        o.home = Some(*sig);
                    }
                }
                Instr::WatchRef { r, ctl } => self.watch_ref(p, *r, *ctl),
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

    /// The frames of the attempts of assertion `id` that start at this tick: the queued
    /// ones of a procedural assertion, else one if `start` (`AssertOp::Tick`) allows.
    fn assert_start(&mut self, id: u32, start: u32) -> Vec<assert::Frame> {
        let def = &self.prog.asserts[id as usize];
        if def.queued {
            return self.asserts[id as usize].take_queue();
        }
        if self.assert_starts(start) {
            vec![def.init_frame.clone()]
        } else {
            Vec::new()
        }
    }

    /// An attempt starts at this tick: there is no condition (`start` NONE) or it is 1.
    fn assert_starts(&self, start: u32) -> bool {
        let m = &self.mem;
        start == NONE || (m[start as usize] & 1 == 1 && m[start as usize + 1] & 1 == 0)
    }

    /// The evaluation of a frame of assertion `id`: the `n` leaf bits at `leaves` (true:
    /// known 1), the values from their variables.
    fn assert_eval(&self, id: u32, leaves: u32, n: u32) -> assert::Ev {
        let m = &self.mem;
        let words = nw(n);
        let at = leaves as usize;
        let bits = if n == 0 { Vec::new() } else { (0..words).map(|w| m[at + w] & !m[at + words + w]).collect() };
        let def = &self.prog.asserts[id as usize];
        let mut values = Vec::with_capacity(def.value_words());
        for p in &def.values {
            values.extend_from_slice(&m[p.slot as usize..(p.slot + p.words) as usize]);
        }
        assert::Ev { leaves: bits, values }
    }

    /// Store the counts of a tick of assertion `id` (passes, failures) and the number of
    /// subroutine calls to run.
    fn assert_counts(&mut self, id: u32, (pass, fail): (u32, u32)) {
        let def = &self.prog.asserts[id as usize];
        let calls = self.asserts[id as usize].pending_calls() as u64;
        for (s, v) in def.counts.into_iter().zip([pass as u64, fail as u64, calls]) {
            if s != NONE {
                self.mem[s as usize] = v;
                self.mem[s as usize + 1] = 0;
            }
        }
    }

    /// A concurrent assertion operation (`Instr::Assert`); true if the process suspends.
    pub(super) fn exec_assert(&mut self, p: u32, op: AssertOp, pc: usize) -> bool {
        match op {
            AssertOp::Tick { id, leaves, n, start } if self.prog.asserts[id as usize].instant => {
                // (decided at the tick: from the leaves, without attempts)
                let r = if self.assert_starts(start) {
                    let (m, at, words) = (&self.mem, leaves as usize, nw(n));
                    let leaf = |l: u32| {
                        let w = l as usize / 64;
                        l < n && (m[at + w] & !m[at + words + w]) >> (l % 64) & 1 == 1
                    };
                    let def = &self.prog.asserts[id as usize];
                    def.tally(def.instant_outcome(&leaf))
                } else {
                    (0, 0)
                };
                self.assert_counts(id, r);
                false
            }
            AssertOp::Tick { id, leaves, n, start } => {
                let new = self.assert_start(id, start);
                let ev = self.assert_eval(id, leaves, n);
                let def = &self.prog.asserts[id as usize];
                let st = &mut self.asserts[id as usize];
                st.begin(def, new);
                st.feed(ev);
                let r = st.run(def);
                self.assert_counts(id, r.unwrap_or_default());
                false
            }
            AssertOp::Begin { id, start } => {
                let new = self.assert_start(id, start);
                self.asserts[id as usize].begin(&self.prog.asserts[id as usize], new);
                false
            }
            AssertOp::Run { id, done } => {
                let r = self.asserts[id as usize].run(&self.prog.asserts[id as usize]);
                if let Some(r) = r {
                    self.assert_counts(id, r);
                }
                self.mem[done as usize] = r.is_some() as u64;
                self.mem[done as usize + 1] = 0;
                false
            }
            AssertOp::Next { id, got } => {
                let def = &self.prog.asserts[id as usize];
                let f = self.asserts[id as usize].next_frame();
                let ok = f.is_some();
                if let Some(f) = f {
                    for l in &def.locals {
                        self.mem[l.slot as usize..(l.slot + l.words) as usize].copy_from_slice(&f[l.off as usize..(l.off + l.words) as usize]);
                    }
                }
                self.mem[got as usize] = ok as u64;
                self.mem[got as usize + 1] = 0;
                false
            }
            AssertOp::Feed { id, leaves, n } => {
                let ev = self.assert_eval(id, leaves, n);
                self.asserts[id as usize].feed(ev);
                false
            }
            AssertOp::Call { id, which } => {
                let def = &self.prog.asserts[id as usize];
                let k = match self.asserts[id as usize].next_call() {
                    Some((k, args)) => {
                        let mut at = 0;
                        for &v in &def.calls[k as usize] {
                            let p = def.values[v as usize];
                            self.mem[p.slot as usize..(p.slot + p.words) as usize].copy_from_slice(&args[at..at + p.words as usize]);
                            at += p.words as usize;
                        }
                        k as u64 + 1
                    }
                    None => 0,
                };
                self.mem[which as usize] = k;
                self.mem[which as usize + 1] = 0;
                false
            }
            AssertOp::Disable { id } => {
                self.asserts[id as usize].disable();
                false
            }
            AssertOp::Queue { id } => {
                let now = self.time;
                self.asserts[id as usize].enqueue(&self.prog.asserts[id as usize], now, &self.mem);
                false
            }
            AssertOp::Flush { ids } => {
                let now = self.time;
                for &id in &self.prog.flushes[ids as usize] {
                    self.asserts[id as usize].flush(now);
                }
                false
            }
            AssertOp::Outcome { id, which } => {
                let def = &self.prog.asserts[id as usize];
                let k = match self.asserts[id as usize].next_outcome() {
                    Some((ok, f)) => {
                        for l in &def.locals {
                            self.mem[l.slot as usize..(l.slot + l.words) as usize].copy_from_slice(&f[l.off as usize..(l.off + l.words) as usize]);
                        }
                        if ok {
                            1
                        } else {
                            2
                        }
                    }
                    None => 0,
                };
                self.mem[which as usize] = k;
                self.mem[which as usize + 1] = 0;
                false
            }
            AssertOp::Abort { id, k, pass, fail } => {
                let (p, f) = self.asserts[id as usize].abort(&self.prog.asserts[id as usize], k);
                for (s, v) in [(pass, p), (fail, f)] {
                    self.mem[s as usize] = v as u64;
                    self.mem[s as usize + 1] = 0;
                }
                false
            }
            AssertOp::Finish { id } => {
                let fail = self.asserts[id as usize].finish(&self.prog.asserts[id as usize]);
                self.assert_counts(id, (0, fail));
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
            AssertOp::Observed => {
                let g = self.procs[p as usize].gen;
                self.observed.push((p, g));
                self.procs[p as usize].pc = pc as u32;
                true
            }
            AssertOp::Reactive => {
                let g = self.procs[p as usize].gen;
                self.reactive.push((p, g));
                self.procs[p as usize].pc = pc as u32;
                true
            }
        }
    }
}

/// Evaluate a UDP table: level rows first, then (for a changed input) edge rows. No matching row
/// gives x (combinational, or a sequential UDP whose inputs changed); otherwise the state stays.
pub(super) fn udp_eval(t: &UdpTable, cur: &[u8], prev: &[u8], q: u8) -> u8 {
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
