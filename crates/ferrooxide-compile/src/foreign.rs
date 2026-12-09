//! Calls of imported DPI-C subroutines (IEEE 1800-2017 35.5, annex H): `Stmt::Foreign`,
//! the body of an import, becomes one `SysTask::Dpi` over the formals' variables (the call
//! copies the actual arguments in and out of them as for any subroutine).

use crate::types::{DynKind, Type};
use crate::*;
use ferrooxide_front::ast::{ForeignImport, ForeignPort, RealKw};
use rt::dpi::{CType, DpiArg, DpiCall, DpiExport};

impl<'a> Compiler<'a> {
    /// The body of an imported subroutine (in its scope `sid`): the call of its C function,
    /// or, without one in the loaded libraries, a fatal error when it runs.
    pub(crate) fn foreign_call(&mut self, f: &ForeignImport, sid: usize) -> R<()> {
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
        if floats > rt::dpi::FLOAT_REGS || args.len() - floats > rt::dpi::INT_REGS {
            return self.err(format!(
                "imported {what} '{}' has more arguments than are supported ({} integer or pointer, {} real)",
                f.c_name,
                rt::dpi::INT_REGS,
                rt::dpi::FLOAT_REGS
            ));
        }
        match rt::dpi::lookup(&f.c_name) {
            Some(addr) => {
                // (the context: the instance the import is declared in, 35.5.3)
                let decl = self.scopes[sid].parent.unwrap_or(sid);
                let scope = rt::dpi::scope_id(&self.scopes[decl].name);
                self.emit(Instr::Sys(Box::new(rt::SysTask::Dpi(DpiCall { name: f.c_name.clone(), addr, args, ret, scope }))));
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
        // an open array (35.5.6.1): a dynamic array variable, C gets a handle
        let open = match self.sig_type(s) {
            Type::Dyn { kind: DynKind::Darray, elem } if elem.nested == NONE && elem.class == NONE => {
                info.width = elem.w;
                true
            }
            Type::Dyn { .. } => {
                return self.err(format!("an open array argument of an imported subroutine ('{}') has one unpacked dimension of a packed, real, string or chandle type here", p.name));
            }
            _ => false,
        };
        // a fixed-size unpacked array: a C array of its elements, the left index first
        // (H.7.5, H.11)
        let (elems, order) = if info.depth > 0 {
            if info.sparse {
                return self.err(format!("argument '{}' of an imported subroutine is too large", p.name));
            }
            let ident: Expr = ExprKind::Ident(p.name.clone()).into();
            let Some((_, _, dims)) = self.array_dims(&ident, sid)? else {
                return self.err(format!("an unpacked array argument of an imported subroutine ('{}') is not supported", p.name));
            };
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
        // (packed vectors and arrays always go by pointer, H.7.5, H.7.6)
        Ok(DpiArg { slot: info.slot, w: info.width, signed: info.signed, ty, out, inp, elems, order, open })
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
            if e.is_task {
                return self.err(format!("exporting task '{}' to foreign code is not supported", e.name));
            }
            let key = (sid, if f.automatic { format!("{}#unit", f.name) } else { f.name.clone() });
            let unit = match self.subr.units.get(&key).copied() {
                Some(u) => Some(u),
                None if self.unit_ok(f, sid) => self.compile_unit(f, &key)?,
                None => None,
            };
            let Some(unit) = unit else {
                return self.err(format!("exported function '{}' cannot be called from foreign code: it has unpacked array outputs or results", e.name));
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
                    formals.push(ForeignPort { name: n.name.clone(), dir, ty: d.ty.clone(), unpacked: !n.dims.is_empty() || n.heap.is_some() });
                }
            }
            let mut args = Vec::new();
            for (p, &(_, s)) in formals.iter().zip(&ports) {
                if p.unpacked {
                    return self.err(format!("argument '{}' of exported function '{}': unpacked arrays are not supported", p.name, e.name));
                }
                args.push(self.dpi_arg_of(s, p, fscope)?);
            }
            let ret = match (ret, &f.ret) {
                (Some(r), Some(ty)) => {
                    let p = ForeignPort { name: f.name.clone(), dir: Dir::Output, ty: Rc::new(ty.clone()), unpacked: false };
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
                let n = 2 * rt::nw(a.w);
                self.prog.mem.extend(std::iter::repeat_n(0, n));
            }
            let floats = args.iter().filter(|a| matches!(a.ty, CType::Real | CType::ShortReal) && !a.out).count();
            if floats > rt::dpi::FLOAT_REGS || args.len() - floats > rt::dpi::INT_REGS {
                return self.err(format!("exported function '{}' has more arguments than are supported", e.name));
            }
            let scope = rt::dpi::scope_id(&self.scopes[sid].name);
            self.prog.dpi_exports.push(DpiExport { c_name: e.c_name.clone(), scope, unit, args, ret, dsts });
        }
        Ok(())
    }
}
