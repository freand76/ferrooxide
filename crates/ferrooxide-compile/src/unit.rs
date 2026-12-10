//! Shared subroutines: a function, or a class method task, compiled once into a unit
//! (`Program::units`) that every process calls (`SaveUnit`, `CallUnit`), instead of a copy
//! of its body per call path in each process. Its temporaries live in memory of its own (not
//! the scratch region of the calling process); a recursive call saves the unit's frame. A
//! task's unit can wait: the process then suspends inside the call (its event controls have
//! `rt::UNIT_PROC` as their process: their waiters are dynamic).

use crate::call::SUB_DEPTH;
use crate::codegen::merge_ranges;
use crate::types::Type;
use crate::*;

use rt::UNIT_PROC;

impl<'a> Compiler<'a> {
    /// A call of `f` (declared in scope `fs_def`) through its shared subroutine, if it gets
    /// one: a method, or a recursive or deeply nested call, of a function whose body cannot
    /// wait or start processes other than join_none fork branches; or a call of a class
    /// method task whose body can wait and fork but not start other processes. None: the call is
    /// compiled as before.
    pub(crate) fn unit_call(
        &mut self,
        f: &'a SubroutineDecl,
        fs_def: usize,
        this: Option<u32>,
        args: &[Expr],
        dflt: &[bool],
        sid: usize,
    ) -> R<Option<(Option<u32>, u32, bool)>> {
        if self.subr.no_units || self.code.pb.last().is_none_or(|p| p.proc == NONE) {
            return Ok(None);
        }
        let method = self.classes.of_scope.contains_key(&fs_def);
        // (a module task can be disabled by name, which a unit's call cannot)
        if f.is_task && !method {
            return Ok(None);
        }
        let base = self.subr.proc_base.last().copied().unwrap_or(0).min(self.subr.inline_stack.len());
        let recursive = self.subr.inline_stack[base..].iter().any(|x| x.0 == fs_def && x.1 == f.name);
        if !(method || recursive || self.subr.call_depth >= SUB_DEPTH) || !self.unit_ok(f, fs_def) {
            return Ok(None);
        }
        let key = (fs_def, if f.automatic { format!("{}#unit", f.name) } else { f.name.clone() });
        let u = match self.subr.units.get(&key) {
            Some(&u) => u,
            None => match self.compile_unit(f, &key)? {
                Some(u) => u,
                None => return Ok(None),
            },
        };
        self.sub_call(f, key, this, args, dflt, sid, false, false, Some(u)).map(Some)
    }

    /// Whether `f`'s body can be a shared subroutine (cached).
    pub(crate) fn unit_ok(&mut self, f: &SubroutineDecl, fs: usize) -> bool {
        let k = (f as *const SubroutineDecl, fs);
        if let Some(&ok) = self.subr.unit_ok.get(&k) {
            return ok;
        }
        // (an unpacked array result is returned through its variable: inlined)
        let ok = !self.ret_array(f, fs) && unit_stmt(&f.body, f.is_task);
        self.subr.unit_ok.insert(k, ok);
        ok
    }

    /// Compile the shared subroutine of instance `key` of `f`. None: it cannot be one (its
    /// code would wait, or it has unpacked array outputs).
    pub(crate) fn compile_unit(&mut self, f: &'a SubroutineDecl, key: &(usize, String)) -> R<Option<u32>> {
        let id = self.prog.units.len() as u32;
        let name = format!("{}.{}", self.scopes[key.0].name, f.name);
        self.prog.units.push(rt::UnitDef { name: name.clone(), code: vec![Instr::RetUnit { srcs: Box::new([]) }], frame: Vec::new() });
        self.subr.units.insert(key.clone(), id);
        let saved_file = self.file.clone();
        let saved_line = self.line;
        let depth = std::mem::replace(&mut self.subr.call_depth, 0);
        let forks = std::mem::take(&mut self.code.forks);
        let blocks = std::mem::take(&mut self.code.open_blocks);
        let scratch = std::mem::replace(&mut self.code.scratch_top, 0);
        self.code.pb.push(PState { proc: UNIT_PROC, unit: true, ..Default::default() });
        self.subr.proc_base.push(self.subr.inline_stack.len());
        let (start, holes, procs) = (self.prog.mem.len() as u32, self.subr.static_mem.len(), self.prog.procs.len());
        let mut lo = start;
        let outer_bad = self.subr.unit_ref_bad.replace(false);
        let r = self.unit_body(f, key, &mut lo);
        let bad = self.subr.unit_ref_bad.replace(outer_bad);
        self.subr.proc_base.pop();
        let st = self.pop_pb();
        self.file = saved_file;
        self.line = saved_line;
        self.subr.call_depth = depth;
        self.code.forks = forks;
        self.code.open_blocks = blocks;
        self.code.scratch_top = scratch;
        // (a reference the body waits on: compiled again with copies)
        let again = bad && r.is_ok() && self.subr.unit_refs.contains_key(key);
        match r {
            Ok(true) if !st.bad && !again => {}
            r => {
                self.subr.units.remove(key);
                self.subr.unit_refs.remove(key);
                // (the fork branches it made are never started: the calls are compiled as
                // before, with branches of their own)
                for pd in &mut self.prog.procs[procs..] {
                    pd.code = vec![Instr::Halt];
                    pd.frame.clear();
                }
                if again {
                    self.subr.unit_no_refs.insert(key.clone());
                    return self.compile_unit(f, key);
                }
                if r.is_ok() {
                    self.subr.unit_ok.insert((f as *const SubroutineDecl, key.0), false);
                }
                return r.map(|_| None);
            }
        };
        // the frame: the automatic variables and the memory the body allocated (temporaries,
        // hidden and automatic variables), but not static variables first made here
        let hi = self.prog.mem.len() as u32;
        let mut cut: Vec<(u32, u32)> = self.subr.static_mem[holes..].iter().copied().filter(|r| r.0 >= lo && r.1 <= hi).collect();
        cut.sort_unstable();
        let mut frame = Vec::new();
        let mut at = lo;
        for (a, b) in cut {
            if a > at {
                frame.push((at, a - at));
            }
            at = at.max(b);
        }
        if hi > at {
            frame.push((at, hi - at));
        }
        let fm = self.subr.func_inst[key].mem;
        if f.automatic && fm.1 > fm.0 {
            frame.push((fm.0, fm.1 - fm.0));
        }
        let frame = if frame.is_empty() { frame } else { merge_ranges(frame) };
        self.subr.static_mem.truncate(holes);
        self.subr.static_mem.push((start, hi));
        self.prog.units[id as usize] = rt::UnitDef { name, code: st.code, frame };
        Ok(Some(id))
    }

    /// The body of a shared subroutine, into the open code buffer. Returns false if it
    /// cannot be shared.
    /// `lo`: set to where the memory the body allocates begins.
    fn unit_body(&mut self, f: &'a SubroutineDecl, key: &(usize, String), lo: &mut u32) -> R<bool> {
        self.func_instance(f, key.0, &key.1)?;
        *lo = self.prog.mem.len() as u32;
        let (fscope, ret, ports, this_sig) = {
            let fi = &self.subr.func_inst[key];
            (fi.scope, fi.ret, fi.ports.clone(), fi.this)
        };
        // (array outputs: only for foreign code, which takes them from the unit's results,
        // `dpi_exports`)
        let array_outs = self.subr.unit_array_outs.as_ref() == Some(key);
        if ret.is_some_and(|r| self.sig(r).depth > 0) || (!array_outs && ports.iter().any(|&(d, s)| d != Dir::Input && self.sig(s).depth > 0)) {
            return Ok(false);
        }
        // an output array goes back as its handle: a static subroutine's would be the same
        // array on each call (inlined); an automatic one's starts empty on each call
        let heap_out: Vec<u32> = ports.iter().filter(|&&(d, s)| d == Dir::Output && matches!(self.sig_type(s), Type::Dyn { .. })).map(|p| p.1).collect();
        if !heap_out.is_empty() && !f.automatic {
            return Ok(false);
        }
        // `ref` formals of bits: references made by the caller (IEEE 1800-2017 13.5.2), the
        // formal's name standing for their element
        let refs = if self.subr.unit_no_refs.contains(key) { Vec::new() } else { self.unit_ref_vars(f, key, fscope, &ports) };
        let f: &'a SubroutineDecl = if refs.is_empty() {
            f
        } else {
            let mut binds = HashMap::new();
            for &(i, r) in &refs {
                let pname = self.port_name(ports[i].1);
                let k = format!("$refu:{pname}");
                self.scopes[fscope].syms.insert(k.clone(), Sym::Sig(r));
                let zero: Expr = ExprKind::Num(ferrooxide_front::ast::dec(0)).into();
                binds.insert(pname, ExprKind::Index(Box::new(ExprKind::Ident(k).into()), Box::new(zero)).into());
            }
            self.subr.unit_refs.insert(key.clone(), refs.clone());
            Box::leak(Box::new(crate::this::bind_refs(f, &binds)))
        };
        self.subr.inline_stack.push((key.0, f.name.clone(), key.clone()));
        self.code.pb.last_mut().unwrap().rets.push((ret, Vec::new()));
        let level = self.code.pb.len();
        for &s in &heap_out {
            self.reset_auto(s);
        }
        let r = self.unit_stmts(f, key.0, fscope, ret, this_sig);
        // (an error can leave code buffers of nested processes open)
        while self.code.pb.len() > level {
            self.pop_pb();
        }
        let (_, patches) = self.code.pb.last_mut().unwrap().rets.pop().unwrap();
        self.subr.inline_stack.pop();
        r?;
        let end = self.here();
        for p in patches {
            self.patch(p, end);
        }
        let mut srcs: Vec<(u32, u32)> = Vec::new();
        if let Some(r) = ret {
            let s = self.sig(r);
            srcs.push((s.slot, 2 * rt::nw(s.width) as u32));
        }
        for (i, &(dir, ps)) in ports.iter().enumerate() {
            if (dir == Dir::Output || dir == Dir::Inout) && !refs.iter().any(|r| r.0 == i) {
                let s = self.sig(ps);
                srcs.push((s.slot, 2 * rt::nw(s.width) as u32 * s.depth.max(1)));
            }
        }
        self.emit(Instr::RetUnit { srcs: srcs.into_boxed_slice() });
        // (subroutines of the unit itself: calls that are not shared)
        self.finish_subs()?;
        Ok(true)
    }

    /// The `ref` formals of `f` (unit `key`, its scope `fscope`) that are references: those of
    /// a plain bits type, each with a variable of the frame holding the reference (an array
    /// of one element, `HeapOp::Ref` / `Instr::SigRef`): (port index, variable).
    fn unit_ref_vars(&mut self, f: &SubroutineDecl, key: &(usize, String), fscope: usize, ports: &[(Dir, u32)]) -> Vec<(usize, u32)> {
        let mut out = Vec::new();
        for (i, &(_, ps)) in ports.iter().enumerate() {
            let pname = self.port_name(ps);
            if !f.refs.contains(&pname) {
                continue;
            }
            let Some(elem) = self.ref_elem(ps) else { continue };
            let path = format!("{}.{}.$refu:{pname}", self.scopes[key.0].name, f.name);
            let r = self.new_dyn_kind(path, &format!("$refu:{pname}"), elem, crate::types::DynKind::Darray, fscope);
            self.sigs.automatic.insert(r);
            self.subr.unit_ref_vars.insert(r);
            out.push((i, r));
        }
        out
    }

    /// Compile the statements of a shared subroutine's body (`ret`: its result, `this_sig`: its
    /// `this`).
    fn unit_stmts(&mut self, f: &'a SubroutineDecl, fs_def: usize, fscope: usize, ret: Option<u32>, this_sig: Option<u32>) -> R<()> {
        // an automatic function's queue result starts empty on each call
        if let (true, Some(r)) = (f.automatic, ret) {
            if let Type::Dyn { .. } = self.sig_type(r) {
                let z = self.const_slot(&Const::zero(64));
                self.emit(Instr::Store { t: rt::Target::Whole { sig: r }, s: z, mode: rt::StoreMode::Blocking });
            }
        }
        // a constructor: the base class's constructor and the property initializers first,
        // unless the body starts with `super.new(..)`
        if let (true, Some(t)) = (f.name == "new" && !crate::Compiler::calls_super_new(f), this_sig) {
            let ts = self.sig(t).slot;
            let c = self.classes.of_scope[&fs_def];
            self.ctor_prologue(c, ts, None, fscope)?;
        }
        self.auto_inits(f, fscope, f.automatic)?;
        self.stmt(&f.body, fscope)
    }
}

/// A statement that a shared subroutine can hold: no timing (except in a task), fork
/// (except in a task, or join_none), `disable` (except `disable fork`), procedural continuous
/// assignment, deferred assertion, or system task that
/// starts a process or stops.
pub(crate) fn unit_stmt(st: &Stmt, task: bool) -> bool {
    let u = |s: &Stmt| unit_stmt(s, task);
    match st {
        Stmt::Timed { body, .. } | Stmt::Wait { body, .. } => task && u(body),
        Stmt::Assign { timing: Some(_), .. } => task,
        // (fork branches are processes of their own, which use the call's frame; a
        // function's can only be join_none, IEEE 1800-2017 13.4.4)
        Stmt::Block { fork: Some(j), .. } => task || *j == ferrooxide_front::ast::Join::None,
        Stmt::WaitFork { .. } => task,
        Stmt::Disable { name, .. } => name == "fork",
        Stmt::Force { .. }
        | Stmt::Deferred { .. } => false,
        Stmt::SysTask { name, .. } => !matches!(
            name.as_str(),
            "$strobe" | "$strobeb" | "$strobeo" | "$strobeh" | "$monitor" | "$monitorb" | "$monitoro" | "$monitorh" | "$fstrobe" | "$fstrobeb" | "$fstrobeo" | "$fstrobeh" | "$fmonitor" | "$fmonitorb" | "$fmonitoro" | "$fmonitorh" | "$stop" | "$assign" | "$deassign"
        ),
        Stmt::Block { stmts, .. } => stmts.iter().all(u),
        Stmt::If { then_s, else_s, .. } => u(then_s) && else_s.as_deref().is_none_or(u),
        Stmt::Case { arms, default, .. } => arms.iter().all(|a| u(&a.1)) && default.as_deref().is_none_or(u),
        Stmt::IfMatches { .. } | Stmt::CaseMatches { .. } => st.match_bodies().into_iter().all(u),
        Stmt::For { init, step, body, .. } => u(init) && u(step) && u(body),
        Stmt::While { body, .. } | Stmt::DoWhile { body, .. } | Stmt::Repeat { body, .. } | Stmt::Forever { body, .. } | Stmt::Foreach { body, .. } => u(body),
        _ => true,
    }
}
