//! Calls of imported DPI-C subroutines (IEEE 1800-2017 35.5, annex H): `Stmt::Foreign`,
//! the body of an import, becomes one `SysTask::Dpi` over the formals' variables (the call
//! copies the actual arguments in and out of them as for any subroutine).

use crate::types::{DynKind, Type};
use crate::*;
use ferrooxide_front::ast::{ForeignImport, ForeignPort, RealKw};
use rt::dpi::{CType, DpiArg, DpiCall, DpiExport, DpiMember};

impl<'a> Compiler<'a> {
    /// A call of system task or function `name` that foreign code registered
    /// (`vpi_register_systf`; IEEE 1800-2017 38.37): its result goes to a new slot (`ret`:
    /// called as a function). Signals named whole are passed as themselves (the routine
    /// may write them), other arguments as their values.
    pub(crate) fn vpi_systf_call(&mut self, name: &str, info: rt::vpi::SystfInfo, args: &[Option<Expr>], ret: bool, sid: usize) -> R<Option<rt::vpi::VpiRet>> {
        use rt::vpi::VpiArg;
        let mut v = Vec::new();
        for a in args {
            let sym = match a.as_ref().map(|e| &e.kind) {
                Some(ExprKind::Ident(n)) => self.lookup(n, sid),
                Some(ExprKind::Hier(p)) => self.lookup_hier(p, sid),
                _ => None,
            };
            v.push(match (a, sym) {
                (None, _) => VpiArg::Empty,
                (Some(Expr { kind: ExprKind::Str(t), .. }), _) => VpiArg::Lit(t.clone()),
                (_, Some(Sym::Sig(s))) if !self.sigs.automatic.contains(&s) && !matches!(self.sig_type(s), Type::Dyn { .. } | Type::Class(_)) => VpiArg::Sig(s),
                (Some(e), _) if self.type_of(e, sid)?.is_str() => VpiArg::SVar { s: self.str_expr(e, sid)? },
                (Some(e), _) if self.type_of(e, sid)?.is_real() => VpiArg::Real { s: self.rexpr(e, sid)? },
                (Some(e), _) => {
                    let (s, w, signed) = self.self_expr(e, sid)?;
                    VpiArg::Val { s, w, signed }
                }
            });
        }
        let r = match (ret, info.func) {
            (true, Some((width, signed, real))) => {
                Some(rt::vpi::VpiRet { slot: self.tmp(if real { 64 } else { width }), width, signed, real })
            }
            (true, None) => return self.err(format!("system task {name} called as a function")),
            (false, _) => None,
        };
        let call = rt::vpi::VpiCall { key: info.key, site: rt::vpi::next_site(), name: name.to_string(), args: v, ret: r, scope: self.scopes[sid].name.clone(), loc: self.loc() };
        self.emit(Instr::Sys(Box::new(rt::SysTask::Vpi(call))));
        Ok(r)
    }

    /// The body of an imported subroutine (in its scope `sid`): the call of its C function,
    /// or, without one in the loaded libraries, a fatal error when it runs.
    pub(crate) fn foreign_call(&mut self, f: &ForeignImport, sid: usize) -> R<()> {
        // (the call's place: where the subroutine is inlined)
        let caller = f.context.then(|| {
            let at = self.loc();
            let (file, line) = at.rsplit_once(':').map_or((at.as_str(), 0), |(f, l)| (f, l.parse().unwrap_or(0)));
            (std::sync::Arc::new(std::ffi::CString::new(file).unwrap_or_default()), line)
        });
        // (at the call: what an open array of several dimensions is given, `open_bindings`)
        for p in f.ports.iter().filter(|p| p.open > 1) {
            if let Some(Sym::Sig(s)) = self.lookup(&p.name, sid) {
                if matches!(self.sig_type(s), Type::Dyn { .. }) {
                    return self.err(format!(
                        "open array argument '{}' of imported subroutine '{}' has {} unpacked dimensions: it takes a fixed-size unpacked array variable of as many, with elements of its width",
                        p.name, f.c_name, p.open
                    ));
                }
            }
        }
        self.line = f.line;
        let what = if f.is_task { "task" } else { "function" };
        let mut args = Vec::new();
        for p in &f.ports {
            args.push(self.dpi_arg(p, sid)?);
        }
        let ret = match &f.ret {
            Some(p) => {
                let r = self.dpi_arg(p, sid)?;
                // (35.5.5: small values only)
                if matches!(r.ty, CType::BitVec | CType::LogicVec) {
                    return self.err(format!(
                        "the result of imported function '{}' must be void, byte, shortint, int, longint, real, shortreal, chandle, string or a scalar bit or logic",
                        p.name
                    ));
                }
                Some(r)
            }
            None => None,
        };
        let floats = args.iter().filter(|a| matches!(a.ty, CType::Real | CType::ShortReal) && !a.out && a.elems == 0 && !a.open).count();
        if !rt::dpi::ANY_ARGS && (floats > rt::dpi::FLOAT_REGS || args.len() - floats > rt::dpi::INT_REGS) {
            return self.err(format!(
                "imported {what} '{}' has more arguments than are supported ({} integer or pointer, {} real)",
                f.c_name,
                rt::dpi::INT_REGS,
                rt::dpi::FLOAT_REGS
            ));
        }
        self.same_c_signature(&f.c_name, f.is_task, &args, ret.as_ref())?;
        match rt::dpi::lookup(&f.c_name) {
            Some(addr) => {
                // (the context: the instance the import is declared in, 35.5.3)
                let decl = self.scopes[sid].parent.unwrap_or(sid);
                let scope = rt::dpi::scope_id(&self.scopes[decl].name);
                self.emit(Instr::Sys(Box::new(rt::SysTask::Dpi(DpiCall { name: f.c_name.clone(), addr, args, ret, scope, is_task: f.is_task, caller, tramp: Default::default() }))));
                Ok(())
            }
            None => {
                let why = if rt::dpi::any_loaded() { "it is not in the loaded foreign code" } else { "no foreign code is loaded" };
                let msg = format!("DPI-C {what} {} has no implementation: {why}", f.c_name);
                self.sys_task("$fatal", &[Some(ExprKind::Str(msg).into())], sid)
            }
        }
    }

    /// Formal `p` of an import (or its result), declared in scope `sid`, as C sees it
    /// (IEEE 1800-2017 H.7.4).
    fn dpi_arg(&mut self, p: &ForeignPort, sid: usize) -> R<DpiArg> {
        let Some(Sym::Sig(s)) = self.lookup(&p.name, sid) else {
            return self.err(format!("argument '{}' of an imported subroutine is not a variable", p.name));
        };
        self.dpi_arg_of(s, p, sid)
    }

    /// Formal `p` (variable `s`, in scope `sid`) as C sees it.
    fn dpi_arg_of(&mut self, s: u32, p: &ForeignPort, sid: usize) -> R<DpiArg> {
        let mut info = self.sig(s).clone();
        // an open array (35.5.6.1): C gets a handle; the formal is a dynamic array the
        // actual was copied into, or names the actual, a fixed-size array (`open_bindings`)
        let open = match self.sig_type(s) {
            Type::Dyn { kind: DynKind::Darray, elem } if elem.nested == NONE && elem.class == NONE && p.open <= 1 => {
                info.width = elem.w;
                info.signed = elem.signed;
                true
            }
            Type::Dyn { .. } => {
                return self.err(format!(
                    "an open array argument of an imported subroutine ('{}') is given a dynamic array here; it takes one with one unpacked dimension of a packed, real, string or chandle type, or a fixed-size array of as many dimensions as it has",
                    p.name
                ));
            }
            _ => p.open > 0,
        };
        // a fixed-size unpacked array: a C array of its elements, the left index first
        // (H.7.5, H.11)
        let mut bounds = Vec::new();
        let (elems, order) = if info.depth > 0 {
            if info.sparse {
                return self.err(format!("argument '{}' of an imported subroutine is too large", p.name));
            }
            let ident: Expr = ExprKind::Ident(p.name.clone()).into();
            let Some((_, _, dims)) = self.array_dims(&ident, sid)? else {
                return self.err(format!("an unpacked array argument of an imported subroutine ('{}') is not supported", p.name));
            };
            if open && dims.len() as u32 != p.open {
                return self.err(format!("open array argument '{}' of an imported subroutine has {} unpacked dimensions; it is given {}", p.name, p.open, dims.len()));
            }
            if open && dims.len() as u32 > rt::dpi::MAX_OPEN_DIMS {
                return self.err(format!("open array argument '{}' of an imported subroutine has more than {} unpacked dimensions", p.name, rt::dpi::MAX_OPEN_DIMS));
            }
            bounds = dims
                .iter()
                .map(|&(lo, n, desc)| {
                    let hi = (lo + n as i64 - 1) as i32;
                    if desc {
                        (hi, lo as i32)
                    } else {
                        (lo as i32, hi)
                    }
                })
                .collect();
            let mut order = vec![0u32];
            for &(_, n, desc) in &dims {
                order = order.into_iter().flat_map(|x| (0..n).map(move |k| x * n + if desc { n - 1 - k } else { k })).collect();
            }
            if order.iter().enumerate().all(|(k, &e)| k as u32 == e) {
                order.clear();
            }
            (info.depth, order)
        } else {
            (0, Vec::new())
        };
        let (mut members, mut struct_size) = (Vec::new(), 0);
        let ty = match &p.ty.kind {
            TypeKind::Chandle => CType::Chandle,
            TypeKind::Real(RealKw::Shortreal) => CType::ShortReal,
            _ => {
                let r = self.expr_dt(&p.ty, sid)?;
                let pk = &r.packed;
                if (elems == 0 && !r.unpacked.is_empty()) || (!open && !r.heap.is_empty()) {
                    return self.err(format!("an unpacked or dynamic argument of an imported subroutine ('{}') is not supported", p.name));
                }
                match r.ty {
                    // an unpacked struct: a C struct of its members (annex H), by pointer
                    Type::Vec { .. } if pk.fields.as_ref().is_some_and(|f| !f.packed) && pk.dims.is_empty() => {
                        let mut m = Vec::new();
                        let (size, _) = self.dpi_struct(pk, 0, 0, &mut m, &p.name)?;
                        members = m;
                        struct_size = size;
                        CType::Struct
                    }
                    Type::Real if pk.short_real => CType::ShortReal,
                    Type::Real => CType::Real,
                    Type::Str => CType::Str,
                    Type::Vec { w, .. } if pk.int_kind && pk.two_state && pk.dims.len() == 1 => match w {
                        8 => CType::Byte,
                        16 => CType::Short,
                        32 => CType::Int,
                        _ => CType::Long,
                    },
                    Type::Vec { w: 1, .. } if pk.dims.is_empty() => {
                        if pk.two_state {
                            CType::Bit
                        } else {
                            CType::Logic
                        }
                    }
                    Type::Vec { .. } if pk.two_state => CType::BitVec,
                    Type::Vec { .. } => CType::LogicVec,
                    _ => return self.err(format!("an argument of this type in an imported subroutine ('{}') is not supported", p.name)),
                }
            }
        };
        let (inp, out) = match p.dir {
            Dir::Input => (true, false),
            Dir::Output => (false, true),
            _ => (true, true),
        };
        // (a struct: a pointer to one, as to an array of one element)
        let elems = if ty == CType::Struct && elems == 0 && !open { 1 } else { elems };
        // (packed vectors, structs and arrays always go by pointer, H.7.5, H.7.6)
        Ok(DpiArg { slot: info.slot, w: info.width, signed: info.signed, ty, out, inp, elems, order, open, dims: bounds, members, size: struct_size })
    }

    /// The members of unpacked struct `t` (its value at bit `bit`) as C lays them out from
    /// byte `byte` (natural alignment), into `out`: (the struct's size, its alignment).
    /// `name`: the argument's, for errors.
    fn dpi_struct(&mut self, t: &crate::types::Packed, bit: u32, byte: u32, out: &mut Vec<DpiMember>, name: &str) -> R<(u32, u32)> {
        use crate::types::Leaf;
        let f = t.fields.clone().unwrap();
        if f.union {
            return self.err(format!("argument '{name}' of an imported subroutine: an unpacked union is not supported"));
        }
        // (the last member in the lowest bits)
        let mut offs = vec![0u32; f.fields.len()];
        let mut o = bit;
        for (k, (_, ft)) in f.fields.iter().enumerate().rev() {
            offs[k] = o;
            o += ft.width() as u32;
        }
        let (mut at, mut align) = (byte, 1u32);
        for (k, (mname, ft)) in f.fields.iter().enumerate() {
            let w = ft.width() as u32;
            let bad = |c: &mut Self, why: &str| c.err(format!("argument '{name}' of a DPI-C subroutine: member '{mname}' {why} is not supported"));
            if ft.class.is_some() || ft.dyn_arr.is_some() {
                return bad(self, "of a class or dynamic array type");
            }
            if let Some(nf) = ft.fields.as_ref().filter(|x| !x.packed) {
                if !ft.dims.is_empty() || nf.union {
                    return bad(self, "(an array of structs or a union)");
                }
                let mut sub = Vec::new();
                let (_, a) = self.dpi_struct(ft, offs[k], 0, &mut sub, name)?;
                let start = at.next_multiple_of(a);
                let (size, a) = self.dpi_struct(ft, offs[k], start, out, name)?;
                at = start + size;
                align = align.max(a);
                continue;
            }
            // an unpacked array member: its elements, the left index first (in the highest
            // bits)
            let (et, n) = match &ft.unpacked_elem {
                Some(e) => {
                    if e.fields.as_ref().is_some_and(|x| !x.packed) {
                        return bad(self, "(an array of unpacked structs)");
                    }
                    // (a scalar element got a [0:0] dimension in the array)
                    let inner = if e.fields.is_none() && e.dims.is_empty() { 1 } else { e.dims.len() };
                    let n: i64 = ft.dims[..ft.dims.len() - inner].iter().map(|&(l, r)| (l - r).abs() + 1).product();
                    (&**e, n as u32)
                }
                None => (ft, 1),
            };
            let ew = w / n;
            let ty = match et.leaf {
                Leaf::Real if et.short_real => CType::ShortReal,
                Leaf::Real => CType::Real,
                Leaf::Str => CType::Str,
                Leaf::Bits if et.fields.is_some() => {
                    if et.two_state {
                        CType::BitVec
                    } else {
                        CType::LogicVec
                    }
                }
                Leaf::Bits if et.int_kind && et.two_state && et.dims.len() == 1 => match ew {
                    8 => CType::Byte,
                    16 => CType::Short,
                    32 => CType::Int,
                    _ => CType::Long,
                },
                Leaf::Bits if ew == 1 && et.dims.is_empty() => {
                    if et.two_state {
                        CType::Bit
                    } else {
                        CType::Logic
                    }
                }
                // (a packed array: one vector, H.7.6)
                Leaf::Bits if et.two_state => CType::BitVec,
                Leaf::Bits => CType::LogicVec,
            };
            let a = match ty {
                CType::BitVec | CType::LogicVec => 4,
                _ => ty.size(ew) as u32,
            };
            let mut start = at.next_multiple_of(a);
            for e in 0..n {
                out.push(DpiMember { ty, w: ew, bit: offs[k] + (n - 1 - e) * ew, byte: start });
                start += ty.size(ew) as u32;
            }
            at = start;
            align = align.max(a);
        }
        Ok(((at - byte).next_multiple_of(align), align))
    }

    /// Every import and export of C name `name` has this signature as C sees it (IEEE
    /// 1800-2017 35.5.4): task or function, and the C type, width, direction and array shape
    /// of the result and each argument.
    fn same_c_signature(&mut self, name: &str, is_task: bool, args: &[DpiArg], ret: Option<&DpiArg>) -> R<()> {
        let one = |a: &DpiArg| format!("{:?}/{}/{}{}/{}/{}/{}/{}", a.ty, a.w, a.inp as u8, a.out as u8, a.signed as u8, if a.open { 0 } else { a.elems }, a.open as u8, a.size);
        let sig = format!("{}({}) -> {}", if is_task { "task" } else { "function" }, args.iter().map(one).collect::<Vec<_>>().join(", "), ret.map_or("void".into(), one));
        let here = self.loc();
        match self.subr.dpi_sigs.get(name) {
            Some((s, at)) if *s != sig => {
                let at = at.clone();
                self.err(format!("DPI-C name '{name}' is declared with another signature at {at} (IEEE 1800-2017 35.5.4)"))
            }
            Some(_) => Ok(()),
            None => {
                self.subr.dpi_sigs.insert(name.to_string(), (sig, here));
                Ok(())
            }
        }
    }

    /// The subroutines exported to foreign code (35.7): each a shared subroutine C calls
    /// through `rt::dpi` (`Program::dpi_exports`), one per instance of its scope.
    pub(crate) fn dpi_exports(&mut self) -> R<()> {
        let list = std::mem::take(&mut self.subr.dpi_exports);
        for (sid, e) in list {
            self.file = self.scopes[sid].file.clone();
            self.line = e.line;
            let what = if e.is_task { "task" } else { "function" };
            let Some(f) = self.scopes[sid].funcs.get(&e.name).copied() else {
                return self.err(format!("exported {what} '{}' is not declared in this scope", e.name));
            };
            if f.is_task != e.is_task {
                return self.err(format!("'{}' is exported as a {what} but is not one", e.name));
            }
            // (without foreign code nothing calls it)
            if !rt::dpi::any_loaded() {
                continue;
            }

            let key = (sid, if f.automatic { format!("{}#unit", f.name) } else { f.name.clone() });
            let unit = match self.subr.units.get(&key).copied() {
                Some(u) => Some(u),
                None if self.unit_ok(f, sid) => {
                    self.subr.unit_array_outs = Some(key.clone());
                    let u = self.compile_unit(f, &key);
                    self.subr.unit_array_outs = None;
                    u?
                }
                None => None,
            };
            let Some(unit) = unit else {
                return self.err(format!("exported {what} '{}' cannot be called from foreign code: its result is an unpacked array", e.name));
            };
            self.file = self.scopes[sid].file.clone();
            self.line = e.line;
            let (fscope, ret, ports) = {
                let fi = &self.subr.func_inst[&key];
                (fi.scope, fi.ret, fi.ports.clone())
            };
            let mut formals = Vec::new();
            for d in f.decls.iter() {
                let Some(dir) = d.dir else { continue };
                for n in &d.names {
                    formals.push(ForeignPort { name: n.name.clone(), dir, ty: d.ty.clone(), unpacked: !n.dims.is_empty() || n.heap.is_some(), open: 0 });
                }
            }
            let mut args = Vec::new();
            for (p, &(_, s)) in formals.iter().zip(&ports) {
                if matches!(self.sig_type(s), Type::Dyn { .. }) {
                    return self.err(format!("argument '{}' of exported {what} '{}': open arrays are not supported", p.name, e.name));
                }
                args.push(self.dpi_arg_of(s, p, fscope)?);
            }
            let ret = match (ret, &f.ret) {
                (Some(r), Some(ty)) => {
                    let p = ForeignPort { name: f.name.clone(), dir: Dir::Output, ty: Rc::new(ty.clone()), unpacked: false, open: 0 };
                    let a = self.dpi_arg_of(r, &p, fscope)?;
                    if matches!(a.ty, CType::BitVec | CType::LogicVec) {
                        return self.err(format!("the result of exported function '{}' must be void, byte, shortint, int, longint, real, shortreal, chandle, string or a scalar bit or logic", e.name));
                    }
                    Some(a)
                }
                (Some(_), None) => return self.err(format!("exported function '{}' needs a result type", e.name)),
                _ => None,
            };
            // (where the call's results go: the result, then outputs and inouts)
            let mut dsts = Vec::new();
            for a in ret.iter().chain(args.iter().filter(|a| a.out)) {
                dsts.push(self.prog.mem.len() as u32);
                let n = 2 * rt::nw(a.w) * a.elems.max(1) as usize;
                self.prog.mem.extend(std::iter::repeat_n(0, n));
            }
            let floats = args.iter().filter(|a| matches!(a.ty, CType::Real | CType::ShortReal) && !a.out).count();
            if floats > rt::dpi::FLOAT_REGS || args.len() - floats > rt::dpi::INT_REGS {
                return self.err(format!("exported function '{}' has more arguments than are supported", e.name));
            }
            self.same_c_signature(&e.c_name, e.is_task, &args, ret.as_ref())?;
            let scope = rt::dpi::scope_id(&self.scopes[sid].name);
            self.prog.dpi_exports.push(DpiExport { c_name: e.c_name.clone(), scope, unit, args, ret, dsts, is_task: e.is_task });
        }
        Ok(())
    }
}
