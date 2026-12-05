//! Lint checks (`--lint`).
//!
//! Incomplete sensitivity lists: a level-sensitive `always @(a or b ...)` block that reads a
//! signal not in its list only re-evaluates when a listed signal changes, while synthesis builds
//! combinational logic that follows every input. Simulation and hardware then disagree.
//!
//! Names that are SystemVerilog keywords (legal Verilog-2005, rejected by SystemVerilog tools)
//! are recorded by the parser and reported in `compile_dialect`.

use crate::*;

impl<'a> Compiler<'a> {
    /// Check an `always` block with an explicit, purely level-sensitive event list.
    pub(crate) fn lint_sensitivity(&mut self, items: &[(Edge, Expr)], body: &Stmt, sid: usize, line: Loc) {
        if items.is_empty() || items.iter().any(|(e, _)| *e != Edge::Any) {
            return;
        }
        let mut listed: HashSet<u32> = HashSet::new();
        for (_, e) in items {
            let mut v = Vec::new();
            match &e.kind {
                ExprKind::Ident(_) | ExprKind::Hier(_) => self.lvalue_bases(e, sid, &mut v),
                _ => {
                    let mut r = Vec::new();
                    self.reads_expr(e, sid, &mut r);
                    v.extend(r.into_iter().map(|x| x.0));
                }
            }
            listed.extend(v);
        }
        let mut reads = Vec::new();
        self.subr.func_reads.set(true);
        self.reads_stmt(body, sid, &mut reads);
        self.subr.func_reads.set(false);
        // variables the block computes itself (temporaries) are not inputs, unless they are
        // read before the block writes them
        let mut written = Vec::new();
        self.blocking_writes(body, sid, &mut written);
        let mut early = Vec::new();
        self.read_before_write(body, sid, &mut HashSet::new(), &mut early);
        let mut missing: Vec<String> = reads
            .into_iter()
            .map(|(s, _)| s)
            .filter(|s| !listed.contains(s) && (!written.contains(s) || early.contains(s)))
            .map(|s| self.short_name(s, sid))
            .collect();
        missing.sort();
        missing.dedup();
        if missing.is_empty() {
            return;
        }
        let list = missing.iter().map(|n| format!("'{n}'")).collect::<Vec<_>>().join(", ");
        let msg = format!(
            "{}: lint: incomplete sensitivity list: {} {} read but not in the list \
             (synthesis treats the block as combinational logic of all its inputs; use @*)",
            line.at(&self.file),
            list,
            if missing.len() == 1 { "is" } else { "are" }
        );
        if self.diag.lint_seen.insert(msg.clone()) {
            self.diag.lint.push(msg);
        }
    }

    /// The name of a signal as seen from scope `sid` (module-local names without the path).
    fn short_name(&self, s: u32, sid: usize) -> String {
        // the name the block uses for it (ports collapsed onto a parent signal keep their own name)
        let mut sc = Some(sid);
        while let Some(x) = sc {
            let mut names: Vec<&String> = self.scopes[x]
                .syms
                .iter()
                .filter(|(_, v)| matches!(v, Sym::Sig(t) if *t == s))
                .map(|(k, _)| k)
                .collect();
            names.sort();
            if let Some(n) = names.first() {
                return n.to_string();
            }
            sc = self.scopes[x].parent;
        }
        let full = &self.sig(s).name;
        let mut sc = Some(sid);
        while let Some(x) = sc {
            let prefix = format!("{}.", self.scopes[x].name);
            if let Some(rest) = full.strip_prefix(&prefix) {
                return rest.to_string();
            }
            sc = self.scopes[x].parent;
        }
        full.clone()
    }

    /// The signals `st` reads before it has written them with a blocking assignment on every
    /// path (`done`: those written on every path so far), in `out`.
    fn read_before_write(&self, st: &Stmt, sid: usize, done: &mut HashSet<u32>, out: &mut Vec<u32>) {
        let reads = |c: &Self, e: &Expr, done: &HashSet<u32>, out: &mut Vec<u32>| {
            let mut r = Vec::new();
            c.reads_expr(e, sid, &mut r);
            out.extend(r.into_iter().map(|x| x.0).filter(|s| !done.contains(s)));
        };
        match st {
            Stmt::Assign { lhs, rhs, nonblocking: false, timing: None, .. } => {
                reads(self, rhs, done, out);
                let mut w = Vec::new();
                self.lvalue_bases(lhs, sid, &mut w);
                // (a whole variable: a part-select write leaves the other bits as they were)
                if matches!(lhs.kind, ExprKind::Ident(_) | ExprKind::Hier(_)) {
                    done.extend(w);
                }
            }
            Stmt::Block { stmts, fork: None, .. } => {
                for s in stmts {
                    self.read_before_write(s, sid, done, out);
                }
            }
            Stmt::If { cond, then_s, else_s, .. } => {
                reads(self, cond, done, out);
                let mut a = done.clone();
                self.read_before_write(then_s, sid, &mut a, out);
                let mut b = done.clone();
                if let Some(e) = else_s {
                    self.read_before_write(e, sid, &mut b, out);
                }
                *done = a.intersection(&b).copied().collect();
            }
            Stmt::Case { expr, arms, default, .. } => {
                reads(self, expr, done, out);
                let mut all: Option<HashSet<u32>> = None;
                for (labels, b) in arms {
                    for l in labels {
                        reads(self, l, done, out);
                    }
                    let mut d = done.clone();
                    self.read_before_write(b, sid, &mut d, out);
                    all = Some(match all {
                        Some(x) => x.intersection(&d).copied().collect(),
                        None => d,
                    });
                }
                let mut d = done.clone();
                if let Some(df) = default {
                    self.read_before_write(df, sid, &mut d, out);
                }
                *done = match all {
                    Some(x) => x.intersection(&d).copied().collect(),
                    None => d,
                };
            }
            Stmt::For { init, cond, step, body, .. } => {
                self.read_before_write(init, sid, done, out);
                reads(self, cond, done, out);
                // (the body may not run: what it writes is not written on every path)
                let mut d = done.clone();
                self.read_before_write(body, sid, &mut d, out);
                self.read_before_write(step, sid, &mut d, out);
            }
            // anything else: all its reads count, its writes after them
            _ => {
                let mut r = Vec::new();
                self.reads_stmt(st, sid, &mut r);
                out.extend(r.into_iter().map(|x| x.0).filter(|s| !done.contains(s)));
            }
        }
    }

    /// The signals `st` writes with blocking assignments, in `out`.
    pub(crate) fn blocking_writes(&self, st: &Stmt, sid: usize, out: &mut Vec<u32>) {
        match st {
            Stmt::Assign { lhs, nonblocking: false, .. } => self.lvalue_bases(lhs, sid, out),
            // a method that changes a queue or dynamic array
            Stmt::TaskCall { name, .. } => {
                if let Some((_, s, _, m)) = self.dyn_method(name, sid) {
                    if m != "size" {
                        out.push(s);
                    }
                }
            }
            Stmt::Block { stmts, .. } => {
                for s in stmts {
                    self.blocking_writes(s, sid, out);
                }
            }
            Stmt::If { then_s, else_s, .. } => {
                self.blocking_writes(then_s, sid, out);
                if let Some(e) = else_s {
                    self.blocking_writes(e, sid, out);
                }
            }
            Stmt::Case { arms, default, .. } => {
                for (_, b) in arms {
                    self.blocking_writes(b, sid, out);
                }
                if let Some(d) = default {
                    self.blocking_writes(d, sid, out);
                }
            }
            Stmt::IfMatches { .. } | Stmt::CaseMatches { .. } => {
                for b in st.match_bodies() {
                    self.blocking_writes(b, sid, out);
                }
            }
            Stmt::For { init, step, body, .. } => {
                self.blocking_writes(init, sid, out);
                self.blocking_writes(step, sid, out);
                self.blocking_writes(body, sid, out);
            }
            Stmt::While { body, .. }
            | Stmt::DoWhile { body, .. }
            | Stmt::Repeat { body, .. }
            | Stmt::Forever { body, .. }
            | Stmt::Foreach { body, .. }
            | Stmt::Timed { body, .. }
            | Stmt::Wait { body, .. } => self.blocking_writes(body, sid, out),
            _ => {}
        }
    }
}
