//! Calls of imported DPI-C subroutines (IEEE 1800-2017 35.5, annex H): the arguments from
//! the formals' variables into C's types, the call, the outputs and result back.

use super::*;
use crate::dpi::{self, CType, DpiArg, DpiCall, SvLogicVecVal};
use std::cell::Cell;
use std::ffi::{c_int, CString};

thread_local! {
    /// The simulator and process making the foreign call that runs (null: none): where a
    /// call of an exported function goes.
    static ACTIVE: Cell<(*mut Sim, u32)> = const { Cell::new((std::ptr::null_mut(), 0)) };
}

/// The entry of every exported function (the shim `dpi::export_shim` defines them): export
/// `id`'s arguments, `dpi::INT_REGS` integer-class ones in `a`, `dpi::FLOAT_REGS`
/// floating-point ones in `d`; its result's bits.
///
/// # Safety
/// `a` and `d` must hold that many values, the pointers among them valid as the export's
/// C prototype says (IEEE 1800-2017 H.7).
#[no_mangle]
pub unsafe extern "C" fn fx_dpi_export(id: c_int, a: *const u64, d: *const f64) -> u64 {
    let (sim, p) = ACTIVE.with(|x| x.get());
    let name = dpi::export_name(id as usize).unwrap_or_default();
    if sim.is_null() {
        eprintln!("ferrooxide: exported function {name} was called outside a call of an imported subroutine");
        return 0;
    }
    // SAFETY: the simulator making the foreign call (`dpi_call`), which touches nothing of
    // its own until the call returns; the arrays as the caller says
    let (sim, ints, floats) = unsafe { (&mut *sim, std::slice::from_raw_parts(a, dpi::INT_REGS), std::slice::from_raw_parts(d, dpi::FLOAT_REGS)) };
    sim.export_call(p, &name, ints, floats)
}

/// Bits `off .. off+w` of the plane `src` into `dst` (from its bit 0, `nw(w)` words).
fn plane_get(src: &[u64], off: u32, w: u32, dst: &mut [u64]) {
    let (q, r) = ((off / 64) as usize, off % 64);
    for (k, d) in dst.iter_mut().enumerate() {
        let lo = src.get(q + k).copied().unwrap_or(0) >> r;
        let hi = if r == 0 { 0 } else { src.get(q + k + 1).copied().unwrap_or(0) << (64 - r) };
        *d = lo | hi;
    }
    let n = dst.len();
    if n > 0 {
        dst[n - 1] &= ops::mask(w - 64 * (n as u32 - 1));
    }
}

/// Set bits `off .. off+w` of the plane `dst` from `src` (from its bit 0).
fn plane_put(dst: &mut [u64], off: u32, w: u32, src: &[u64]) {
    for i in 0..w {
        let b = (src[(i / 64) as usize] >> (i % 64)) & 1;
        let at = off + i;
        let word = &mut dst[(at / 64) as usize];
        *word = (*word & !(1 << (at % 64))) | (b << (at % 64));
    }
}

/// The storage behind one argument while the call runs.
enum Held {
    /// nothing (passed by value)
    None,
    /// an output or inout of a small type: the C value (8 bytes, little-endian)
    Word(Box<u64>),
    /// a 2-state vector
    Bits(Vec<u32>),
    /// a 4-state vector
    Logic(Vec<SvLogicVecVal>),
    /// a string: the `const char*` C writes back for an output or inout
    Str(Box<*const std::ffi::c_char>),
    /// an unpacked array: its C elements (8-byte aligned)
    Array(Vec<u64>),
    /// an open array: its C elements and the handle C gets
    Open(Vec<u64>, Box<dpi::OpenArray>),
}

impl Sim {
    /// The integer value of the `w`-bit 2-state variable at `slot`, extended per `signed`.
    fn dpi_int(&self, a: &DpiArg) -> u64 {
        let v = self.mem[a.slot as usize];
        if a.signed && a.w < 64 && (v >> (a.w - 1)) & 1 == 1 {
            v | !ops::mask(a.w)
        } else {
            v & ops::mask(a.w)
        }
    }

    /// Write the integer `v` (C's bits) to the variable of `a`, 2-state.
    fn dpi_put(&mut self, a: &DpiArg, v: u64) {
        let n = nw(a.w);
        let s = a.slot as usize;
        for k in 0..n {
            self.mem[s + k] = if k == 0 { v & ops::mask(a.w) } else { 0 };
            self.mem[s + n + k] = 0;
        }
    }

    /// The C value of a by-value argument (an integer-class one's bits, or a float's).
    fn dpi_scalar(&self, a: &DpiArg) -> u64 {
        let s = a.slot as usize;
        match a.ty {
            CType::Real => self.mem[s],
            CType::ShortReal => (f64::from_bits(self.mem[s]) as f32).to_bits() as u64,
            // (svLogic: 0, 1, 2 = z, 3 = x: the value bit and the unknown bit above it)
            CType::Logic => (self.mem[s] & 1) | ((self.mem[s + 1] & 1) << 1),
            CType::Bit => self.mem[s] & 1,
            _ => self.dpi_int(a),
        }
    }

    /// Write C value `v` (as `dpi_scalar` gives it) to the variable of `a`.
    fn dpi_set_scalar(&mut self, a: &DpiArg, v: u64) {
        let s = a.slot as usize;
        match a.ty {
            CType::Real => {
                self.mem[s] = v;
                self.mem[s + 1] = 0;
            }
            CType::ShortReal => {
                self.mem[s] = (f32::from_bits(v as u32) as f64).to_bits();
                self.mem[s + 1] = 0;
            }
            CType::Logic => {
                self.mem[s] = v & 1;
                self.mem[s + 1] = (v >> 1) & 1;
            }
            _ => self.dpi_put(a, v),
        }
    }

    /// The vector at `a` as 32-bit chunks of its value plane (`unknown`: of its unknown plane).
    fn dpi_chunks(&self, a: &DpiArg, unknown: bool) -> Vec<u32> {
        let n = nw(a.w);
        let base = a.slot as usize + if unknown { n } else { 0 };
        (0..a.w.div_ceil(32) as usize).map(|k| (self.mem[base + k / 2] >> (32 * (k % 2))) as u32).collect()
    }

    /// Write 32-bit chunks to the value (`unknown`: the unknown) plane of the vector at `a`,
    /// the bits above its width cleared.
    fn dpi_set_chunks(&mut self, a: &DpiArg, c: &[u32], unknown: bool) {
        let n = nw(a.w);
        let base = a.slot as usize + if unknown { n } else { 0 };
        for k in 0..n {
            let lo = c.get(2 * k).copied().unwrap_or(0) as u64;
            let hi = c.get(2 * k + 1).copied().unwrap_or(0) as u64;
            let m = if k == n - 1 { ops::mask(a.w - 64 * k as u32) } else { !0 };
            self.mem[base + k] = (lo | hi << 32) & m;
        }
    }

    /// The stored element at C index `k` of array argument `a`.
    fn dpi_elem(a: &DpiArg, k: usize) -> usize {
        a.order.get(k).map_or(k, |&e| e as usize)
    }

    /// An element of type `a.ty` (`a.w` bits) with words `v` (value words, then unknown
    /// words) in C's layout into `dst` (`texts`: keeps the text of strings alive).
    fn dpi_encode(&mut self, a: &DpiArg, v: &[u64], dst: &mut [u8], texts: &mut Vec<CString>) {
        let n = nw(a.w);
        if a.ty == CType::Struct {
            for m in &a.members {
                let mw = nw(m.w);
                let mut x = vec![0u64; 2 * mw];
                plane_get(&v[..n], m.bit, m.w, &mut x[..mw]);
                plane_get(&v[n..], m.bit, m.w, &mut x[mw..]);
                let at = m.byte as usize;
                self.dpi_encode(&DpiArg::leaf(m.ty, m.w), &x, &mut dst[at..at + m.ty.size(m.w)], texts);
            }
            return;
        }
        let chunk = |plane: &[u64], k: usize| (plane[k / 2] >> (32 * (k % 2))) as u32;
        match a.ty {
            CType::BitVec => {
                for k in 0..dst.len() / 4 {
                    dst[4 * k..4 * k + 4].copy_from_slice(&chunk(&v[..n], k).to_le_bytes());
                }
            }
            CType::LogicVec => {
                for k in 0..dst.len() / 8 {
                    dst[8 * k..8 * k + 4].copy_from_slice(&chunk(&v[..n], k).to_le_bytes());
                    dst[8 * k + 4..8 * k + 8].copy_from_slice(&chunk(&v[n..], k).to_le_bytes());
                }
            }
            CType::Str => {
                let text = self.str_text(v[0], v[1]);
                let end = text.iter().position(|&b| b == 0).unwrap_or(text.len());
                let s = CString::new(&text[..end]).unwrap_or_default();
                dst.copy_from_slice(&(s.as_ptr() as u64).to_le_bytes());
                texts.push(s);
            }
            _ => {
                let x = match a.ty {
                    CType::ShortReal => (f64::from_bits(v[0]) as f32).to_bits() as u64,
                    CType::Logic => (v[0] & 1) | ((v[n] & 1) << 1),
                    CType::Bit => v[0] & 1,
                    _ => v[0],
                };
                let k = dst.len();
                dst.copy_from_slice(&x.to_le_bytes()[..k]);
            }
        }
    }

    /// An element of type `a.ty` back from C's layout in `src` into words `v`.
    fn dpi_decode(&mut self, a: &DpiArg, src: &[u8], v: &mut [u64]) {
        let n = nw(a.w);
        if a.ty == CType::Struct {
            v.fill(0);
            for m in &a.members {
                let mw = nw(m.w);
                let mut x = vec![0u64; 2 * mw];
                let at = m.byte as usize;
                self.dpi_decode(&DpiArg::leaf(m.ty, m.w), &src[at..at + m.ty.size(m.w)], &mut x);
                let (lo, hi) = v.split_at_mut(n);
                plane_put(lo, m.bit, m.w, &x[..mw]);
                plane_put(hi, m.bit, m.w, &x[mw..]);
            }
            return;
        }
        v.fill(0);
        let top = ops::mask(a.w - 64 * (n as u32 - 1));
        match a.ty {
            CType::BitVec | CType::LogicVec => {
                let step = if a.ty == CType::BitVec { 4 } else { 8 };
                for (k, c) in src.chunks(step).enumerate() {
                    let val = u32::from_le_bytes(c[..4].try_into().unwrap()) as u64;
                    v[k / 2] |= val << (32 * (k % 2));
                    if step == 8 {
                        let unk = u32::from_le_bytes(c[4..].try_into().unwrap()) as u64;
                        v[n + k / 2] |= unk << (32 * (k % 2));
                    }
                }
                v[n - 1] &= top;
                v[2 * n - 1] &= top;
            }
            CType::Str => {
                let p = u64::from_le_bytes(src.try_into().unwrap()) as *const std::ffi::c_char;
                let text = if p.is_null() {
                    Vec::new()
                } else {
                    // SAFETY: C left a NUL-terminated string's address in the array
                    unsafe { std::ffi::CStr::from_ptr(p) }.to_bytes().to_vec()
                };
                v[0] = self.intern(&text);
            }
            _ => {
                let mut b = [0u8; 8];
                b[..src.len()].copy_from_slice(src);
                let x = u64::from_le_bytes(b);
                match a.ty {
                    CType::ShortReal => v[0] = (f32::from_bits(x as u32) as f64).to_bits(),
                    CType::Real | CType::Chandle => v[0] = x,
                    CType::Logic => {
                        v[0] = x & 1;
                        v[1] = (x >> 1) & 1;
                    }
                    _ => v[0] = x & top,
                }
            }
        }
    }

    /// The elements of array argument `a` in C's layout (`texts`: keeps the text of
    /// strings alive); an open array's from its heap array.
    fn dpi_array_in(&mut self, a: &DpiArg, texts: &mut Vec<CString>) -> (Vec<u64>, usize) {
        let (sz, ew) = (a.csize(), 2 * nw(a.w));
        let words: Vec<u64> = if a.open {
            self.harr(a.slot).to_vec()
        } else {
            self.mem[a.slot as usize..a.slot as usize + ew * a.elems as usize].to_vec()
        };
        let count = words.len() / ew;
        let mut b = vec![0u64; (sz * count).div_ceil(8)];
        if a.inp {
            // SAFETY: a byte view of the buffer, which outlives it
            let bytes = unsafe { std::slice::from_raw_parts_mut(b.as_mut_ptr() as *mut u8, b.len() * 8) };
            for k in 0..count {
                let e = if a.open { k } else { Self::dpi_elem(a, k) };
                self.dpi_encode(a, &words[e * ew..(e + 1) * ew], &mut bytes[k * sz..(k + 1) * sz], texts);
            }
        }
        (b, count)
    }

    /// The elements of array argument `a` back from C's layout in `b` (`count` of them).
    fn dpi_array_out(&mut self, a: &DpiArg, b: &[u64], count: usize) {
        let (sz, ew) = (a.csize(), 2 * nw(a.w));
        // SAFETY: a byte view of the buffer
        let bytes = unsafe { std::slice::from_raw_parts(b.as_ptr() as *const u8, b.len() * 8) };
        let mut v = vec![0u64; ew];
        for k in 0..count {
            self.dpi_decode(a, &bytes[k * sz..(k + 1) * sz], &mut v);
            if a.open {
                self.hmut(a.slot)[k * ew..(k + 1) * ew].copy_from_slice(&v);
            } else {
                let at = a.slot as usize + Self::dpi_elem(a, k) * ew;
                self.mem[at..at + ew].copy_from_slice(&v);
            }
        }
    }

    /// Call an imported DPI-C subroutine.
    pub(super) fn dpi_call(&mut self, p: u32, c: &DpiCall) {
        let mut held = Vec::with_capacity(c.args.len());
        // (the text of string arguments, alive during the call)
        let mut texts = Vec::new();
        let (mut ints, mut floats) = (Vec::new(), Vec::new());
        for a in &c.args {
            let float = matches!(a.ty, CType::Real | CType::ShortReal) && !a.out && a.elems == 0 && !a.open;
            let (h, v) = match a.ty {
                _ if a.open => {
                    let (mut b, n) = self.dpi_array_in(a, &mut texts);
                    let data = b.as_mut_ptr() as *mut u8;
                    let mut d = Box::new(dpi::OpenArray { data, size: a.csize(), n, ty: a.ty, w: a.w });
                    let p = &mut *d as *mut dpi::OpenArray as u64;
                    (Held::Open(b, d), p)
                }
                _ if a.elems > 0 => {
                    let (mut b, _) = self.dpi_array_in(a, &mut texts);
                    let p = b.as_mut_ptr() as u64;
                    (Held::Array(b), p)
                }
                CType::BitVec => {
                    let mut b = if a.inp { self.dpi_chunks(a, false) } else { vec![0; a.w.div_ceil(32) as usize] };
                    let p = b.as_mut_ptr() as u64;
                    (Held::Bits(b), p)
                }
                CType::LogicVec => {
                    let mut b: Vec<SvLogicVecVal> = if a.inp {
                        let (x, y) = (self.dpi_chunks(a, false), self.dpi_chunks(a, true));
                        x.into_iter().zip(y).map(|(aval, bval)| SvLogicVecVal { aval, bval }).collect()
                    } else {
                        vec![SvLogicVecVal { aval: 0, bval: 0 }; a.w.div_ceil(32) as usize]
                    };
                    let p = b.as_mut_ptr() as u64;
                    (Held::Logic(b), p)
                }
                CType::Str => {
                    let text = self.str_at(a.slot);
                    // (C sees the text up to its first NUL)
                    let end = text.iter().position(|&b| b == 0).unwrap_or(text.len());
                    let s = CString::new(&text[..end]).unwrap_or_default();
                    let mut p = Box::new(if a.inp { s.as_ptr() } else { std::ptr::null() });
                    let v = if a.out { &mut *p as *mut *const std::ffi::c_char as u64 } else { s.as_ptr() as u64 };
                    texts.push(s);
                    (Held::Str(p), v)
                }
                _ if a.out => {
                    let mut b = Box::new(if a.inp { self.dpi_scalar(a) } else { 0 });
                    if a.ty == CType::ShortReal {
                        *b &= 0xffff_ffff;
                    }
                    let p = &mut *b as *mut u64 as u64;
                    (Held::Word(b), p)
                }
                _ => (Held::None, self.dpi_scalar(a)),
            };
            if float {
                floats.push(f64::from_bits(v));
            } else {
                ints.push(v);
            }
            held.push(h);
        }
        let _ = self.out.flush();
        let float_ret = matches!(c.ret.as_ref().map(|r| r.ty), Some(CType::Real | CType::ShortReal));
        // SAFETY: the compiler gave the function's address and arguments as its import
        // declares them (IEEE 1800-2017 H.7); the pointers point into `held`, alive here
        let outer = dpi::enter_scope(c.scope);
        let active = ACTIVE.with(|x| x.replace((self as *mut Sim, p)));
        let r = unsafe { dpi::call_raw(c.addr, &ints, &floats, float_ret) };
        ACTIVE.with(|x| x.set(active));
        dpi::enter_scope(outer);
        dpi::flush_c();
        // outputs
        for (a, h) in c.args.iter().zip(&held) {
            if !a.out {
                continue;
            }
            match h {
                Held::Array(b) => self.dpi_array_out(a, b, a.elems as usize),
                Held::Open(b, d) => self.dpi_array_out(a, b, d.n),
                Held::Bits(b) => {
                    self.dpi_set_chunks(a, b, false);
                    self.dpi_set_chunks(a, &[], true);
                }
                Held::Logic(b) => {
                    let (x, y): (Vec<u32>, Vec<u32>) = b.iter().map(|v| (v.aval, v.bval)).unzip();
                    self.dpi_set_chunks(a, &x, false);
                    self.dpi_set_chunks(a, &y, true);
                }
                Held::Str(p) => {
                    let text = if p.is_null() {
                        Vec::new()
                    } else {
                        // SAFETY: C wrote a NUL-terminated string's address (or left ours)
                        unsafe { std::ffi::CStr::from_ptr(**p) }.to_bytes().to_vec()
                    };
                    self.put_str(a.slot, &text);
                }
                Held::Word(b) => {
                    let v = match a.ty {
                        CType::Byte | CType::Bit | CType::Logic => **b & 0xff,
                        CType::Short => **b & 0xffff,
                        CType::Int | CType::ShortReal => **b & 0xffff_ffff,
                        _ => **b,
                    };
                    self.dpi_set_scalar(a, v);
                }
                Held::None => {}
            }
        }
        // (C may have left our strings in outputs: read before they go)
        drop(texts);
        if active.0.is_null() {
            self.dpi_texts.clear();
        }
        if let Some(a) = &c.ret {
            match a.ty {
                CType::Str => {
                    let text = if r == 0 {
                        Vec::new()
                    } else {
                        // SAFETY: C returned a NUL-terminated string's address
                        unsafe { std::ffi::CStr::from_ptr(r as *const std::ffi::c_char) }.to_bytes().to_vec()
                    };
                    self.put_str(a.slot, &text);
                }
                CType::Bit => self.dpi_set_scalar(a, r & 1),
                CType::Logic => self.dpi_set_scalar(a, r & 3),
                CType::ShortReal => self.dpi_set_scalar(a, r & 0xffff_ffff),
                _ => self.dpi_set_scalar(a, r),
            }
        }
    }

    /// A call from foreign code of the exported function `name` (in the scope the running
    /// call has, or its only instance), with C's arguments (`fx_dpi_export`): the function
    /// runs to completion in process `p`'s place; its result's bits.
    fn export_call(&mut self, p: u32, name: &str, ints: &[u64], floats: &[f64]) -> u64 {
        let cur = dpi::current_scope();
        let all: Vec<usize> = (0..self.prog.dpi_exports.len()).filter(|&k| self.prog.dpi_exports[k].c_name == name).collect();
        let k = all.iter().copied().find(|&k| self.prog.dpi_exports[k].scope == cur).or(if all.len() == 1 { Some(all[0]) } else { None });
        let Some(k) = k else {
            let at = dpi::svGetNameFromScope(cur as *const std::ffi::c_void);
            let at = if at.is_null() {
                "no scope".to_string()
            } else {
                // SAFETY: a scope's name, NUL-terminated
                unsafe { std::ffi::CStr::from_ptr(at) }.to_string_lossy().into_owned()
            };
            let _ = writeln!(self.out, "ERROR: exported function {name} has no instance in the current scope ({at})");
            return 0;
        };
        let e = self.prog.dpi_exports[k].clone();
        if self.save_unit(e.unit) {
            return 0;
        }
        // the inputs into the formals (each argument one integer-class or floating-point
        // value: by value, or a pointer)
        let (mut ii, mut fi) = (0, 0);
        let mut vals = Vec::with_capacity(e.args.len());
        for a in &e.args {
            let v = if matches!(a.ty, CType::Real | CType::ShortReal) && !a.out {
                fi += 1;
                floats[fi - 1].to_bits()
            } else {
                ii += 1;
                ints[ii - 1]
            };
            vals.push(v);
            if !a.inp {
                continue;
            }
            let sz = a.csize();
            let bytes: Vec<u8> = if a.out || matches!(a.ty, CType::BitVec | CType::LogicVec | CType::Struct) {
                // SAFETY: C passed a pointer to the value (H.7.6)
                unsafe { std::slice::from_raw_parts(v as *const u8, sz) }.to_vec()
            } else {
                v.to_le_bytes()[..sz].to_vec()
            };
            let mut w = vec![0u64; 2 * nw(a.w)];
            self.dpi_decode(a, &bytes, &mut w);
            let s = a.slot as usize;
            self.mem[s..s + w.len()].copy_from_slice(&w);
        }
        let chain = std::mem::take(&mut self.unit_chain);
        let susp = self.unit_susp.remove(&p);
        let stop = self.call_unit(p, e.unit, &e.dsts, 1);
        self.unit_chain = chain;
        if let Some(x) = susp {
            self.unit_susp.insert(p, x);
        }
        if stop {
            if !self.finished {
                // (it waited inside a task it called: C's stack cannot wait, 35.6)
                let _ = writeln!(self.out, "ERROR: exported {name} waited while called from foreign code: not supported");
                self.finished = true;
            }
            return 0;
        }
        // outputs and the result back to C
        let mut texts = Vec::new();
        let mut j = 0;
        let mut r = 0u64;
        if let Some(a) = &e.ret {
            let n = 2 * nw(a.w);
            let w = self.mem[e.dsts[0] as usize..e.dsts[0] as usize + n].to_vec();
            let mut b = [0u8; 8];
            let sz = a.csize();
            self.dpi_encode(a, &w, &mut b[..sz], &mut texts);
            r = u64::from_le_bytes(b);
            j = 1;
        }
        for (a, &v) in e.args.iter().zip(&vals) {
            if !a.out {
                continue;
            }
            let n = 2 * nw(a.w);
            let at = e.dsts[j] as usize;
            j += 1;
            let w = self.mem[at..at + n].to_vec();
            let sz = a.csize();
            // SAFETY: C passed a pointer to the output (H.7.6)
            let dst = unsafe { std::slice::from_raw_parts_mut(v as *mut u8, sz) };
            self.dpi_encode(a, &w, dst, &mut texts);
        }
        self.dpi_texts.extend(texts);
        r
    }
}
