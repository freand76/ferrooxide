//! System tasks: display and file I/O, `$readmem`/`$writemem`, scanning, plusargs, stochastic queues.

use super::*;

impl Sim {
    /// The library binding of the instance a scope is in, `work.<module>` (all modules are in
    /// one library); empty outside instances.
    fn cell_of(&self, scope: &str) -> String {
        let mut s = scope;
        loop {
            if let Some(m) = self.prog.cells.get(s) {
                return format!("work.{m}");
            }
            match s.rfind('.') {
                Some(i) => s = &s[..i],
                None => return String::new(),
            }
        }
    }

    /// Returns true if the process must stop executing.
    pub(super) fn systask(&mut self, p: u32, task: &SysTask, pc: usize) -> bool {
        match task {
            SysTask::Display { nl, args, scope, fd, texp, radix } => {
                let args = self.str_args(args);
                let mut s = fmt::format_args(&args, &self.mem, scope, &self.cell_of(scope), *radix, *texp);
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
                                    if let Some(f) = self.files.get_mut(&(1 << k)) {
                                        f.write_bytes(&s);
                                    }
                                }
                            }
                        } else if v == 0x8000_0001 {
                            let _ = self.out.write_all(&s);
                        } else if v == 0x8000_0002 {
                            let _ = self.out.flush();
                            let _ = std::io::stderr().write_all(&s);
                        } else if let Some(f) = self.files.get_mut(&v) {
                            f.write_bytes(&s);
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
                    let mut s = fmt::format_args(&args, &self.mem, scope, &self.cell_of(scope), *radix, *texp);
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
            SysTask::DumpVars(items) => {
                // (a trace started from the command line takes precedence; further calls
                // in the time step of the first add what they name, later ones nothing)
                let more = self.vcd.is_some() && self.dump_pending && self.dump_items.as_ref().is_some_and(|v| !v.is_empty());
                if self.vcd.is_none() || more {
                    let first = self.vcd.is_none();
                    let all = self.dump_items.get_or_insert_with(Vec::new);
                    if items.is_empty() {
                        all.clear();
                    } else {
                        all.extend(items.iter().cloned());
                    }
                    let keep = all.clone();
                    let path = self.vcd_path.clone();
                    let ok = self.trace_start(&path, &|n| keep.is_empty() || keep.iter().any(|i| i.covers(n))).is_ok();
                    if ok && first {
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
                let s = fmt::format_args(&args, &self.mem, scope, &self.cell_of(scope), *radix, *texp);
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
                let opened = if mode.contains('+') {
                    // reading and writing (IEEE 1800-2017 21.3.1, table 21-6): `r+` an existing
                    // file, `w+` emptied, `a+` writes at the end
                    let mut o = std::fs::OpenOptions::new();
                    o.read(true).write(true);
                    match mode.as_bytes()[0] {
                        b'r' => {}
                        b'w' => {
                            o.create(true).truncate(true);
                        }
                        _ => {
                            o.create(true);
                        }
                    }
                    o.open(&file).and_then(|f| {
                        let data = std::fs::read(&file)?;
                        Ok(FileH::R { data, pos: 0, eof: false, rw: Some(RwFile { file: f, append: mode.starts_with('a'), dirty: false }) })
                    })
                } else if mode.starts_with('r') {
                    std::fs::read(&file).map(|data| FileH::R { data, pos: 0, eof: false, rw: None })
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
                    if let Some(mut f) = self.files.remove(&fd) {
                        f.flush();
                    }
                }
            }
            SysTask::StochQ { op, ins, outs, texp } => self.stoch_q(*op, ins, outs, *texp),
            SysTask::Dpi(c) => {
                if self.dpi_call(p, c, pc) {
                    return true;
                }
            }
            SysTask::Vpi(c) => self.vpi_systf(c),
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
    pub(super) fn file_read(&mut self, kind: &FileRead, src: (u32, u32), scope: &str, loc: &str) -> i32 {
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
        let Some(FileH::R { data, pos, eof, .. }) = self.files.get_mut(&fd) else {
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
                // (w 0: into a string, the whole line)
                let max = if *w == 0 { usize::MAX } else { (*w / 8) as usize };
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
                let n = (*pos - start) as i32;
                if *w == 0 {
                    let h = self.intern(&line);
                    self.mem[*val as usize] = h;
                    self.mem[*val as usize + 1] = 0;
                } else {
                    string_to_bits(&mut self.mem, *val as usize, *w, &line);
                }
                n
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
                if let Some(FileH::R { data: d, pos, eof, .. }) = self.files.get_mut(&fd) {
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
    pub(super) fn stoch_q(&mut self, op: StochOp, ins: &[u32], outs: &[u32], texp: u8) {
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
    pub(super) fn fread_mem(&mut self, fd: u32, sig: u32, start: Option<(u32, u32)>, count: Option<(u32, u32)>, loc: &str) -> i32 {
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
            let Some(FileH::R { data, pos, eof, .. }) = self.files.get_mut(&fd) else { break };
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

    /// The text of a file name argument.
    pub(super) fn file_name(&mut self, f: &FileName) -> String {
        match f {
            FileName::Lit(s) => s.clone(),
            FileName::SVar { s } => String::from_utf8_lossy(&self.str_at(*s)).into_owned(),
            FileName::Val { s, w } => fmt::value_string(&self.mem, *s as usize, *w),
        }
    }

    /// `$readmemh` / `$readmemb`: load array `sig` from `file`, addresses `start` to `end`.
    pub(super) fn readmem(&mut self, hex: bool, file: &str, sig: u32, start: Option<u64>, end: Option<u64>, loc: &str) {
        let text = match std::fs::read_to_string(file) {
            Ok(t) => t,
            Err(_) => {
                // (a warning; 21.4 does not say what happens)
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
        // (one warning for bad digits)
        let mut bad_digit = false;
        for tok in clean.split_whitespace() {
            if let Some(a) = tok.strip_prefix('@') {
                match i64::from_str_radix(&a.replace('_', ""), 16) {
                    Ok(v) => addr = v,
                    Err(_) => {
                        let _ = writeln!(self.out, "WARNING: {loc}: {}({file}): bad address '{tok}' (ignored).", if hex { "$readmemh" } else { "$readmemb" });
                    }
                }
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
                        c => match c.to_digit(if hex { 16 } else { 2 }) {
                            Some(d) => (d as u64, 0),
                            None => {
                                // (read as x)
                                if !bad_digit {
                                    bad_digit = true;
                                    let _ = writeln!(self.out, "WARNING: {loc}: {}({file}): '{tok}' is not a {} number (read as x).", if hex { "$readmemh" } else { "$readmemb" }, if hex { "hexadecimal" } else { "binary" });
                                }
                                (0xf, 0xf)
                            }
                        },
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
    /// after a comment with the first address.
    pub(super) fn writemem(&mut self, hex: bool, file: &str, sig: u32, start: Option<u64>, end: Option<u64>) {
        let r = self.sigs[sig as usize];
        let lo = self.prog.signals[sig as usize].arr_lo;
        let hi = lo + r.depth as i64 - 1;
        let from = start.map(|s| s as i64).unwrap_or(lo);
        let to = end.map(|e| e as i64).unwrap_or(hi);
        let n = nw(r.width);
        let mut out = format!("// 0x{:08x}\n", from);
        let step = if to >= from { 1 } else { -1 };
        let mut a = from;
        loop {
            let e = a - lo;
            if e >= 0 && e < r.depth as i64 {
                let words = if self.is_sparse(sig) {
                    self.sparse_elem(sig, e as u32)
                } else {
                    let base = r.slot as usize + e as usize * 2 * n;
                    &self.mem[base..base + 2 * n]
                };
                let v = fmt::Val { a: &words[..n], b: &words[n..], w: r.width, signed: false };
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
}

/// $fscanf/$sscanf over `inp` from `*pos`. Returns the number of conversions assigned, or -1
/// when the input ends before the first one.
/// `out`, `who`: where and as which call (`file:line: $fscanf()`) to warn about input that
/// ends inside a %u / %z value.
/// `strs`: the characters for the `string` variables among `outs` (slot, text).
#[allow(clippy::too_many_arguments)]
pub(super) fn scan(m: &mut [u64], inp: &[u8], pos: &mut usize, eof: &mut bool, fmt: &str, outs: &[ScanOut], strs: &mut Vec<(u32, Vec<u8>)>, scope: &str, out: &mut dyn Write, who: &str) -> i32 {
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
                ret_eof = n == 0;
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
            ret_eof = n == 0;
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
pub(super) fn scan_int(m: &mut [u64], d: usize, w: u32, bits: u32, text: &str) {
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
pub(super) fn plusarg_value(m: &mut [u64], d: usize, w: u32, real: bool, conv: char, text: &str) {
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
pub(super) fn int_text_bits(m: &mut [u64], d: usize, w: u32, radix: u32, text: &str) {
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
pub(super) fn fread_bits(m: &mut [u64], d: usize, w: u32, src: &[u8]) -> usize {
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
pub(super) fn string_to_bits(m: &mut [u64], d: usize, w: u32, s: &[u8]) {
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
