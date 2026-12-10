//! Calls of functions and tasks: instances of their variables, inlined bodies, argument
//! passing, process subroutines for deep calls.

use crate::expr::{has_call, Base};
use crate::types::{DynKind, Elem, Leaf, Packed, Type};
use crate::*;
use ferrooxide_rt::Target;

/// Calls nested this deep (inlined) go through a subroutine of the process instead.
pub(crate) const SUB_DEPTH: u32 = 4;

/// The instructions the check of one uncalled subroutine may emit (with shared subroutines
/// off it inlines every method it reaches); past them the check stops there.
pub(crate) const CHECK_BUDGET: usize = 100_000;

impl<'a> Compiler<'a> {
    /// The variable or port `d` of subroutine `f`'s instance (scope `fs`, key `key`); ports
    /// are added to `ports`.
    fn func_decl(&mut self, f: &'a SubroutineDecl, d: &'a Decl, fs: usize, path: &str, key: &(usize, String), ports: &mut Vec<(Dir, u32)>) -> R<()> {
        // (a `static` variable of an automatic subroutine: the one variable, once made)
        let shared = d.static_ && d.dir.is_none() && f.automatic && !key.1.ends_with("$const");
        if shared && d.names.iter().all(|dl| self.subr.static_vars.contains_key(&(key.0, dl as *const Declarator))) {
            for dl in &d.names {
                let s = self.subr.static_vars[&(key.0, dl as *const Declarator)];
                self.scopes[fs].syms.insert(dl.name.clone(), Sym::Sig(s));
            }
            return Ok(());
        }
        let t = self.decl_ty(d, fs)?;
        let dk = t.kind;
        // packed dimensions: one flat vector [W-1:0], the dimensions kept for selects
        let (m, l, signed, pk) = t.var_vector();
        let w = ((m - l).abs() + 1) as u32;
        let layout = t.layout();
        for dl in &d.names {
            let full = self.full_declarator(&t, dl)?;
            let dl = &*full;
            if let Some(h) = &dl.heap {
                // a queue or dynamic array argument or variable
                let elem = self.elem_for(dk, w, signed, t.class_name(), fs)?;
                let elem = self.nest_elem(elem, &dl.inner, fs)?;
                let sg = self.new_dyn(format!("{path}.{}", dl.name), &dl.name, elem, h, fs)?;
                self.dyn_layout(sg, layout.as_ref());
                if let Some(dir) = d.dir {
                    ports.push((dir, sg));
                }
                continue;
            }
            // (a multi-dimensional array is stored flat, row-major, as in a module)
            let mut md: Option<Vec<UnpackedDim>> = None;
            let (depth, lo, desc) = if dl.dims.len() > 1 {
                let mut dims = Vec::new();
                let mut total: u64 = 1;
                for (x, y) in &dl.dims {
                    let (a, b) = (self.const_int(x, fs)?, self.const_int(y, fs)?);
                    let n = ((a - b).abs() + 1) as u32;
                    total *= n as u64;
                    dims.push((a.min(b), n, a > b));
                }
                if total > u32::MAX as u64 {
                    return self.err(format!("array '{}' is too large", dl.name));
                }
                md = Some(dims);
                (total as u32, 0, false)
            } else if let Some((a, b)) = dl.dims.first() {
                let (a, b) = (self.const_int(a, fs)?, self.const_int(b, fs)?);
                (((a - b).abs() + 1) as u32, a.min(b), a > b)
            } else {
                (0, 0, false)
            };
            let sg = self.new_signal(format!("{path}.{}", dl.name), w, signed, depth, m, l, lo, SigKind::Reg);
            if f.automatic {
                self.not_sparse_auto(sg)?;
            }
            if desc {
                self.sigs.desc_arrays.insert(sg);
            }
            if let Some(d) = md {
                self.sigs.md_dims.insert(sg, d);
                self.scopes[fs].syms.insert(format!("$flat:{}", dl.name), Sym::Sig(sg));
            }
            if let Some(d) = &pk {
                self.sigs.packed_dims.insert(sg, d.clone());
                self.scopes[fs].syms.insert(format!("$flat:{}", dl.name), Sym::Sig(sg));
            }
            if dk == NetKind::Real {
                self.mark_real(sg);
            }
            if dk == NetKind::String {
                self.mark_string(sg);
            }
            if dk == NetKind::Event {
                self.zero_init(sg);
            }
            if dk == NetKind::Class {
                let c = self.class_named(t.class_name().unwrap_or_default(), fs)?;
                self.sigs.types[sg as usize] = Type::Class(c);
                self.zero_init(sg);
            }
            self.mark_two_state(sg, dk);
            self.scopes[fs].syms.insert(dl.name.clone(), Sym::Sig(sg));
            self.set_layout(sg, &dl.name, layout.clone(), fs)?;
            if let Some(dir) = d.dir {
                ports.push((dir, sg));
            } else if let (Some(init), false) = (&dl.init, (f.automatic && !shared) || key.1.ends_with("$const")) {
                // a static variable: its initial value once, as for a module variable
                // (automatic ones get it on each call, `auto_inits`)
                let real = dk == NetKind::Real;
                self.decl_init(init, sg, SigKind::Reg, dk, real, depth, w, None, None, &dl.name, fs)?;
            }
        }
        if d.konst {
            for dl in &d.names {
                if let Some(Sym::Sig(s)) = self.scopes[fs].syms.get(&dl.name) {
                    self.sigs.konst.insert(*s);
                }
            }
        }
        if shared {
            for dl in &d.names {
                if let Some(Sym::Sig(s)) = self.scopes[fs].syms.get(&dl.name) {
                    self.subr.static_vars.insert((key.0, dl as *const Declarator), *s);
                }
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------ functions & tasks
    /// Storage for a function/task: shared (static), or per call site for `automatic` ones
    /// (`key` distinguishes the instances).
    pub(crate) fn func_instance(&mut self, f: &'a SubroutineDecl, def_scope: usize, key: &str) -> R<()> {
        let key = (def_scope, key.to_string());
        if self.subr.func_inst.contains_key(&key) {
            return Ok(());
        }
        let path = format!("{}.{}", self.scopes[def_scope].name, f.name);
        let file = self.file.clone();
        let fs = self.new_scope(path.clone(), Some(def_scope), file);
        self.declare_typedefs(&f.typedefs, fs);
        self.local_params(&f.params, fs)?;
        self.spec_typedefs(f.typedefs.iter().map(|t| &**t), fs)?;
        // `static` variables of an automatic subroutine: one for all its instances
        // (IEEE 1800-2017 6.21), outside the instance's memory
        let shared = |d: &Decl| d.static_ && d.dir.is_none() && f.automatic && !key.1.ends_with("$const");
        let start = self.prog.mem.len() as u32;
        let mut no_ports = Vec::new();
        for d in f.decls.iter().filter(|d| shared(d)) {
            self.func_decl(f, d, fs, &path, &key, &mut no_ports)?;
        }
        let mem_lo = self.prog.mem.len() as u32;
        if mem_lo > start {
            self.subr.static_mem.push((start, mem_lo));
        }
        let sig_lo = self.prog.signals.len() as u32;
        // a method: `this`, the object's handle
        let this = match self.classes.of_scope.get(&def_scope) {
            Some(&c) => {
                let t = self.new_var(format!("{path}.this"), 64, false);
                self.sigs.types[t as usize] = Type::Class(c);
                self.scopes[fs].syms.insert("this".into(), Sym::Sig(t));
                Some(t)
            }
            None => None,
        };
        let rt = self.ret_ty(f, def_scope)?;
        let ret = if let Some(rt) = rt.as_ref().filter(|t| !t.r.unpacked.is_empty() && t.r.heap.is_empty()) {
            // an unpacked array result: an array variable named by the function
            if rt.r.unpacked.len() > 1 {
                return self.err(format!("function '{}': a multi-dimensional array result is not supported", f.name));
            }
            let names = vec![Declarator { name: f.name.clone(), dims: vec![], heap: None, inner: vec![], init: None, line: self.line }];
            // (the declaration lives as long as the elaboration; the type resolves in the
            // scope that declares the function)
            let ty = f.ret.clone().unwrap();
            let items: &'a [Item] = Box::leak(vec![Item::Decl(Decl::var(ty, names, false, self.line))].into_boxed_slice());
            self.declarations(items, fs, false, &HashMap::new(), None)?;
            let Some(Sym::Sig(sg)) = self.scopes[fs].syms.get(&f.name).cloned() else {
                return self.err(format!("function '{}': this array result type is not supported", f.name));
            };
            Some(sg)
        } else if let Some(rt) = rt {
            let t = self.func_ret_type(f, def_scope)?;
            if let Type::Dyn { kind, elem } = t {
                // a function returning a queue, dynamic or associative array
                Some(self.new_dyn_kind(path.clone(), &f.name, elem, kind, fs))
            } else {
                let (m, l, s, _) = rt.var_vector();
                let w = ((m - l).abs() + 1) as u32;
                let layout = rt.layout();
                let sg = self.new_signal(path.clone(), w, s, 0, m, l, 0, SigKind::Reg);
                // several packed dimensions: kept for selects of the result variable
                if let Some(p) = layout.as_ref().filter(|p| p.fields.is_none() && p.dims.len() > 1) {
                    self.sigs.packed_dims.insert(sg, p.dims.clone());
                    self.scopes[fs].syms.insert(format!("$flat:{}", f.name), Sym::Sig(sg));
                }
                if let Type::Class(_) = t {
                    self.sigs.types[sg as usize] = t;
                }
                if rt.kind == NetKind::Real {
                    self.mark_real(sg);
                }
                if rt.kind == NetKind::String {
                    self.mark_string(sg);
                }
                self.scopes[fs].syms.insert(f.name.clone(), Sym::Sig(sg));
                self.set_layout(sg, &f.name, layout, fs)?;
                Some(sg)
            }
        } else {
            None
        };
        let mut ports = Vec::new();
        for d in f.decls.iter().filter(|d| !shared(d)) {
            self.func_decl(f, d, fs, &path, &key, &mut ports)?;
        }
        if key.1 == f.name {
            // the static instance: reachable by hierarchical names (task.var)
            self.scopes[def_scope].children.entry(f.name.clone()).or_insert(fs);
        }
        let mem = (mem_lo, self.prog.mem.len() as u32);
        if !f.automatic && mem.1 > mem.0 {
            self.subr.static_mem.push(mem);
        }
        // an automatic subroutine's variables (per call site) are private to the process
        if f.automatic {
            self.note_frame(mem.0, mem.1);
            self.sigs.automatic.extend(sig_lo..self.prog.signals.len() as u32);
            self.subr.auto_scopes.insert(fs, f);
        }
        self.subr.func_inst.insert(key, FuncInst { scope: fs, ret, ports, mem, this });
        Ok(())
    }

    /// Inline a function or task call. Returns (return slot, width, signed).
    pub(crate) fn call(
        &mut self,
        name: &str,
        args: &[Expr],
        sid: usize,
        as_task: bool,
    ) -> R<(Option<u32>, u32, bool)> {
        if let Some(&(s, g)) = self.subr.export_calls.get(name) {
            return self.call_resolved(g, s, &g.name, None, args, sid);
        }
        let Some((f, fs_def)) = self.lookup_func(name, sid) else {
            // `x.rand_mode()`, `c.constraint_mode(0)` of a member named without `this`
            if let Some((base, m)) = name.rsplit_once('.').filter(|(_, m)| *m == "rand_mode" || *m == "constraint_mode") {
                let parts: Vec<String> = base.split('.').map(String::from).collect();
                let obj = if parts.len() == 1 { ExprKind::Ident(base.to_string()) } else { ExprKind::Hier(parts) };
                if let Some(r) = self.mode_method(&obj.into(), m, args, sid)? {
                    return Ok(r);
                }
            }
            // a method through a handle in another scope (`inst.obj.m()`)
            if let Some((obj, m)) = self.hier_handle(name, sid) {
                return self.method_call(&obj, &m, args, sid);
            }
            if let Some(mc) = self.enum_call(name, args, sid) {
                let (v, w, s) = self.self_expr(&mc, sid)?;
                return Ok((Some(v), w, s));
            }
            if let Some((f, scope)) = self.class_static_method(name, sid) {
                return self.call_resolved(f, scope, name, None, args, sid);
            }
            // `h.p.m(..)`: a method of a member through a handle the lowering did not know
            // (a foreach variable of a class key type)
            if let Some((base, m)) = name.rsplit_once('.').filter(|_| !self.classes.list.is_empty()) {
                let parts: Vec<String> = base.split('.').map(String::from).collect();
                if let Some(obj) = self.hier_member(&ExprKind::Hier(parts).into(), sid) {
                    if as_task {
                        let st = Stmt::MethodCall { obj, name: m.to_string(), args: args.to_vec(), line: self.line };
                        self.stmt(&st, sid)?;
                        return Ok((None, 0, false));
                    }
                    let (v, w, s) = self.self_expr(&ExprKind::MethodCall(Box::new(obj), m.to_string(), args.to_vec()).into(), sid)?;
                    return Ok((Some(v), w, s));
                }
            }
            // a method every class has, through `this`
            if matches!(name, "srandom" | "get_randstate" | "set_randstate") && self.lookup("this", sid).is_some() {
                return self.method_call(&ExprKind::Ident("this".into()).into(), name, args, sid);
            }
            let p: Vec<String> = name.split('.').map(String::from).collect();
            self.fixed_arr_method(&p, sid)?;
            return self.err(format!("unknown {} '{name}'", if as_task { "task" } else { "function" }));
        };
        self.call_resolved(f, fs_def, name, None, args, sid)
    }

    /// The result of a constant function call (at elaboration) whose arguments are literals
    /// or parameters and whose result is a packed value: computed at its first call, then
    /// taken from `Subr::const_calls`. None: not such a call.
    #[allow(clippy::too_many_arguments)]
    fn const_call(
        &mut self,
        f: &'a SubroutineDecl,
        fs_def: usize,
        name: &str,
        this: Option<u32>,
        args: &[Expr],
        dflt: &[bool],
        want_array: bool,
        sid: usize,
    ) -> R<Option<(Option<u32>, u32, bool)>> {
        if std::mem::take(&mut self.subr.const_call_eval)
            || f.is_task
            // (an imported function is no constant function, IEEE 1800-2017 13.4.3)
            || matches!(f.body, Stmt::Foreign(_))
            || this.is_some()
            || want_array
            || dflt.contains(&true)
            || !self.code.pb.last().is_none_or(|p| p.proc == NONE)
            || f.decls.iter().any(|d| d.dir.is_some_and(|x| x != Dir::Input))
        {
            return Ok(None);
        }
        // (a literal is self-determined; a parameter has its own width and sign: either
        // converts to the port's type alone, as no operator around it widens it first)
        let mut vals = Vec::new();
        for a in args {
            match &a.kind {
                ExprKind::Num(n) => vals.push(Const::from_number(n).or_else(|m| self.err(m))?),
                ExprKind::Ident(n) => match self.lookup(n, sid) {
                    Some(Sym::Const(c)) => vals.push(c),
                    _ => return Ok(None),
                },
                _ => return Ok(None),
            }
        }
        let Some(t) = self.ret_ty(f, fs_def)? else { return Ok(None) };
        if !t.r.heap.is_empty() || !t.r.unpacked.is_empty() || !matches!(t.r.ty, Type::Vec { .. }) {
            return Ok(None);
        }
        let key = (f as *const SubroutineDecl, fs_def, vals);
        let c = match self.subr.const_calls.get(&key) {
            Some(c) => c.clone(),
            None => {
                self.code.pb.push(PState { proc: NONE, ..Default::default() });
                self.subr.const_call_eval = true;
                let r = self.call_resolved(f, fs_def, name, None, args, sid);
                self.subr.const_call_eval = false;
                let r = r.and_then(|x| self.finish_subs().map(|_| x));
                let st = self.pop_pb();
                let (Some(slot), w, s) = r? else { return Ok(None) };
                if !st.code.is_empty() {
                    if let Err(m) = rt::vm::eval_const(&st.code, &mut self.prog.mem, &self.prog.signals) {
                        return self.err(m);
                    }
                }
                let c = self.read_const(slot, w, s);
                self.subr.const_calls.insert(key, c.clone());
                c
            }
        };
        Ok(Some((Some(self.const_slot(&c)), c.w, c.signed)))
    }

    /// Inline a call of `f` (declared in scope `fs_def`); `this`: the slot of the object's
    /// handle for a method.
    pub(crate) fn call_resolved(
        &mut self,
        f: &'a SubroutineDecl,
        fs_def: usize,
        name: &str,
        this: Option<u32>,
        args: &[Expr],
        sid: usize,
    ) -> R<(Option<u32>, u32, bool)> {
        let want_array = std::mem::take(&mut self.subr.want_array);
        self.subr.compiled.insert((fs_def, f.name.clone()));
        // named arguments (IEEE 1800 13.5.4): in the order of the ports, after the
        // positional ones
        let ordered: Vec<Expr>;
        let args: &[Expr] = if args.iter().any(|a| matches!(&a.kind, ExprKind::NamedArg(..))) {
            let names: Vec<&str> = f.decls.iter().filter(|d| d.dir.is_some()).flat_map(|d| d.names.iter().map(|n| n.name.as_str())).collect();
            let mut v: Vec<Option<Expr>> = vec![None; names.len()];
            let mut named = false;
            for (k, a) in args.iter().enumerate() {
                match &a.kind {
                    ExprKind::NamedArg(n, e) => {
                        named = true;
                        let Some(i) = names.iter().position(|x| x == n) else {
                            return self.err(format!("'{name}' has no argument '{n}'"));
                        };
                        if v[i].is_some() {
                            return self.err(format!("argument '{n}' of '{name}' is given twice"));
                        }
                        v[i] = Some((**e).clone());
                    }
                    _ if named => return self.err(format!("a positional argument after a named one in a call of '{name}'")),
                    _ if k >= names.len() => return self.err(format!("too many arguments to '{name}'")),
                    _ => v[k] = Some(a.clone()),
                }
            }
            ordered = v.into_iter().map(|x| x.unwrap_or(ExprKind::EmptyArg.into())).collect();
            &ordered
        } else {
            args
        };
        if let Stmt::Exported { forkjoin } = f.body {
            return self.exported_call(f, fs_def, forkjoin, args, sid);
        }
        // missing trailing arguments and empty ones take their default values (IEEE 1800
        // 13.5.3), evaluated in the subroutine's scope (`dflt`: after the other inputs and
        // `this` are bound)
        let mut dflt: Vec<bool> = Vec::new();
        let filled: Vec<Expr>;
        let args: &[Expr] = {
            let defaults: Vec<Option<&Expr>> =
                f.decls.iter().filter(|d| d.dir.is_some()).flat_map(|d| d.names.iter().map(|n| n.init.as_ref())).collect();
            // (`f()` of a function with one argument: no argument)
            let args = if let [Expr { kind: ExprKind::EmptyArg, .. }] = args { &[][..] } else { args };
            if args.len() < defaults.len() || args.iter().any(|a| matches!(&a.kind, ExprKind::EmptyArg)) {
                let mut v = Vec::new();
                for k in 0..defaults.len().max(args.len()) {
                    match (args.get(k), defaults.get(k)) {
                        (Some(Expr { kind: ExprKind::EmptyArg, .. }) | None, Some(Some(d))) => {
                            dflt.resize(k, false);
                            dflt.push(true);
                            v.push((*d).clone());
                        }
                        (Some(Expr { kind: ExprKind::EmptyArg, .. }) | None, _) => {
                            let missing = f.decls.iter().filter(|d| d.dir.is_some()).flat_map(|d| d.names.iter()).nth(k).map(|n| n.name.clone());
                            return self.err(match missing {
                                Some(m) => format!("argument '{m}' of '{name}' has no default value"),
                                None => format!("too many arguments to '{name}'"),
                            });
                        }
                        (Some(a), _) => v.push(a.clone()),
                    }
                }
                filled = v;
                &filled
            } else {
                args
            }
        };
        // (an event is no value: it cannot be passed to a subroutine)
        for a in args {
            if let ExprKind::Ident(n) = &a.kind {
                if let Some(Sym::Sig(s)) = self.lookup(n, sid) {
                    if self.sig(s).event {
                        let what = if f.is_task { "task" } else { "function" };
                        return self.err(format!("event '{n}' cannot be an argument of {what} '{name}'"));
                    }
                }
            }
        }
        // a constant function call with literal or parameter arguments: its result, computed
        // once (typedef widths call the same functions at every use of the type)
        if let Some(r) = self.const_call(f, fs_def, name, this, args, &dflt, want_array, sid)? {
            return Ok(r);
        }
        // a method, a recursive or deeply nested call of a function that cannot wait: through
        // its shared subroutine
        if let Some(r) = self.unit_call(f, fs_def, this, args, &dflt, sid)? {
            return Ok(r);
        }
        // a call of a function that is being inlined: recursion, through a subroutine
        // a constant function call (elaboration): every call starts afresh, also for a static
        // function, and leaves its run-time variables alone
        let fresh = f.automatic || self.code.pb.last().is_none_or(|p| p.proc == NONE);
        // (calls inlined in this process only: a fork branch started inside a call is a
        // process of its own, without that call)
        let base = self.subr.proc_base.last().copied().unwrap_or(0).min(self.subr.inline_stack.len());
        if let Some(k) = self.subr.inline_stack[base..].iter().rev().find(|x| x.0 == fs_def && x.1 == f.name).map(|x| x.2.clone()) {
            // (one subroutine per function and process: an automatic function's instances
            // have names of their own, and recursion through several functions would
            // otherwise compile new ones without end)
            let level = self.code.pb.len();
            let k = match self.subr.subs.iter().find(|r| r.level == level && r.key.0 == fs_def && std::ptr::eq(r.f, f)) {
                Some(r) if fresh => r.key.clone(),
                _ => k,
            };
            return self.sub_call(f, k, this, args, &dflt, sid, fresh, want_array, None);
        }
        // calls nested deeper than SUB_DEPTH: a subroutine of the process (one copy of the
        // body instead of one per call path)
        if self.subr.call_depth >= SUB_DEPTH {
            let level = self.code.pb.len();
            let found = self.subr.subs.iter().find(|r| r.level == level && r.key.0 == fs_def && std::ptr::eq(r.f, f)).map(|r| r.key.clone());
            let key = match found {
                Some(k) => k,
                None if fresh => {
                    self.subr.auto_count += 1;
                    let k = format!("{}#{}", f.name, self.subr.auto_count);
                    self.func_instance(f, fs_def, &k)?;
                    (fs_def, k)
                }
                None => {
                    self.func_instance(f, fs_def, &f.name)?;
                    (fs_def, f.name.clone())
                }
            };
            return self.sub_call(f, key, this, args, &dflt, sid, fresh, want_array, None);
        }
        // (a constant function call, also of an automatic function, reuses one instance:
        // its code runs once and every call starts afresh)
        let elab = self.code.pb.last().is_none_or(|p| p.proc == NONE);
        let kname = if f.automatic && !elab {
            self.subr.auto_count += 1;
            format!("{}#{}", f.name, self.subr.auto_count)
        } else if fresh {
            format!("{}$const", f.name)
        } else {
            f.name.clone()
        };
        self.func_instance(f, fs_def, &kname)?;
        let key = (fs_def, kname);
        let (fscope, ret, ports, this_sig) = {
            let fi = &self.subr.func_inst[&key];
            (fi.scope, fi.ret, fi.ports.clone(), fi.this)
        };
        if args.len() > ports.len() {
            return self.err(format!("too many arguments to '{name}'"));
        }
        // `ref` arguments that are variables or selects of one: the formal names the actual
        // while the body compiles (a reference, IEEE 1800-2017 13.5.2); the others are copied
        // in and out
        let mut bound = if f.refs.is_empty() { Vec::new() } else { self.ref_bindings(f, &ports, args, &dflt, sid)? };
        if let Stmt::Foreign(imp) = &f.body {
            bound.extend(self.open_bindings(imp, &ports, args, sid)?);
        }
        let mut saved: Vec<(String, Option<Sym>)> = Vec::new();
        let mut sels = HashMap::new();
        if !f.refs.is_empty() {
            self.check_ref_args(f, fscope, &ports, args, &bound, sid)?;
        }
        // a call that forks branches running on beside it: each call is an activation whose
        // variables those branches keep (IEEE 1800-2017 6.21), so the branches still running
        // from an earlier call give up the memory before this call sets it
        let call_evict = (f.automatic && !elab && has_open_fork(&f.body) && self.code.pb.last().is_some_and(|p| !p.unit)).then(|| {
            let e = self.emit(Instr::Evict { defs: Box::new([]) });
            let depth = self.code.pb.last().unwrap().loops.len();
            let mem = self.subr.func_inst[&key].mem;
            (e, depth, mem)
        });
        // an automatic function's queue result starts empty on each call
        if let (true, Some(r)) = (f.automatic, ret) {
            if let Type::Dyn { .. } = self.sig_type(r) {
                let z = self.const_slot(&Const::zero(64));
                self.emit(Instr::Store { t: Target::Whole { sig: r }, s: z, mode: rt::StoreMode::Blocking });
            }
        }
        // a queue or dynamic array goes only with a port of such a type (IEEE 1800-2017
        // 13.3, assignment compatible types)
        for (i, a) in args.iter().enumerate() {
            let ps = ports[i].1;
            let port_dyn = matches!(self.sig_type(ps), Type::Dyn { .. });
            if !port_dyn && self.sig(ps).depth == 0 && matches!(self.type_of(a, sid), Ok(Type::Dyn { .. })) {
                let pname = self.sig(ps).name.rsplit('.').next().unwrap_or_default().to_string();
                return self.err(format!("argument '{pname}' of '{}' is not a queue or dynamic array; it cannot be given one", f.name));
            }
        }
        // inputs: all arguments are evaluated before the first is assigned (a call of the same
        // function in a later one, `add(1, add(4, 2))`, uses the same port variables)
        let mut vals = Vec::new();
        for (i, a) in args.iter().enumerate() {
            let (dir, ps) = ports[i];
            if let Some((_, n, RefBind::Heap(kind, elem))) = bound.iter().find(|b| b.0 == i) {
                // an element of a queue or dynamic array: a reference to it, made now (it
                // follows the element while it is in the array, 7.10.3), private to the
                // process
                let ExprKind::Index(arr, ix) = &a.kind else { unreachable!("ref_bindings") };
                let Ok(Some(Base::Sig(home))) = self.resolve_base(arr, sid) else { unreachable!("ref_bindings") };
                let k = format!("$refq:{}", saved.len());
                let old = self.scopes[fscope].syms.get(&k).cloned();
                self.subr.auto_count += 1;
                let path = format!("{}.{}.$ref{}", self.scopes[fs_def].name, f.name, self.subr.auto_count);
                let lo = self.prog.mem.len() as u32;
                let r = self.new_dyn_kind(path, &k, *elem, *kind, fscope);
                self.note_frame(lo, self.prog.mem.len() as u32);
                self.sigs.automatic.insert(r);
                let home = self.redir(home);
                self.sigs.ref_homes.insert(r, home);
                saved.push((k.clone(), old));
                let slot = self.sig(r).slot;
                self.elem_ref(arr, ix, slot, sid)?;
                let zero: Expr = ExprKind::Num(dec(0)).into();
                sels.insert(n.clone(), ExprKind::Index(Box::new(ExprKind::Ident(k).into()), Box::new(zero)).into());
                continue;
            }
            if let Some((_, n, RefBind::Sel)) = bound.iter().find(|b| b.0 == i) {
                // (the select's indexes are evaluated here, once: the formal names the element
                // the call was given, 13.5.2)
                let path = format!("{}.{}", self.scopes[fs_def].name, f.name);
                let x = self.ref_select(a, sid, fscope, &path, &mut saved)?;
                sels.insert(n.clone(), x);
                continue;
            }
            if dflt.get(i) == Some(&true) && dir == Dir::Input && self.sig(ps).depth == 0 || bound.iter().any(|b| b.0 == i) {
                continue;
            }
            if self.sig(ps).depth > 0 {
                // an unpacked array: copied in element by element
                if dir == Dir::Input || dir == Dir::Inout {
                    self.array_arg(ps, fscope, a, sid, true)?;
                }
                continue;
            }
            if dir == Dir::Input || dir == Dir::Inout {
                self.check_enum_arg(ps, a, sid, true)?;
                let pw = self.sig(ps).width;
                let real = self.sig_type(ps);
                let pl = self.layout(ps);
                let mut v = self.value_for(a, sid, pw, real, pl.as_deref())?;
                if args[i + 1..].iter().any(has_call) {
                    let t = self.ptmp(pw);
                    self.emit(Instr::Copy { d: t, s: v, w: pw });
                    v = t;
                }
                vals.push((ps, v));
            }
        }
        for (ps, v) in vals {
            self.emit(Instr::Store { t: Target::Whole { sig: ps }, s: v, mode: rt::StoreMode::Blocking });
        }
        if let (Some(h), Some(t)) = (this, this_sig) {
            let ts = self.sig(t).slot;
            self.emit(Instr::Copy { d: ts, s: h, w: 64 });
            // a constructor: the base class's constructor and the property initializers
            // first, unless the body starts with `super.new(..)`
            if f.name == "new" && !crate::Compiler::calls_super_new(f) {
                let c = self.classes.of_scope[&fs_def];
                self.ctor_prologue(c, ts, None, fscope)?;
            }
        }
        self.default_args(args, &dflt, &ports, fscope)?;
        self.subr.call_depth += 1;
        self.subr.inline_stack.push((fs_def, f.name.clone(), key.clone()));
        self.code.pb.last_mut().unwrap().rets.push((ret, Vec::new()));
        let saved_file = self.file.clone();
        // the body is a block `disable <task>` can end
        let bpath = format!("{}.{}", self.scopes[fs_def].name, f.name);
        let reg = self.open_block(bpath);
        // (member chains of a struct name its flat storage, `$flat:x`: the same signal)
        for (_, n, a) in &bound {
            let RefBind::Var(a) = a else { continue };
            for k in [n.clone(), format!("$flat:{n}")] {
                if k == *n || self.scopes[fscope].syms.contains_key(&k) {
                    let old = self.scopes[fscope].syms.insert(k.clone(), Sym::Sig(*a));
                    saved.push((k, old));
                }
            }
        }
        // (a select: the body with the formal's name replaced by the frozen select; kept for
        // the elaboration, as the declarations are)
        let f: &'a SubroutineDecl = if sels.is_empty() { f } else { Box::leak(Box::new(crate::this::bind_refs(f, &sels))) };
        if let Some((e, depth, (lo, hi))) = call_evict {
            self.code.pb.last_mut().unwrap().call_autos.push(crate::LoopAutos { depth, mem: vec![(lo, hi - lo)], evict: e });
        }
        let r = self.auto_inits(f, fscope, fresh).and_then(|_| self.stmt(&f.body, fscope));
        if call_evict.is_some() {
            self.code.pb.last_mut().unwrap().call_autos.pop();
        }
        for (n, old) in saved {
            match old {
                Some(o) => self.scopes[fscope].syms.insert(n, o),
                None => self.scopes[fscope].syms.remove(&n),
            };
        }
        self.subr.call_depth -= 1;
        self.subr.inline_stack.pop();
        // (an error inside a fork branch of the body leaves the branch's process open: the
        // compilation ends here)
        r?;
        self.close_block(reg);
        self.file = saved_file;
        let (_, patches) = self.code.pb.last_mut().unwrap().rets.pop().unwrap();
        let end = self.here();
        for p in patches {
            self.patch(p, end);
        }
        // outputs
        for (i, a) in args.iter().enumerate() {
            let (dir, ps) = ports[i];
            if (dir == Dir::Output || dir == Dir::Inout) && !bound.iter().any(|b| b.0 == i) {
                if self.sig(ps).depth > 0 {
                    self.array_arg(ps, fscope, a, sid, false)?;
                    continue;
                }
                if matches!(self.sig_type(ps), Type::Dyn { .. }) && self.array_dims(a, sid)?.is_some() {
                    // a dynamic array into a fixed-size one: an assignment (7.6)
                    self.subr.auto_count += 1;
                    let n = format!("$arg{}", self.subr.auto_count);
                    self.scopes[sid].syms.insert(n.clone(), Sym::Sig(ps));
                    let st = Stmt::Assign { lhs: a.clone(), rhs: ExprKind::Ident(n).into(), nonblocking: false, timing: None, line: self.line };
                    self.stmt(&st, sid)?;
                    continue;
                }
                self.check_enum_arg(ps, a, sid, false)?;
                let info = self.sig(ps).clone();
                self.store_value(&stmt::Lhs::Expr(a, sid), info.slot, info.width, rt::StoreMode::Blocking)?;
            }
        }
        self.subr.last_ret = ret;
        Ok(match ret {
            Some(r) => {
                let i = self.sig(r);
                if i.depth > 0 && !want_array {
                    return self.err(format!("the result of '{name}' is an unpacked array: it can only be assigned to an array"));
                }
                (Some(i.slot), i.width, i.signed)
            }
            None => (None, 0, false),
        })
    }

    /// A call of `extern` subroutine `f` of the interface instance of scope `iface` (IEEE
    /// 1800-2017 25.7.4): of the body a module connected to it gives (`task port.name`), or,
    /// `extern forkjoin`, of those of all such modules at once (a fork joining them all).
    fn exported_call(&mut self, f: &'a SubroutineDecl, iface: usize, forkjoin: bool, args: &[Expr], sid: usize) -> R<(Option<u32>, u32, bool)> {
        let bodies = self.exported_bodies(iface, &f.name);
        let inst = self.scopes[iface].name.clone();
        match (bodies.as_slice(), forkjoin) {
            ([], _) => self.err(format!("no module connected to interface '{inst}' gives the body of '{}' (`task <port>.{}`)", f.name, f.name)),
            ([(s, g)], _) => self.call_resolved(g, *s, &g.name, None, args, sid),
            (_, false) => self.err(format!("'{}' of interface '{inst}' has bodies in several modules: only an `extern forkjoin` task may", f.name)),
            (v, true) => {
                let mut stmts = Vec::new();
                for &(s, g) in v {
                    let n = format!("$export{}", self.subr.export_calls.len());
                    self.subr.export_calls.insert(n.clone(), (s, g));
                    stmts.push(Stmt::TaskCall { name: n, args: args.to_vec(), line: self.line });
                }
                let fork = Stmt::Block { name: None, decls: vec![], imports: vec![], params: vec![], typedefs: vec![], stmts, fork: Some(Join::All) };
                let fork: &'a Stmt = Box::leak(Box::new(fork));
                self.stmt(fork, sid)?;
                Ok((None, 0, false))
            }
        }
    }

    /// The bodies of `extern` subroutine `name` of the interface instance of scope `iface`:
    /// `task port.name` in modules whose `port` is that instance (declaring scope, body), in
    /// elaboration order.
    fn exported_bodies(&self, iface: usize, name: &str) -> Vec<(usize, &'a SubroutineDecl)> {
        let mut v = Vec::new();
        for s in 0..self.scopes.len() {
            for (k, &g) in &self.scopes[s].funcs {
                let Some((port, m)) = k.split_once('.') else { continue };
                if m == name && self.hier_scope(&[port.to_string()], s) == Some(iface) {
                    v.push((s, g));
                }
            }
        }
        v.sort_by_key(|x| x.0);
        v
    }

    /// The `ref` arguments of an inlined call that are variables of the formal's type, or
    /// selects of one: (argument index, formal's name, what it binds to). The body refers to
    /// the actual itself through the formal's name.
    fn ref_bindings(&mut self, f: &SubroutineDecl, ports: &[(Dir, u32)], args: &[Expr], dflt: &[bool], sid: usize) -> R<Vec<(usize, String, RefBind)>> {
        let mut out = Vec::new();
        for (i, a) in args.iter().enumerate() {
            let ps = ports[i].1;
            let pname = self.sig(ps).name.rsplit('.').next().unwrap_or_default().to_string();
            if !f.refs.contains(&pname) || dflt.get(i) == Some(&true) {
                continue;
            }
            if !matches!(a.kind, ExprKind::Ident(_) | ExprKind::Hier(_)) {
                if let Some((kind, elem)) = self.ref_heap_ok(a, ps, sid)? {
                    out.push((i, pname, RefBind::Heap(kind, elem)));
                } else if self.ref_select_ok(a, ps, sid)? {
                    out.push((i, pname, RefBind::Sel));
                }
                continue;
            }
            let Ok(Some(Base::Sig(s))) = self.resolve_base(a, sid) else { continue };
            let s = self.redir(s);
            let (x, p) = (self.sig(s), self.sig(ps));
            // (a net, an array or a type that differs: copied, as before)
            let same = x.kind != SigKind::Wire && x.depth == 0 && p.depth == 0 && x.width == p.width && x.signed == p.signed && !x.event;
            let same = same && self.sigs.two_state.contains(&s) == self.sigs.two_state.contains(&ps);
            // (a declaration without a layout of its own: the type and width say it all)
            let layout = match (self.layout(s), self.layout(ps)) {
                (None, None) => true,
                (Some(a), Some(b)) => a.same_shape(&b),
                (Some(l), None) | (None, Some(l)) => l.fields.is_none() && l.enum_names.is_none(),
            };
            if same && layout && self.sig_type(s) == self.sig_type(ps) {
                out.push((i, pname, RefBind::Var(s)));
            }
        }
        Ok(out)
    }

    /// The open array formals of import `imp` (IEEE 1800-2017 35.5.6.1) given a whole
    /// fixed-size unpacked array variable with as many dimensions and elements of the same
    /// width: the formal names the actual, so C sees its dimensions, bounds and storage (the
    /// others are copied into the dynamic array formal, bounds [0:n-1]).
    fn open_bindings(&mut self, imp: &ForeignImport, ports: &[(Dir, u32)], args: &[Expr], sid: usize) -> R<Vec<(usize, String, RefBind)>> {
        let mut out = Vec::new();
        for (i, a) in args.iter().enumerate() {
            let ps = ports[i].1;
            let pname = self.sig(ps).name.rsplit('.').next().unwrap_or_default().to_string();
            let Some(p) = imp.ports.iter().find(|p| p.name == pname && p.open > 0) else { continue };
            if !matches!(a.kind, ExprKind::Ident(_) | ExprKind::Hier(_)) {
                continue;
            }
            let Ok(Some(Base::Sig(s))) = self.resolve_base(a, sid) else { continue };
            let s = self.redir(s);
            let x = self.sig(s);
            if x.depth == 0 || x.sparse || x.kind == SigKind::Wire {
                continue;
            }
            // (the leaf element of the formal's nested dynamic arrays)
            let Type::Dyn { mut elem, .. } = self.sig_type(ps) else { continue };
            while elem.nested != NONE {
                elem = self.sigs.nested[elem.nested as usize].1;
            }
            let elem_w = if elem.class == NONE { elem.w } else { 0 };
            let w = self.sig(s).width;
            match self.array_dims(a, sid)? {
                Some((_, _, dims)) if dims.len() as u32 == p.open && w == elem_w => out.push((i, pname, RefBind::Var(s))),
                _ => {}
            }
        }
        Ok(out)
    }

    /// Whether actual `a` of `ref` formal `ps` is a select the formal can name: element and
    /// bit or part selects (`m[i][j]`, `v[i]`, `v[k +: 4]`, constant part selects) or whole
    /// struct members (`s.f`, `a[i].f`) of a variable that is not a queue, dynamic or
    /// associative array, of the formal's type.
    fn ref_select_ok(&mut self, a: &Expr, ps: u32, sid: usize) -> R<bool> {
        // the variable under the selects, and the number of selects
        let mut root = a;
        let mut n = 0;
        let mut member = false;
        loop {
            root = match &root.kind {
                ExprKind::Index(b, _) | ExprKind::IndexedRange(b, _, _, _) => b,
                ExprKind::Range(b, m, l) if self.is_const_expr(m, sid) && self.is_const_expr(l, sid) => b,
                ExprKind::Member(b, _) => {
                    member = true;
                    b
                }
                ExprKind::Ident(_) => break,
                _ => return Ok(false),
            };
            n += 1;
        }
        if let ExprKind::IndexedRange(_, _, w, _) = &a.kind {
            if !self.is_const_expr(w, sid) {
                return Ok(false);
            }
        }
        let Ok(Some(Base::Sig(s))) = self.resolve_base(root, sid) else { return Ok(false) };
        let s = self.redir(s);
        let (x, p) = (self.sig(s), self.sig(ps));
        // (the number of unpacked dimensions)
        let dims = if x.depth == 0 { 0 } else { self.sigs.md_dims.get(&s).map_or(1, Vec::len) };
        if x.kind == SigKind::Wire || x.event || p.depth > 0 || matches!(self.sig_type(s), Type::Dyn { .. }) {
            return Ok(false);
        }
        if !matches!(self.type_of(a, sid), Ok(t) if t == self.sig_type(ps)) {
            return Ok(false);
        }
        // an element (the array's packed type): the same layout; a select: plain bits
        let plain = |l: &Option<Rc<Packed>>| l.as_ref().is_none_or(|l| l.fields.is_none() && l.enum_names.is_none());
        if member {
            // a whole member of a struct variable (`s.f`, `a[i].f`): bits (no tagged union
            // member, nothing on the heap) of the formal's kind and layout
            let Some(Ok(w)) = self.struct_walk(a, sid, true) else { return Ok(false) };
            let Some(t) = w.ty.filter(|t| !w.tag_write && w.leaf == Leaf::Bits && t.dyn_arr.is_none() && t.class.is_none()) else { return Ok(false) };
            if t.two_state != self.sigs.two_state.contains(&ps) {
                return Ok(false);
            }
            let pl = self.layout(ps);
            return Ok(match &pl {
                Some(l) if t.fields.is_some() || l.fields.is_some() => t.same_shape(l),
                _ => t.fields.is_none() && t.enum_names.is_none() && plain(&pl),
            });
        }
        if self.sigs.two_state.contains(&s) != self.sigs.two_state.contains(&ps) {
            return Ok(false);
        }
        Ok(match (self.layout(s), self.layout(ps)) {
            (a, b) if n == dims => match (a, b) {
                (Some(a), Some(b)) => a.same_shape(&b),
                (a, b) => plain(&a) && plain(&b),
            },
            (_, b) => plain(&b),
        })
    }

    /// Whether actual `a` of `ref` formal `ps` is an element of a queue or dynamic array
    /// variable (`q[i]`), of the formal's type: the array's kind and element type.
    fn ref_heap_ok(&mut self, a: &Expr, ps: u32, sid: usize) -> R<Option<(DynKind, Elem)>> {
        let ExprKind::Index(arr, _) = &a.kind else { return Ok(None) };
        if !matches!(arr.kind, ExprKind::Ident(_) | ExprKind::Hier(_)) {
            return Ok(None);
        }
        let Ok(Some(Base::Sig(s))) = self.resolve_base(arr, sid) else { return Ok(None) };
        let s = self.redir(s);
        let Type::Dyn { kind, elem } = self.sig_type(s) else { return Ok(None) };
        let p = self.sig(ps);
        if matches!(kind, DynKind::Assoc(_)) || elem.nested != NONE || p.depth > 0 || p.event {
            return Ok(None);
        }
        let bits = elem.leaf == Leaf::Bits && elem.class == NONE;
        let plain = self.layout(ps).is_none_or(|l| l.fields.is_none() && l.enum_names.is_none());
        let same = elem.ty() == self.sig_type(ps) && plain && (!bits || elem.two_state == self.sigs.two_state.contains(&ps));
        Ok(same.then_some((kind, elem)))
    }

    /// Select `a` (`ref_select_ok`) as the formal's binding in the body (scope `fscope`): its
    /// variable through a hidden name, each index that is not constant evaluated now into a
    /// hidden variable of `path` (IEEE 1800-2017 13.5.2: the reference is to the element
    /// selected at the call). The hidden names are added to `saved` for removal.
    fn ref_select(&mut self, a: &Expr, sid: usize, fscope: usize, path: &str, saved: &mut Vec<(String, Option<Sym>)>) -> R<Expr> {
        let b = |x: Expr| Box::new(x);
        Ok(match &a.kind {
            ExprKind::Ident(n) => {
                let Ok(Some(Base::Sig(s))) = self.resolve_base(a, sid) else { return self.err(format!("cannot pass '{n}' by reference")) };
                let k = format!("$ref:{}", saved.len());
                let mut names = vec![(k.clone(), Sym::Sig(s))];
                if let Some(fl) = self.lookup(&format!("$flat:{n}"), sid) {
                    names.push((format!("$flat:{k}"), fl));
                }
                for (nm, sym) in names {
                    let old = self.scopes[fscope].syms.insert(nm.clone(), sym);
                    saved.push((nm, old));
                }
                ExprKind::Ident(k).into()
            }
            ExprKind::Index(x, i) => ExprKind::Index(b(self.ref_select(x, sid, fscope, path, saved)?), b(self.ref_index(i, sid, fscope, path, saved)?)).into(),
            ExprKind::Member(x, m) => ExprKind::Member(b(self.ref_select(x, sid, fscope, path, saved)?), m.clone()).into(),
            ExprKind::Range(x, m, l) => {
                let (m, l) = (self.ref_index(m, sid, fscope, path, saved)?, self.ref_index(l, sid, fscope, path, saved)?);
                ExprKind::Range(b(self.ref_select(x, sid, fscope, path, saved)?), b(m), b(l)).into()
            }
            ExprKind::IndexedRange(x, i, w, up) => {
                let (i, w) = (self.ref_index(i, sid, fscope, path, saved)?, self.ref_index(w, sid, fscope, path, saved)?);
                ExprKind::IndexedRange(b(self.ref_select(x, sid, fscope, path, saved)?), b(i), b(w), *up).into()
            }
            _ => return self.err("this ref argument cannot be passed by reference"),
        })
    }

    /// Index `i` of a select bound to a `ref` formal (`ref_select`): a constant as a literal,
    /// otherwise a hidden variable holding its value now.
    fn ref_index(&mut self, i: &Expr, sid: usize, fscope: usize, path: &str, saved: &mut Vec<(String, Option<Sym>)>) -> R<Expr> {
        if let Some(v) = if self.is_const_expr(i, sid) { self.const_index(i, sid)? } else { None } {
            let lit: Expr = ExprKind::Num(dec(v.unsigned_abs())).into();
            return Ok(if v < 0 { ExprKind::Unary(UnOp::Neg, Box::new(lit)).into() } else { lit });
        }
        let t = self.type_of(i, sid)?;
        let (w, signed) = (t.width(), t.signed());
        self.subr.auto_count += 1;
        // (private to the process, as the call's own automatic variables are)
        let lo = self.prog.mem.len() as u32;
        let v = self.new_var(format!("{path}.$ref{}", self.subr.auto_count), w, signed);
        self.note_frame(lo, self.prog.mem.len() as u32);
        self.sigs.automatic.insert(v);
        let x = self.value_for(i, sid, w, Type::vec(w, signed), None)?;
        self.emit(Instr::Store { t: Target::Whole { sig: v }, s: x, mode: rt::StoreMode::Blocking });
        let k = format!("$refi:{}", saved.len());
        let old = self.scopes[fscope].syms.insert(k.clone(), Sym::Sig(v));
        saved.push((k.clone(), old));
        Ok(ExprKind::Ident(k).into())
    }

    /// `ref` arguments that are not bound to their actual (`bound`, see `ref_bindings`) are
    /// copied in and out like `inout` ones (IEEE 1800-2017 13.5.2 passes a reference). The two
    /// differ only where the actual changes or is read through another path during the call:
    /// a task that can wait (unless the actual is a variable of the calling automatic
    /// subroutine, which nothing else sees while the caller waits), or a body that names the
    /// actual's variable itself. Those calls are rejected.
    fn check_ref_args(&mut self, f: &SubroutineDecl, fscope: usize, ports: &[(Dir, u32)], args: &[Expr], bound: &[(usize, String, RefBind)], sid: usize) -> R<()> {
        if f.is_task && may_wait(&f.body) {
            for (i, a) in args.iter().enumerate() {
                let pname = self.sig(ports[i].1).name.rsplit('.').next().unwrap_or_default().to_string();
                if f.refs.contains(&pname) && !bound.iter().any(|b| b.0 == i) && !self.caller_private(a, sid) {
                    return self.err(format!(
                        "a ref argument of task '{}', which can wait, is not supported (it is passed by copy) unless it is a variable of the calling automatic subroutine",
                        f.name
                    ));
                }
            }
        }
        let mut used: Vec<u32> = Vec::new();
        let mut reads = Vec::new();
        self.reads_stmt(&f.body, fscope, &mut reads);
        used.extend(reads.into_iter().map(|r| r.0));
        self.blocking_writes(&f.body, fscope, &mut used);
        for (i, a) in args.iter().enumerate() {
            let pname = self.sig(ports[i].1).name.rsplit('.').next().unwrap_or_default().to_string();
            if !f.refs.contains(&pname) || bound.iter().any(|b| b.0 == i) {
                continue;
            }
            let mut base = a;
            while let ExprKind::Index(b, _) | ExprKind::Range(b, _, _) | ExprKind::IndexedRange(b, _, _, _) = &base.kind {
                base = b;
            }
            if !matches!(base.kind, ExprKind::Ident(_) | ExprKind::Hier(_)) {
                if !matches!(base.kind, ExprKind::Member(..) | ExprKind::Concat(_)) {
                    return self.err(format!("ref argument '{pname}' of '{}' needs a variable", f.name));
                }
                continue;
            }
            if let Ok(Some(Base::Sig(s))) = self.resolve_base(base, sid) {
                let s = self.redir(s);
                // (a variable of an automatic subroutine given to a recursive call of it: the
                // names in the called body refer to the callee's own variables)
                let own = f.automatic && self.scopes[fscope].syms.values().any(|v| matches!(v, Sym::Sig(x) if *x == s));
                let used_r: Vec<u32> = used.iter().map(|&u| self.redir(u)).collect();
                if !own && used_r.contains(&s) {
                    return self.err(format!(
                        "ref argument '{pname}' of '{}' is given '{}', which the subroutine also uses by name: not supported (a ref is passed by copy)",
                        f.name,
                        self.sig(s).name
                    ));
                }
            }
        }
        Ok(())
    }

    /// The variable `a` (in scope `sid`), or a select of it, is an automatic variable of the
    /// subroutine instance the call is in, and that subroutine starts no branches that run on
    /// beside it (`join_any`, `join_none`): no other process reaches the variable while the
    /// call waits.
    fn caller_private(&mut self, a: &Expr, sid: usize) -> bool {
        let mut base = a;
        while let ExprKind::Index(b, _) | ExprKind::Range(b, _, _) | ExprKind::IndexedRange(b, _, _, _) = &base.kind {
            base = b;
        }
        if !matches!(base.kind, ExprKind::Ident(_)) {
            return false;
        }
        let Ok(Some(Base::Sig(s))) = self.resolve_base(base, sid) else {
            return false;
        };
        if !self.sigs.automatic.contains(&s) {
            return false;
        }
        let mut c = Some(sid);
        while let Some(x) = c {
            if let Some(f) = self.subr.auto_scopes.get(&x) {
                return !has_open_fork(&f.body);
            }
            c = self.scopes[x].parent;
        }
        false
    }

    /// An unpacked array argument `a` (in scope `sid`) of array port `ps` (of the subroutine
    /// instance in scope `fscope`): copied element by element into the port (`into`) or out of
    /// it to the argument (7.6: arrays of the same shape, elements left to right).
    fn array_arg(&mut self, ps: u32, fscope: usize, a: &Expr, sid: usize, into: bool) -> R<()> {
        let pname = self.sig(ps).name.rsplit('.').next().unwrap_or_default().to_string();
        let port: Expr = ExprKind::Ident(pname.clone()).into();
        let Some(ArrayElems { shape: lshape, elems: li, .. }) = self.array_elems(&port, fscope)? else {
            return self.err(format!("argument '{pname}': an array of this kind is not supported as an argument"));
        };
        if into && matches!(a.kind, ExprKind::Pattern(..) | ExprKind::Call(..) | ExprKind::MethodCall(..) | ExprKind::StaticCall(..) | ExprKind::Cond(..)) {
            // a pattern, a call's result or a choice of arrays: assigned to the port
            self.subr.auto_count += 1;
            let n = format!("$arg{}", self.subr.auto_count);
            self.scopes[sid].syms.insert(n.clone(), Sym::Sig(ps));
            let st = Stmt::Assign { lhs: ExprKind::Ident(n).into(), rhs: a.clone(), nonblocking: false, timing: None, line: self.line };
            return self.stmt(&st, sid);
        }
        let Some(ArrayElems { width: rw, shape: rshape, elems: ri, .. }) = self.any_array_elems(a, sid)? else {
            return self.err(format!("argument '{pname}' is an array: it needs an array of the same shape"));
        };
        let w = self.sig(ps).width;
        if lshape != rshape || w != rw {
            return self.err(format!(
                "argument '{pname}' ({}) given an array {}",
                Self::shape_str(&lshape, w),
                Self::shape_str(&rshape, rw)
            ));
        }
        // (by the element type: reals, strings and handles are not vectors)
        let ty = self.sig_type(ps);
        for (l, r) in li.into_iter().zip(ri) {
            let (src, ss, dst, ds) = if into { (r, sid, l, fscope) } else { (l, fscope, r, sid) };
            let v = match ty {
                Type::Vec { .. } => self.expr(&src, ss, w, false)?,
                _ => self.value_for(&src, ss, w, ty, None)?,
            };
            self.store_value(&stmt::Lhs::Expr(&dst, ds), v, w, rt::StoreMode::Blocking)?;
        }
        Ok(())
    }

    /// The initializers of an automatic subroutine's variables (`fresh`: also of a static
    /// one called in a constant expression), applied on each call.
    /// The initializers of a call's automatic variables (`fresh`: all, the subroutine is
    /// automatic; else those declared `automatic` in a static one).
    pub(crate) fn auto_inits(&mut self, f: &'a SubroutineDecl, fscope: usize, fresh: bool) -> R<()> {
        for d in f.decls.iter().filter(|d| d.dir.is_none() && (fresh || d.automatic)) {
            // (a `static` variable of an automatic subroutine: initialized once, `func_decl`)
            let def = self.scopes[fscope].parent.unwrap_or(fscope);
            if d.names.iter().any(|n| self.subr.static_vars.contains_key(&(def, n as *const Declarator))) {
                continue;
            }
            for n in &d.names {
                if let Some(init) = &self.init_of(d, n, fscope)? {
                    let st = Stmt::Assign { lhs: ExprKind::Ident(n.name.clone()).into(), rhs: init.clone(), nonblocking: false, timing: None, line: n.line };
                    self.code.init_write = true;
                    let r = self.stmt(&st, fscope);
                    self.code.init_write = false;
                    r?;
                } else if let Some(Sym::Sig(s)) = self.scopes[fscope].syms.get(&n.name).cloned() {
                    self.reset_auto(s);
                }
            }
        }
        Ok(())
    }

    /// An automatic variable without an initializer starts each call at its default value
    /// (IEEE 1800-2017 6.21): the words it has before time 0, copied back.
    pub(crate) fn reset_auto(&mut self, s: u32) {
        let i = self.sig(s);
        if i.event || i.alias_of.is_some() {
            return;
        }
        let (slot, n) = (i.slot, 2 * rt::nw(i.width) as u32 * i.depth.max(1));
        let image = self.prog.mem[slot as usize..(slot + n) as usize].to_vec();
        let src = match self.subr.default_images.get(&image) {
            Some(&k) => k,
            None => {
                let k = self.prog.mem.len() as u32;
                self.prog.mem.extend_from_slice(&image);
                self.subr.default_images.insert(image, k);
                k
            }
        };
        self.emit(Instr::Reset { d: slot, s: src, n });
    }

    /// The inputs that take their default values (`dflt`), evaluated in the subroutine's
    /// scope `fscope` once its other inputs and `this` are bound.
    fn default_args(&mut self, args: &[Expr], dflt: &[bool], ports: &[(Dir, u32)], fscope: usize) -> R<()> {
        for (i, a) in args.iter().enumerate() {
            let (dir, ps) = ports[i];
            if dflt.get(i) != Some(&true) || dir != Dir::Input || self.sig(ps).depth > 0 {
                continue;
            }
            self.check_enum_arg(ps, a, fscope, true)?;
            let pw = self.sig(ps).width;
            let real = self.sig_type(ps);
            let pl = self.layout(ps);
            let v = self.value_for(a, fscope, pw, real, pl.as_deref())?;
            self.emit(Instr::Store { t: Target::Whole { sig: ps }, s: v, mode: rt::StoreMode::Blocking });
        }
        Ok(())
    }

    /// A call through a subroutine of the process (a recursive or deeply nested one): save the
    /// temporaries (`whole`: also the function's variables, an automatic one), pass the
    /// arguments, jump to the subroutine; results come back in fresh temporaries. `unit`: a
    /// call of that shared subroutine (`unit.rs`) instead.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn sub_call(
        &mut self,
        f: &'a SubroutineDecl,
        key: (usize, String),
        this: Option<u32>,
        args: &[Expr],
        dflt: &[bool],
        sid: usize,
        whole: bool,
        want_array: bool,
        unit: Option<u32>,
    ) -> R<(Option<u32>, u32, bool)> {
        if self.subr.check_from.is_some_and(|from| self.subr.emitted - from > CHECK_BUDGET) {
            self.subr.check_cut = true;
            return self.err("the check of an uncalled subroutine stopped at its size limit");
        }
        let (fscope, ret, ports, this_sig) = {
            let fi = &self.subr.func_inst[&key];
            (fi.scope, fi.ret, fi.ports.clone(), fi.this)
        };
        if args.len() > ports.len() {
            return self.err(format!("too many arguments to '{}'", f.name));
        }
        // `ref` formals that are references (`unit_refs`): how each actual is passed
        let urefs = unit.and_then(|_| self.subr.unit_refs.get(&key).cloned()).unwrap_or_default();
        let mut passed: Vec<(usize, u32, UnitRef)> = Vec::new();
        for &(i, r) in &urefs {
            let Some(a) = args.get(i).filter(|_| dflt.get(i) != Some(&true)) else {
                return self.err(format!("a default for ref argument '{}' of '{}' is not supported", self.port_name(ports[i].1), f.name));
            };
            let how = self.unit_ref_kind(a, ports[i].1, sid)?;
            passed.push((i, r, how));
        }
        if !f.refs.is_empty() {
            let bound: Vec<(usize, String, RefBind)> = passed.iter().filter(|p| !matches!(p.2, UnitRef::Copy)).map(|p| (p.0, String::new(), RefBind::Sel)).collect();
            self.check_ref_args(f, fscope, &ports, args, &bound, sid)?;
        }
        // (an unpacked array result comes back as one value of all its words)
        let arr_ret = ret.filter(|&r| self.sig(r).depth > 0);
        if arr_ret.is_some() && !want_array {
            return self.err(format!("the result of '{}' is an unpacked array: it can only be assigned to an array", f.name));
        }
        for (i, a) in args.iter().enumerate() {
            let ps = ports[i].1;
            let port_dyn = matches!(self.sig_type(ps), Type::Dyn { .. });
            if !port_dyn && self.sig(ps).depth == 0 && matches!(self.type_of(a, sid), Ok(Type::Dyn { .. })) {
                let pname = self.sig(ps).name.rsplit('.').next().unwrap_or_default().to_string();
                return self.err(format!("argument '{pname}' of '{}' is not a queue or dynamic array; it cannot be given one", f.name));
            }
        }
        // argument values first (they may read the current frame)
        let mut vals = Vec::new();
        if let (Some(h), Some(t)) = (this, this_sig) {
            let k = self.tmp(64);
            self.emit(Instr::Copy { d: k, s: h, w: 64 });
            vals.push((t, k));
        }
        // the references, made now (13.5.2: of what the actual names at the call)
        let mut ref_vals: Vec<(u32, u32)> = Vec::new();
        for (i, r, how) in &passed {
            let (a, ps) = (&args[*i], ports[*i].1);
            let elem = self.ref_elem(ps).unwrap();
            // (it lives across the call, which may wait)
            let k = self.ptmp(64);
            match how {
                UnitRef::Heap => {
                    let ExprKind::Index(arr, ix) = &a.kind else { unreachable!("unit_ref_kind") };
                    self.elem_ref(arr, ix, k, sid)?;
                    if let Ok(Some(Base::Sig(home))) = self.resolve_base(arr, sid) {
                        let home = self.redir(home);
                        if !self.subr.unit_ref_vars.contains(&home) {
                            self.emit(Instr::RefHome { d: k, sig: home });
                            self.watchable(home);
                        }
                    }
                }
                UnitRef::Sig(t) => {
                    self.emit(Instr::SigRef { d: k, t: *t });
                    let (Target::Whole { sig } | Target::Part { sig, .. } | Target::DynPart { sig, .. } | Target::Elem { sig, .. } | Target::ElemK { sig, .. } | Target::ElemPart { sig, .. } | Target::ElemDynPart { sig, .. }) = *t;
                    self.watchable(sig);
                }
                UnitRef::Copy => {
                    // (an element of its own, holding the actual's value: copied in and out)
                    let one = self.const_slot(&Const::from_i64(1, 32, true));
                    self.heap_op(rt::HeapOp::New, k, NONE, one, NONE, elem);
                    let pl = self.layout(ps);
                    let v = self.value_for(a, sid, elem.w, elem.ty(), pl.as_deref())?;
                    let zero = self.const_slot(&Const::zero(32));
                    self.heap_op(rt::HeapOp::Set, NONE, k, zero, v, elem);
                }
            }
            ref_vals.push((*r, k));
        }
        for (i, a) in args.iter().enumerate() {
            let (dir, ps) = ports[i];
            if passed.iter().any(|p| p.0 == i) {
                continue;
            }
            if self.sig(ps).depth > 0 {
                if dir != Dir::Input {
                    return self.err(format!("an array output or result of '{}', called as a subroutine (recursive or nested deeply), is not supported", f.name));
                }
                continue;
            }
            if dflt.get(i) == Some(&true) && dir == Dir::Input {
                continue;
            }
            if dir == Dir::Input || dir == Dir::Inout {
                self.check_enum_arg(ps, a, sid, true)?;
                let pw = self.sig(ps).width;
                let real = self.sig_type(ps);
                let pl = self.layout(ps);
                let v = self.value_for(a, sid, pw, real, pl.as_deref())?;
                let k = self.tmp(pw);
                self.emit(Instr::Copy { d: k, s: v, w: pw });
                vals.push((ps, k));
            }
        }
        let level = self.code.pb.len();
        // recursion from another process (a fork branch inside the function) would need frames
        // shared between processes
        // (a static function's variables are shared by all processes anyway)
        if unit.is_none() && whole && self.subr.subs.iter().any(|r| r.key == key && r.level != level) {
            return self.err(format!("recursive call of '{}' from a fork branch is not supported", f.name));
        }
        let si = match self.subr.subs.iter().position(|r| r.level == level && r.key == key) {
            _ if unit.is_some() => usize::MAX,
            Some(i) => i,
            None => {
                self.subr.subs.push(SubReq { level, f, key: key.clone(), whole, calls: Vec::new(), saves: Vec::new(), entry: None, alloc: (0, 0) });
                self.subr.subs.len() - 1
            }
        };
        let save = match unit {
            Some(u) => self.emit(Instr::SaveUnit { unit: u }),
            None => self.emit(Instr::SaveFrame { ranges: Box::new([]) }),
        };
        // array inputs, copied element by element (their sources read the caller's frame)
        for (i, a) in args.iter().enumerate() {
            let ps = ports[i].1;
            if self.sig(ps).depth > 0 {
                self.array_arg(ps, fscope, a, sid, true)?;
            }
        }
        for (ps, k) in vals.into_iter().chain(ref_vals.iter().copied()) {
            self.emit(Instr::Store { t: Target::Whole { sig: ps }, s: k, mode: rt::StoreMode::Blocking });
        }
        self.default_args(args, dflt, &ports, fscope)?;
        // results: the return value, then output ports
        let mut outs: Vec<(u32, u32)> = Vec::new();
        if let Some(r) = ret {
            let i = self.sig(r);
            outs.push((r, if i.depth > 0 { 64 * rt::nw(i.width) as u32 * i.depth } else { i.width }));
        }
        for (i, a) in args.iter().enumerate() {
            let (dir, ps) = ports[i];
            if (dir == Dir::Output || dir == Dir::Inout) && !passed.iter().any(|p| p.0 == i) {
                let _ = a;
                outs.push((ps, self.sig(ps).width));
            }
        }
        let dsts: Vec<u32> = outs.iter().map(|&(_, w)| self.tmp(w)).collect();
        if let Some(u) = unit {
            self.emit(Instr::CallUnit { unit: u, dsts: dsts.clone().into_boxed_slice() });
        } else {
            let call = self.emit(Instr::CallSub { entry: 0, dsts: dsts.clone().into_boxed_slice() });
            self.subr.subs[si].saves.push(save);
            self.subr.subs[si].calls.push(call);
        }
        // the references: an element of its own back to its actual; then gone
        for (p, &(_, h)) in passed.iter().zip(&ref_vals) {
            let elem = self.ref_elem(ports[p.0].1).unwrap();
            if let UnitRef::Copy = p.2 {
                let v = self.tmp(elem.w);
                let zero = self.const_slot(&Const::zero(32));
                self.heap_op(rt::HeapOp::Get, v, h, zero, NONE, elem);
                self.store_value(&stmt::Lhs::Expr(&args[p.0], sid), v, elem.w, rt::StoreMode::Blocking)?;
            }
            self.heap_op(rt::HeapOp::Free, NONE, h, NONE, NONE, elem);
        }
        // outputs to the caller's arguments
        let mut k = if ret.is_some() { 1 } else { 0 };
        for (i, a) in args.iter().enumerate() {
            let (dir, ps) = ports[i];
            if (dir == Dir::Output || dir == Dir::Inout) && !passed.iter().any(|p| p.0 == i) {
                self.check_enum_arg(ps, a, sid, false)?;
                let w = self.sig(ps).width;
                self.store_value(&stmt::Lhs::Expr(a, sid), dsts[k], w, rt::StoreMode::Blocking)?;
                k += 1;
            }
        }
        if let Some(r) = arr_ret {
            // (into a variable of the caller's: the result variable is the callee's frame)
            let v = self.result_array_var(f, key.0)?;
            let (slot, w) = (self.sig(v).slot, outs[0].1);
            self.emit(Instr::Copy { d: slot, s: dsts[0], w });
            self.subr.last_ret = Some(v);
            let i = self.sig(r);
            return Ok((Some(slot), i.width, i.signed));
        }
        Ok(match ret {
            Some(r) => {
                let i = self.sig(r);
                (Some(dsts[0]), i.width, i.signed)
            }
            None => (None, 0, false),
        })
    }

    /// Signal `s` may be what a reference refers to: a wait on the reference
    /// (`Instr::WatchRef`) ends when it (its outermost alias) changes (`Program::watch_ctl`).
    pub(crate) fn watchable(&mut self, mut s: u32) {
        while let Some((a, _)) = self.prog.signals[s as usize].alias_of {
            s = a;
        }
        let ctl = match self.prog.watch_ctl {
            Some(c) => c,
            None => {
                let c = self.prog.ctls.len() as u32;
                self.prog.ctls.push(rt::EventCtl { proc: rt::UNIT_PROC, triggers: Vec::new(), level: true });
                self.prog.watch_ctl = Some(c);
                c
            }
        };
        let t = &mut self.prog.ctls[ctl as usize].triggers;
        if !t.iter().any(|x| x.0 == s) {
            t.push((s, rt::Edge::Any, NONE));
        }
    }

    /// The name of port variable `ps` (its last path part).
    pub(crate) fn port_name(&self, ps: u32) -> String {
        self.sig(ps).name.rsplit('.').next().unwrap_or_default().to_string()
    }

    /// The element type of the reference a shared subroutine's `ref` formal `ps` holds
    /// (`unit_ref_vars`): None unless the formal is a variable of a plain bits type.
    pub(crate) fn ref_elem(&self, ps: u32) -> Option<Elem> {
        let p = self.sig(ps);
        if p.depth > 0 || p.event || p.kind == SigKind::Wire || self.sig_type(ps) != Type::vec(p.width, p.signed) {
            return None;
        }
        if !self.layout(ps).is_none_or(|l| l.fields.is_none() && l.enum_names.is_none()) {
            return None;
        }
        Some(Elem { w: p.width, signed: p.signed, leaf: Leaf::Bits, two_state: self.sigs.two_state.contains(&ps), class: NONE, nested: NONE })
    }

    /// How actual `a` (scope `sid`) is passed to `ref` formal `ps` of a shared subroutine,
    /// which holds a reference: to an element of a queue or dynamic array, to the bits of a
    /// variable of the formal's type or a select of one, or to an element of its own that
    /// is copied in and out (any other actual; an automatic variable of a shared
    /// subroutine, whose frame a recursive call swaps).
    fn unit_ref_kind(&mut self, a: &Expr, ps: u32, sid: usize) -> R<UnitRef> {
        if self.ref_heap_ok(a, ps, sid)?.is_some() {
            return Ok(UnitRef::Heap);
        }
        let mut root = a;
        while let ExprKind::Index(b, _) | ExprKind::Range(b, ..) | ExprKind::IndexedRange(b, ..) | ExprKind::Member(b, _) = &root.kind {
            root = b;
        }
        let Ok(Some(Base::Sig(s))) = self.resolve_base(root, sid) else { return Ok(UnitRef::Copy) };
        let s = self.redir(s);
        if self.sigs.automatic.contains(&s) && self.code.pb.last().is_some_and(|p| p.unit) {
            return Ok(UnitRef::Copy);
        }
        let ok = if std::ptr::eq(root, a) {
            let (x, p) = (self.sig(s), self.sig(ps));
            let same = x.kind != SigKind::Wire && x.depth == 0 && !x.event && x.width == p.width && x.signed == p.signed;
            let plain = self.layout(s).is_none_or(|l| l.fields.is_none() && l.enum_names.is_none());
            same && plain && self.sigs.two_state.contains(&s) == self.sigs.two_state.contains(&ps) && self.sig_type(s) == self.sig_type(ps)
        } else {
            self.ref_select_ok(a, ps, sid)?
        };
        if !ok {
            return Ok(UnitRef::Copy);
        }
        let mut ts = Vec::new();
        self.targets(a, sid, &mut ts)?;
        Ok(match ts[..] {
            [(Some(t), w)] if w == self.sig(ps).width => UnitRef::Sig(t),
            _ => UnitRef::Copy,
        })
    }

    /// Compile the subroutines of recursive functions the current process calls (after its
    /// code) and complete their calls and saved frames.
    pub(crate) fn finish_subs(&mut self) -> R<()> {
        let level = self.code.pb.len();
        if !self.subr.subs.iter().any(|r| r.level == level) {
            return Ok(());
        }
        // the process's own code ends before the subroutines
        self.emit(Instr::Halt);
        while let Some(i) = self.subr.subs.iter().position(|r| r.level == level && r.entry.is_none()) {
            let (f, key) = (self.subr.subs[i].f, self.subr.subs[i].key.clone());
            let (fscope, ret, ports, this_sig) = {
                let fi = &self.subr.func_inst[&key];
                (fi.scope, fi.ret, fi.ports.clone(), fi.this)
            };
            let entry = self.here();
            self.subr.subs[i].entry = Some(entry as usize);
            let a0 = self.prog.mem.len() as u32;
            self.subr.call_depth += 1;
            self.subr.inline_stack.push((key.0, f.name.clone(), key.clone()));
            self.code.pb.last_mut().unwrap().rets.push((ret, Vec::new()));
            let bpath = format!("{}.{}", self.scopes[key.0].name, f.name);
            let reg = self.open_block(bpath);
            let whole = self.subr.subs[i].whole;
            // an automatic function's queue result starts empty on each call
            if let (true, Some(r)) = (f.automatic, ret) {
                if let Type::Dyn { .. } = self.sig_type(r) {
                    let z = self.const_slot(&Const::zero(64));
                    self.emit(Instr::Store { t: Target::Whole { sig: r }, s: z, mode: rt::StoreMode::Blocking });
                }
            }
            // a constructor: the base class's constructor and the property initializers first,
            // unless the body starts with `super.new(..)`
            if let (true, Some(t)) = (f.name == "new" && !crate::Compiler::calls_super_new(f), this_sig) {
                let ts = self.sig(t).slot;
                let c = self.classes.of_scope[&key.0];
                self.ctor_prologue(c, ts, None, fscope)?;
            }
            self.auto_inits(f, fscope, whole || f.automatic)?;
            let r = self.stmt(&f.body, fscope);
            // (on an error the compilation stops: the state is not cleaned up)
            r?;
            self.close_block(reg);
            let (_, patches) = self.code.pb.last_mut().unwrap().rets.pop().unwrap();
            self.subr.inline_stack.pop();
            self.subr.call_depth -= 1;
            let end = self.here();
            for p in patches {
                self.patch(p, end);
            }
            let mut srcs: Vec<(u32, u32)> = Vec::new();
            if let Some(r) = ret {
                let s = self.sig(r);
                srcs.push((s.slot, 2 * rt::nw(s.width) as u32 * s.depth.max(1)));
            }
            for &(dir, ps) in &ports {
                if dir == Dir::Output || dir == Dir::Inout {
                    let s = self.sig(ps);
                    srcs.push((s.slot, 2 * rt::nw(s.width) as u32));
                }
            }
            self.emit(Instr::RetSub { srcs: srcs.into_boxed_slice() });
            self.subr.subs[i].alloc = (a0, self.prog.mem.len() as u32);
        }
        // complete calls and frames: the function's variables, what its body allocated, and the
        // process's temporaries
        let hw = self.code.scratch_top;
        let reqs: Vec<usize> = (0..self.subr.subs.len()).filter(|&i| self.subr.subs[i].level == level).collect();
        for i in reqs.iter().rev() {
            let r = self.subr.subs.remove(*i);
            let fm = self.subr.func_inst[&r.key].mem;
            let mut ranges = if r.whole { vec![(fm.0, fm.1 - fm.0), (r.alloc.0, r.alloc.1 - r.alloc.0)] } else { Vec::new() };
            if hw > 0 {
                ranges.push((0, hw));
            }
            ranges.retain(|x| x.1 > 0);
            let code = &mut self.code.pb.last_mut().unwrap().code;
            for &c in &r.calls {
                if let Instr::CallSub { entry, .. } = &mut code[c] {
                    *entry = r.entry.unwrap() as u32;
                }
            }
            for &sv in &r.saves {
                code[sv] = Instr::SaveFrame { ranges: ranges.clone().into_boxed_slice() };
            }
        }
        Ok(())
    }
}

/// A statement contains a fork whose branches run on beside the code after it (`join_any`,
/// `join_none`).
fn has_open_fork(st: &Stmt) -> bool {
    match st {
        Stmt::Block { fork: Some(j), .. } if *j != Join::All => true,
        Stmt::Block { stmts, .. } => stmts.iter().any(has_open_fork),
        Stmt::If { then_s, else_s, .. } => has_open_fork(then_s) || else_s.as_deref().is_some_and(has_open_fork),
        Stmt::IfMatches { .. } | Stmt::CaseMatches { .. } => st.match_bodies().into_iter().any(has_open_fork),
        Stmt::Case { arms, default, .. } => arms.iter().any(|a| has_open_fork(&a.1)) || default.as_deref().is_some_and(has_open_fork),
        Stmt::For { init, step, body, .. } => has_open_fork(init) || has_open_fork(step) || has_open_fork(body),
        Stmt::While { body, .. }
        | Stmt::DoWhile { body, .. }
        | Stmt::Repeat { body, .. }
        | Stmt::Forever { body, .. }
        | Stmt::Foreach { body, .. }
        | Stmt::Timed { body, .. }
        | Stmt::Wait { body, .. } => has_open_fork(body),
        _ => false,
    }
}

/// A statement can suspend its process: a timing control, `wait`, `wait fork`, a fork that
/// waits for its branches, or a call (which may be of a task).
fn may_wait(st: &Stmt) -> bool {
    match st {
        Stmt::Timed { .. } | Stmt::Wait { .. } | Stmt::WaitFork { .. } | Stmt::TaskCall { .. } | Stmt::MethodCall { .. } | Stmt::StaticCall { .. } => true,
        Stmt::Assign { timing: Some(_), .. } => true,
        Stmt::Block { fork: Some(j), .. } if *j != Join::None => true,
        Stmt::Block { stmts, .. } => stmts.iter().any(may_wait),
        Stmt::If { then_s, else_s, .. } => may_wait(then_s) || else_s.as_deref().is_some_and(may_wait),
        Stmt::IfMatches { .. } | Stmt::CaseMatches { .. } => st.match_bodies().into_iter().any(may_wait),
        Stmt::Case { arms, default, .. } => arms.iter().any(|a| may_wait(&a.1)) || default.as_deref().is_some_and(may_wait),
        Stmt::For { init, step, body, .. } => may_wait(init) || may_wait(step) || may_wait(body),
        Stmt::While { body, .. } | Stmt::DoWhile { body, .. } | Stmt::Repeat { body, .. } | Stmt::Forever { body, .. } | Stmt::Foreach { body, .. } => may_wait(body),
        _ => false,
    }
}

/// How an actual is passed to a `ref` formal of a shared subroutine (`unit_ref_kind`).
enum UnitRef {
    /// a reference to an element of a queue or dynamic array variable (`HeapOp::Ref`)
    Heap,
    /// a reference to the bits of this target (`Instr::SigRef`)
    Sig(Target),
    /// an element of its own, copied in and out
    Copy,
}

/// What a `ref` formal of an inlined call names (`ref_bindings`).
enum RefBind {
    /// a whole variable
    Var(u32),
    /// a select of a variable, the actual (`ref_select`)
    Sel,
    /// an element of a queue or dynamic array variable of this kind and element type
    Heap(DynKind, Elem),
}
