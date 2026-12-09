//! Class objects, queues, dynamic and associative arrays, strings, events of objects, randomization state.

use super::*;

impl Sim {
    /// Re-evaluate the waiting processes that write `sig`.
    /// The heap index of the object whose handle is in slot `obj` (None: NONE, null or an
    /// unknown handle), whose generator `randomize` uses.
    pub(super) fn rand_obj(&self, obj: u32) -> Option<usize> {
        (obj != NONE && self.mem[obj as usize + 1] == 0)
            .then(|| self.mem[obj as usize] as usize)
            .filter(|&h| h != 0 && self.heap.get(h - 1).is_some_and(|o| o.is_some()))
            .map(|h| h - 1)
    }

    /// 64 random bits from the generator of object `oi`, or of process `p`.
    pub(super) fn rand64(&mut self, oi: Option<usize>, p: u32) -> u64 {
        let r = match oi {
            Some(i) => &mut self.heap[i].as_mut().unwrap().rng,
            None => &mut self.rngs[p as usize],
        };
        ((urandom(r, 0, u32::MAX) as u64) << 32) | urandom(r, 0, u32::MAX) as u64
    }

    /// The values the current cycle of `randc` variable `key` of object `oi` has given (a
    /// static one's, keys from 1 << 31, are the simulation's).
    pub(super) fn randc_set(&self, oi: Option<usize>, key: u32) -> Option<&HashSet<u64>> {
        match oi.filter(|_| key >> 31 == 0) {
            Some(i) => self.heap[i].as_ref().unwrap().randc.get(&key),
            None => self.randc.get(&key),
        }
    }

    /// (as `randc_set`, created when missing)
    pub(super) fn randc_set_mut(&mut self, oi: Option<usize>, key: u32) -> &mut HashSet<u64> {
        match oi.filter(|_| key >> 31 == 0) {
            Some(i) => self.heap[i].as_mut().unwrap().randc.entry(key).or_default(),
            None => self.randc.entry(key).or_default(),
        }
    }

    /// The handle of a string (interned).
    pub(super) fn intern(&mut self, b: &[u8]) -> u64 {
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
    pub(super) fn str_at(&mut self, slot: u32) -> Rc<[u8]> {
        self.str_text(self.mem[slot as usize], self.mem[slot as usize + 1])
    }

    /// The text of the string value with handle word `h` and unknown word `unk`.
    pub(super) fn str_text(&mut self, h: u64, unk: u64) -> Rc<[u8]> {
        if self.strs.is_empty() {
            self.intern(b"");
        }
        if unk != 0 {
            return self.strs[0].clone();
        }
        self.strs.get(h as usize).cloned().unwrap_or_else(|| self.strs[0].clone())
    }

    /// Display arguments with string values as literals, arrays as assignment patterns.
    pub(super) fn str_args<'x>(&mut self, args: &'x [FmtArg]) -> std::borrow::Cow<'x, [FmtArg]> {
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
                    let sparse = self.is_sparse(*sig);
                    let mut items: Vec<String> = (0..r.depth.max(1) as usize)
                        .map(|k| {
                            let words = if sparse { self.sparse_elem(*sig, k as u32) } else { &self.mem[base + k * n..base + (k + 1) * n] };
                            self.pattern_elem(words, r.width, *signed, *elem)
                        })
                        .collect();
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
    pub(super) fn pattern_elem(&self, e: &[u64], w: u32, signed: bool, kind: ElemKind) -> String {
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
    pub(super) fn put_str(&mut self, d: u32, b: &[u8]) {
        let h = self.intern(b);
        self.mem[d as usize] = h;
        self.mem[d as usize + 1] = 0;
    }

    /// d (`w` bits) = the integer `v`, 2-state.
    pub(super) fn put_int(&mut self, d: u32, w: u32, v: i64) {
        let n = nw(w);
        let d = d as usize;
        for k in 0..n {
            let word = if k == 0 { v as u64 } else if v < 0 { !0 } else { 0 };
            self.mem[d + k] = if k == n - 1 { word & ops::mask(w - 64 * k as u32) } else { word };
            self.mem[d + n + k] = 0;
        }
    }

    /// A class object operation (`Instr::Obj`).
    pub(super) fn exec_obj(&mut self, op: ObjOp, d: u32, a: u32, b: u32, off: u32, w: u32) {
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
    pub(super) fn harr(&self, slot: u32) -> &[u64] {
        let h = self.mem[slot as usize];
        if h == 0 || self.mem[slot as usize + 1] != 0 {
            return &[];
        }
        self.heap.get(h as usize - 1).and_then(|o| o.as_ref()).map_or(&[], |o| &o.data[..])
    }

    /// A new array with these words; its handle (0 for an empty one: no object).
    pub(super) fn halloc(&mut self, data: Vec<u64>) -> u64 {
        if data.is_empty() {
            return 0;
        }
        self.alloc_obj(HObj { data, ..Default::default() })
    }

    /// A handle of a new heap object.
    /// Execute an operation on event objects for process `p`.
    pub(super) fn exec_ev(&mut self, p: u32, op: EvOp, d: u32, a: u32) {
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
                    if pr.wait == PARKED && pr.wseq == s {
                        // (suspended: it waits again when resumed)
                        self.events[i].waiters.push((q, s));
                    } else if pr.wait != NONE && pr.wseq == s {
                        pr.wait = NONE;
                        self.push_active(q);
                    }
                }
                self.events[i].waiters.reverse();
            }
        }
    }

    /// A handle for a new heap object (reusing a free entry).
    pub(super) fn alloc_obj(&mut self, o: HObj) -> u64 {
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
    /// element goes (7.10.5), with a warning (`what`: the operation).
    pub(super) fn drop_over_bound(&mut self, a: u32, n: usize, w: u32, t: HeapTy, at: u32, what: &str) {
        let bound = t.bound as usize;
        let len = self.harr(a).len() / n;
        if bound == 0 || len <= bound {
            return;
        }
        self.ref_edit(a, n, bound, len, 0);
        let last = self.hmut(a).split_off(bound * n);
        let ls = self.hval(&last[..n], w, t);
        let ty = Self::htype(w, t, false);
        self.hwarn(at, format!("{what} removed {ls} from already full bounded {ty} [{bound}]."));
    }

    /// Before elements `lo..hi` of the array at `a` (`n` words each) are removed and `ins`
    /// elements put in their place: the references to its elements (`HeapOp::Ref`) follow
    /// theirs; those to removed elements get their values as their own (IEEE 1800-2017
    /// 7.10.3).
    pub(super) fn ref_edit(&mut self, a: u32, n: usize, lo: usize, hi: usize, ins: usize) {
        let Some(o) = self.hobj(a).filter(|o| !o.refs.is_empty()) else { return };
        let refs = o.refs.clone();
        let ai = self.mem[a as usize] as usize - 1;
        let mut keep = Vec::new();
        for r in refs {
            let Some((_, ei)) = self.heap[r].as_ref().and_then(|x| x.link).filter(|l| l.0 == ai) else { continue };
            if (lo..hi).contains(&ei) {
                let v = self.heap[ai].as_ref().unwrap().data[ei * n..(ei + 1) * n].to_vec();
                let x = self.heap[r].as_mut().unwrap();
                x.data = v;
                x.link = None;
                continue;
            }
            if ei >= hi {
                self.heap[r].as_mut().unwrap().link = Some((ai, ei - (hi - lo) + ins));
            }
            keep.push(r);
        }
        self.heap[ai].as_mut().unwrap().refs = keep;
    }

    /// After the elements of the array at `a` were reordered (`perm[new] = old`): the
    /// references to them follow their elements.
    pub(super) fn ref_perm(&mut self, a: u32, perm: &[usize]) {
        let Some(o) = self.hobj(a).filter(|o| !o.refs.is_empty()) else { return };
        let refs = o.refs.clone();
        let ai = self.mem[a as usize] as usize - 1;
        let mut new_of = vec![0; perm.len()];
        for (k, &old) in perm.iter().enumerate() {
            new_of[old] = k;
        }
        for r in refs {
            if let Some(x) = self.heap[r].as_mut().filter(|x| x.link.is_some_and(|l| l.0 == ai && l.1 < perm.len())) {
                let (_, ei) = x.link.unwrap();
                x.link = Some((ai, new_of[ei]));
            }
        }
    }

    /// The words of the array at `slot`, to change in place (an empty array gets an object).
    pub(super) fn hmut(&mut self, slot: u32) -> &mut Vec<u64> {
        &mut self.hobj_mut(slot).data
    }

    /// The object of the handle at `slot`, if there is one.
    pub(super) fn hobj(&self, slot: u32) -> Option<&HObj> {
        let h = self.mem[slot as usize];
        if h == 0 || self.mem[slot as usize + 1] != 0 {
            return None;
        }
        self.heap.get(h as usize - 1).and_then(|o| o.as_ref())
    }

    /// The object of the handle at `slot`, to change in place (created if there is none).
    pub(super) fn hobj_mut(&mut self, slot: u32) -> &mut HObj {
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
    pub(super) fn put_handle(&mut self, d: u32, h: u64) {
        self.mem[d as usize] = h;
        self.mem[d as usize + 1] = 0;
    }

    /// d (`sw` bits) = the bits `res` of signal `sig` (`Instr::SigRef`); bits outside it x.
    pub(super) fn res_read(&mut self, sig: u32, res: Res, sw: u32, d: u32) {
        let d = d as usize;
        ops::set_x(&mut self.mem, d, sw);
        let r = self.sigs[sig as usize];
        let nws = nw(r.width);
        // (a sparse array's element: a copy of it)
        let held: Option<Vec<u64>> = match res {
            Res::Elem(e) | Res::ElemBits { e, .. } if self.is_sparse(sig) => Some(self.sparse_elem(sig, e).to_vec()),
            _ => None,
        };
        let (base, lsb, w, soff) = match res {
            Res::Elem(_) if held.is_some() => (0, 0, r.width, 0),
            Res::ElemBits { lsb, w, soff, .. } if held.is_some() => (0, lsb, w, soff),
            Res::Whole => (r.slot as usize, 0, r.width, 0),
            Res::Bits { lsb, w, soff } => (r.slot as usize, lsb, w, soff),
            Res::Elem(e) => (r.slot as usize + e as usize * 2 * nws, 0, r.width, 0),
            Res::ElemBits { e, lsb, w, soff } => (r.slot as usize + e as usize * 2 * nws, lsb, w, soff),
        };
        let nd = nw(sw);
        let mut i = 0;
        while i < w {
            let len = (w - i).min(64);
            let src = held.as_deref().unwrap_or(&self.mem);
            let (va, xa) = (ops::get_bits(src, base, lsb + i, len), ops::get_bits(src, base + nws, lsb + i, len));
            ops::set_bits(&mut self.mem, d, soff + i, len, va);
            ops::set_bits(&mut self.mem, d + nd, soff + i, len, xa);
            i += len;
        }
    }

    /// d = a reference to the bits of target `t` (`Instr::SigRef`).
    pub(super) fn sig_ref(&mut self, d: u32, t: &Target) {
        let h = match self.resolve(t) {
            Some((sig, res, sw)) => self.alloc_obj(HObj { sig: Some((sig, res, sw)), ..Default::default() }),
            None => {
                let w = match *t {
                    Target::Part { w, .. } | Target::DynPart { w, .. } | Target::ElemPart { w, .. } | Target::ElemDynPart { w, .. } => w,
                    Target::Whole { sig } | Target::Elem { sig, .. } | Target::ElemK { sig, .. } => self.sigs[sig as usize].width,
                };
                let mut data = vec![0; 2 * nw(w)];
                ops::set_x(&mut data, 0, w);
                self.alloc_obj(HObj { data, ..Default::default() })
            }
        };
        self.put_handle(d, h);
    }

    /// A run-time warning of a queue operation.
    pub(super) fn hwarn(&mut self, at: u32, msg: String) {
        if self.fileline {
            let loc = self.prog.locs.get(at as usize).cloned().unwrap_or_default();
            let _ = writeln!(self.out, "{loc}: Warning: {msg}");
        } else {
            let _ = writeln!(self.out, "Warning: {msg}");
        }
    }

    /// An element value in a warning: `32'b0101`, a real as with %g, a string quoted.
    pub(super) fn hval(&self, v: &[u64], w: u32, t: HeapTy) -> String {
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
    pub(super) fn htype(w: u32, t: HeapTy, short: bool) -> String {
        match t.elem {
            ElemKind::Vec if short => "queue<vector>".into(),
            ElemKind::Vec => format!("queue<vector[{w}]>"),
            ElemKind::Real => "queue<real>".into(),
            ElemKind::Str => "queue<string>".into(),
        }
    }

    /// An operation on a queue or dynamic array (`Instr::Heap`).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn exec_heap(&mut self, op: HeapOp, d: u32, a: u32, b: u32, c: u32, w: u32, t: HeapTy, at: u32) {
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
        // a reference to bits of a signal: those bits (a write: a blocking store)
        let sig = if matches!(op, HeapOp::Get | HeapOp::Set) { self.hobj(a).and_then(|o| o.sig) } else { None };
        if let Some((s, res, sw)) = sig {
            if op == HeapOp::Get {
                self.res_read(s, res, sw, d);
            } else {
                let v = self.mem[c as usize..c as usize + n].to_vec();
                self.apply(s, res, &v, sw);
            }
            return;
        }
        // a reference to an element of another array: that element
        let link = if matches!(op, HeapOp::Get | HeapOp::Set) { self.hobj(a).and_then(|o| o.link) } else { None };
        if let Some((ai, ei)) = link {
            let arr = &mut self.heap[ai].as_mut().unwrap().data;
            if op == HeapOp::Get {
                let v = arr.get(ei * n..(ei + 1) * n).map_or_else(|| dflt(w), <[u64]>::to_vec);
                self.mem[d as usize..d as usize + n].copy_from_slice(&v);
            } else if let Some(x) = arr.get_mut(ei * n..(ei + 1) * n) {
                x.copy_from_slice(&self.mem[c as usize..c as usize + n]);
                // (the array variable changed: its waiters wake; with none known, the waits
                // on references, `Instr::WatchRef`)
                if let Some(home) = self.hobj(a).and_then(|o| o.home).or(self.prog.obj_sig) {
                    let r = self.sigs[home as usize];
                    let cur = if r.depth == 0 { lsb_code(&self.mem, r.slot, r.width) } else { 0 };
                    self.notify(home, cur);
                }
            }
            return;
        }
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
                    // (a failed write still makes the queue's object)
                    self.hobj_mut(a);
                }
                match i {
                    Some(i) if i >= 0 && (i as usize) < len => {
                        let arr = self.hmut(a);
                        arr[i as usize * n..(i as usize + 1) * n].copy_from_slice(&v);
                        // (an element references may refer to: the waits on them, which
                        // `Instr::WatchRef` tied to the object signal, look again)
                        if let Some(s) = self.prog.obj_sig.filter(|_| self.hobj(a).is_some_and(|o| !o.refs.is_empty())) {
                            let r = self.sigs[s as usize];
                            let cur = lsb_code(&self.mem, r.slot, r.width);
                            self.notify(s, cur);
                        }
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
            HeapOp::Ref => {
                let i = int(&self.mem, b);
                let len = self.harr(a).len() / n;
                // a reference given on (`a` is one, its element 0): the same element
                let same = self.hobj(a).filter(|o| (o.link.is_some() || o.sig.is_some()) && i == Some(0)).map(|o| (o.link, o.sig, o.home));
                let h = match i {
                    _ if same.is_some() => {
                        let (link, sig, home) = same.unwrap();
                        let r = self.alloc_obj(HObj { link, sig, home, ..Default::default() });
                        if let Some((ai, _)) = link {
                            self.heap[ai].as_mut().unwrap().refs.push(r as usize - 1);
                        }
                        r
                    }
                    Some(i) if i >= 0 && (i as usize) < len => {
                        let ai = self.mem[a as usize] as usize - 1;
                        let r = self.alloc_obj(HObj { link: Some((ai, i as usize)), ..Default::default() });
                        self.heap[ai].as_mut().unwrap().refs.push(r as usize - 1);
                        r
                    }
                    _ => self.alloc_obj(HObj { data: dflt(w), ..Default::default() }),
                };
                self.put_handle(d, h);
            }
            HeapOp::Free => {
                let len = self.harr(a).len() / n;
                self.ref_edit(a, n, 0, len, 0);
                let h = self.mem[a as usize];
                // (a reference: no longer one of its array's)
                if let Some((ai, _)) = self.hobj(a).and_then(|o| o.link) {
                    if let Some(arr) = self.heap[ai].as_mut() {
                        arr.refs.retain(|&r| r != h as usize - 1);
                    }
                }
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
                self.ref_edit(a, n, 0, 0, 1);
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
                    self.ref_edit(a, n, len / n - 1, len / n, 0);
                    self.hmut(a).split_off(len - n)
                } else {
                    self.ref_edit(a, n, 0, 1, 0);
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
                        self.ref_edit(a, n, i as usize, i as usize, 1);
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
                        let len = self.harr(a).len() / n;
                        self.ref_edit(a, n, 0, len, 0);
                        self.hmut(a).clear();
                    }
                    return;
                }
                let len = self.harr(a).len() / n;
                match int(&self.mem, b) {
                    Some(i) if i >= 0 && (i as usize) < len => {
                        self.ref_edit(a, n, i as usize, i as usize + 1, 0);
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
                    self.ref_edit(a, n, bound, len, 0);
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
                // (the old position of each element, for the references to them)
                let mut perm: Vec<usize> = (0..items.len()).collect();
                match o {
                    OrderOp::Reverse => {
                        items.reverse();
                        perm.reverse();
                    }
                    OrderOp::Shuffle => {
                        for i in (1..items.len()).rev() {
                            let j = urandom(&mut self.rngs[self.cur_proc as usize], 0, i as u32) as usize;
                            items.swap(i, j);
                            perm.swap(i, j);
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
                        items = ix.iter().map(|&k| items[k]).collect();
                        perm = ix;
                    }
                }
                let out = items.concat();
                *self.hmut(a) = out;
                self.ref_perm(a, &perm);
            }
        }
    }

    /// The value an element (its words `e`) is sorted by.
    pub(super) fn sort_key(&self, e: &[u64], w: u32, ek: ElemKind, signed: bool) -> SortKey {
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
    pub(super) fn akey(&mut self, b: u32, key: KeyKind) -> Option<AKey> {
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
    pub(super) fn put_akey(&mut self, d: u32, k: &AKey, key: KeyKind) {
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
    pub(super) fn exec_assoc(&mut self, op: AssocOp, d: u32, a: u32, b: u32, c: u32, w: u32, key: KeyKind, x: bool, at: u32) {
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
                // (IEEE 1800-2017 7.8.6: a read of a key without an entry warns, unless the
                // array has a default value of its own, 7.9.11)
                let missing = v.is_none() && o.is_none_or(|o| o.dflt.is_none());
                let v = v.or_else(|| o.and_then(|o| o.dflt.as_ref())).cloned().unwrap_or_else(dflt);
                self.mem[d as usize..d as usize + n].copy_from_slice(&v);
                if missing {
                    self.hwarn(at, "read of an associative array entry that does not exist: the default value.".into());
                }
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
    pub(super) fn exec_str(&mut self, op: StrOp, d: u32, a: u32, b: u32, c: u32, w: u32) {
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
}
