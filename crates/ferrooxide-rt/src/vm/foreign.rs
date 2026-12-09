//! Calls of imported DPI-C subroutines (IEEE 1800-2017 35.5, annex H): the arguments from
//! the formals' variables into C's types, the call, the outputs and result back.

use super::*;
use crate::dpi::{self, CType, DpiArg, DpiCall, SvLogicVecVal};
use std::ffi::CString;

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

    /// Element `k` (in C's order) of array argument `a`, as an argument of its own.
    fn dpi_elem(a: &DpiArg, k: usize) -> DpiArg {
        let e = a.order.get(k).map_or(k, |&e| e as usize);
        let slot = a.slot + (e * 2 * nw(a.w)) as u32;
        DpiArg { slot, elems: 0, order: Vec::new(), ..*a }
    }

    /// Element `a` in C's layout into `dst` (`texts`: keeps the text of strings alive).
    fn dpi_encode(&mut self, a: &DpiArg, dst: &mut [u8], texts: &mut Vec<CString>) {
        match a.ty {
            CType::BitVec => {
                for (k, c) in self.dpi_chunks(a, false).into_iter().enumerate() {
                    dst[4 * k..4 * k + 4].copy_from_slice(&c.to_le_bytes());
                }
            }
            CType::LogicVec => {
                let (x, y) = (self.dpi_chunks(a, false), self.dpi_chunks(a, true));
                for (k, (v, u)) in x.into_iter().zip(y).enumerate() {
                    dst[8 * k..8 * k + 4].copy_from_slice(&v.to_le_bytes());
                    dst[8 * k + 4..8 * k + 8].copy_from_slice(&u.to_le_bytes());
                }
            }
            CType::Str => {
                let text = self.str_at(a.slot);
                let end = text.iter().position(|&b| b == 0).unwrap_or(text.len());
                let s = CString::new(&text[..end]).unwrap_or_default();
                dst.copy_from_slice(&(s.as_ptr() as u64).to_le_bytes());
                texts.push(s);
            }
            _ => {
                let v = self.dpi_scalar(a).to_le_bytes();
                let n = dst.len();
                dst.copy_from_slice(&v[..n]);
            }
        }
    }

    /// Element `a` back from C's layout in `src`.
    fn dpi_decode(&mut self, a: &DpiArg, src: &[u8]) {
        match a.ty {
            CType::BitVec => {
                let c: Vec<u32> = src.chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect();
                self.dpi_set_chunks(a, &c, false);
                self.dpi_set_chunks(a, &[], true);
            }
            CType::LogicVec => {
                let (x, y): (Vec<u32>, Vec<u32>) = src
                    .chunks(8)
                    .map(|b| (u32::from_le_bytes(b[..4].try_into().unwrap()), u32::from_le_bytes(b[4..].try_into().unwrap())))
                    .unzip();
                self.dpi_set_chunks(a, &x, false);
                self.dpi_set_chunks(a, &y, true);
            }
            CType::Str => {
                let p = u64::from_le_bytes(src.try_into().unwrap()) as *const std::ffi::c_char;
                let text = if p.is_null() {
                    Vec::new()
                } else {
                    // SAFETY: C left a NUL-terminated string's address in the array
                    unsafe { std::ffi::CStr::from_ptr(p) }.to_bytes().to_vec()
                };
                self.put_str(a.slot, &text);
            }
            _ => {
                let mut b = [0u8; 8];
                b[..src.len()].copy_from_slice(src);
                let v = u64::from_le_bytes(b);
                let v = match a.ty {
                    CType::Bit => v & 1,
                    CType::Logic => v & 3,
                    _ => v,
                };
                self.dpi_set_scalar(a, v);
            }
        }
    }

    /// Call an imported DPI-C subroutine.
    pub(super) fn dpi_call(&mut self, c: &DpiCall) {
        let mut held = Vec::with_capacity(c.args.len());
        // (the text of string arguments, alive during the call)
        let mut texts = Vec::new();
        let (mut ints, mut floats) = (Vec::new(), Vec::new());
        for a in &c.args {
            let float = matches!(a.ty, CType::Real | CType::ShortReal) && !a.out && a.elems == 0;
            let (h, v) = match a.ty {
                _ if a.elems > 0 => {
                    let sz = a.ty.size(a.w);
                    let mut b = vec![0u64; (sz * a.elems as usize).div_ceil(8)];
                    if a.inp {
                        // SAFETY: a byte view of the buffer, which outlives it
                        let bytes = unsafe { std::slice::from_raw_parts_mut(b.as_mut_ptr() as *mut u8, b.len() * 8) };
                        for k in 0..a.elems as usize {
                            self.dpi_encode(&Self::dpi_elem(a, k), &mut bytes[k * sz..(k + 1) * sz], &mut texts);
                        }
                    }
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
        let r = unsafe { dpi::call_raw(c.addr, &ints, &floats, float_ret) };
        dpi::flush_c();
        // outputs
        for (a, h) in c.args.iter().zip(&held) {
            if !a.out {
                continue;
            }
            match h {
                Held::Array(b) => {
                    let sz = a.ty.size(a.w);
                    // SAFETY: a byte view of the buffer
                    let bytes = unsafe { std::slice::from_raw_parts(b.as_ptr() as *const u8, b.len() * 8) };
                    for k in 0..a.elems as usize {
                        self.dpi_decode(&Self::dpi_elem(a, k), &bytes[k * sz..(k + 1) * sz]);
                    }
                }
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
}
