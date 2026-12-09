//! DPI-C (IEEE 1800-2017 clause 35, annex H): loading foreign libraries, finding imported
//! functions, calling them, and the `svdpi.h` functions they may call back.
//!
//! A call passes up to `INT_REGS` integer-class arguments (integers, pointers) and up to
//! `FLOAT_REGS` floating-point ones through one entry type that takes the most of both: on
//! x86-64 System V and AArch64 the two classes travel in separate registers (the integer
//! arguments past the registers on the stack in order, one 8-byte slot each), so a callee
//! with fewer arguments finds its own where it looks and ignores the rest. A `float`
//! argument is passed as the low 32 bits of a double register, a `float` result read from
//! them.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::atomic::{AtomicUsize, Ordering};

/// The integer-class arguments a call can pass (registers and stack slots).
pub const INT_REGS: usize = 16;
/// The floating-point arguments a call can pass (registers only).
pub const FLOAT_REGS: usize = 8;

/// The number of foreign libraries loaded (`load`).
static LOADED: AtomicUsize = AtomicUsize::new(0);

/// Load the shared library at `path` for DPI-C imports (its symbols global, so that later
/// libraries and `lookup` see them).
pub fn load(path: &str) -> Result<(), String> {
    let c = CString::new(path).map_err(|_| format!("bad library path '{path}'"))?;
    // SAFETY: dlopen with a NUL-terminated path; the handle is kept open for the process
    let h = unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL) };
    if h.is_null() {
        // SAFETY: dlerror returns a NUL-terminated message or null
        let e = unsafe { libc::dlerror() };
        let msg = if e.is_null() { "unknown error".to_string() } else { unsafe { CStr::from_ptr(e) }.to_string_lossy().into_owned() };
        return Err(format!("cannot load '{path}': {msg}"));
    }
    LOADED.fetch_add(1, Ordering::Relaxed);
    Ok(())
}

/// Some foreign library is loaded.
pub fn any_loaded() -> bool {
    LOADED.load(Ordering::Relaxed) > 0
}

/// The address of C function `name` in the loaded libraries (or the program).
pub fn lookup(name: &str) -> Option<usize> {
    if !any_loaded() {
        return None;
    }
    let c = CString::new(name).ok()?;
    // SAFETY: dlsym over the global symbol scope with a NUL-terminated name
    let p = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c.as_ptr()) };
    (!p.is_null()).then_some(p as usize)
}

/// The C type of an argument or result of an imported subroutine (IEEE 1800-2017 H.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CType {
    /// `char` (byte)
    Byte,
    /// `short int` (shortint)
    Short,
    /// `int` (int)
    Int,
    /// `long long` (longint)
    Long,
    /// `double` (real)
    Real,
    /// `float` (shortreal)
    ShortReal,
    /// `void*` (chandle)
    Chandle,
    /// `const char*` (string)
    Str,
    /// `svBit`, an `unsigned char` 0/1 (scalar bit)
    Bit,
    /// `svLogic`, an `unsigned char` 0, 1, 2 = z, 3 = x (scalar logic)
    Logic,
    /// `svBitVecVal*`: 32-bit chunks (packed 2-state vector), always by pointer
    BitVec,
    /// `svLogicVecVal*`: {aval, bval} per 32 bits (packed 4-state vector), always by pointer
    LogicVec,
}

/// An argument (or the result) of a DPI-C call: where its value is and how C sees it.
#[derive(Clone, Debug)]
pub struct DpiArg {
    /// the slot of the formal argument's variable
    pub slot: u32,
    /// its width in bits
    pub w: u32,
    /// signed (sign extension of small integers)
    pub signed: bool,
    /// its C type
    pub ty: CType,
    /// passed by pointer and read back after the call (output, inout)
    pub out: bool,
    /// its value goes in (input, inout)
    pub inp: bool,
    /// a fixed-size unpacked array of this many elements (0: not an array), passed as a
    /// pointer to a C array of them
    pub elems: u32,
    /// for an array: the stored element at each C index (empty: the same index)
    pub order: Vec<u32>,
}

impl CType {
    /// The bytes one element of this type takes in a C array (`w`: its width in bits).
    pub fn size(self, w: u32) -> usize {
        match self {
            CType::Byte | CType::Bit | CType::Logic => 1,
            CType::Short => 2,
            CType::Int | CType::ShortReal => 4,
            CType::Long | CType::Real | CType::Chandle | CType::Str => 8,
            CType::BitVec => 4 * w.div_ceil(32) as usize,
            CType::LogicVec => 8 * w.div_ceil(32) as usize,
        }
    }
}

/// A call of an imported DPI-C subroutine.
#[derive(Clone, Debug)]
pub struct DpiCall {
    /// the C name
    pub name: String,
    /// the function's address
    pub addr: usize,
    /// the arguments in order
    pub args: Vec<DpiArg>,
    /// the result (None: void)
    pub ret: Option<DpiArg>,
}

/// The entry type every call goes through, returning an integer.
type EntryI = unsafe extern "C" fn(
    u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64,
    f64, f64, f64, f64, f64, f64, f64, f64,
) -> u64;
/// The entry type every call goes through, returning a floating-point value.
type EntryF = unsafe extern "C" fn(
    u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64,
    f64, f64, f64, f64, f64, f64, f64, f64,
) -> f64;

/// Call the C function at `addr` with integer-class arguments `i` and floating-point ones
/// `f` (at most `INT_REGS`, `FLOAT_REGS`); the result as raw bits, from the floating-point
/// register when `float_ret`.
///
/// # Safety
/// `addr` must be a C function whose arguments are, in their classes and order, `i` and `f`
/// (fewer are fine), with pointers in `i` valid for the call.
pub unsafe fn call_raw(addr: usize, i: &[u64], f: &[f64], float_ret: bool) -> u64 {
    let mut a = [0u64; INT_REGS];
    a[..i.len()].copy_from_slice(i);
    let mut d = [0f64; FLOAT_REGS];
    d[..f.len()].copy_from_slice(f);
    if float_ret {
        // SAFETY: (the caller's)
        let g: EntryF = unsafe { std::mem::transmute::<usize, EntryF>(addr) };
        let r = unsafe { g(a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8], a[9], a[10], a[11], a[12], a[13], a[14], a[15], d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]) };
        r.to_bits()
    } else {
        // SAFETY: (the caller's)
        let g: EntryI = unsafe { std::mem::transmute::<usize, EntryI>(addr) };
        unsafe { g(a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8], a[9], a[10], a[11], a[12], a[13], a[14], a[15], d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]) }
    }
}

/// A `float` in the low 32 bits of a double register.
pub fn float_bits(x: f32) -> f64 {
    f64::from_bits(x.to_bits() as u64)
}

/// Flush C's standard output (its text then comes before the simulator's next).
pub fn flush_c() {
    // SAFETY: fflush(NULL) flushes every open output stream
    unsafe {
        libc::fflush(std::ptr::null_mut());
    }
}

// ---- svdpi.h (IEEE 1800-2017 annex I): the functions a foreign library may call ----

/// `svBitVecVal`: 32 bits of a packed 2-state vector.
type SvBitVecVal = u32;
/// `svLogicVecVal`: 32 bits of a packed 4-state vector, value and unknown planes.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SvLogicVecVal {
    /// value bits (1 or x where bval is set)
    pub aval: u32,
    /// unknown bits (z: aval 0, x: aval 1)
    pub bval: u32,
}

/// The DPI version (I.2).
#[no_mangle]
pub extern "C" fn svDpiVersion() -> *const c_char {
    c"1800-2009".as_ptr()
}

/// Bit `i` of a packed 2-state vector.
///
/// # Safety
/// `s` must hold bit `i`.
#[no_mangle]
pub unsafe extern "C" fn svGetBitselBit(s: *const SvBitVecVal, i: c_int) -> u8 {
    let i = i as usize;
    // SAFETY: (the caller's)
    ((unsafe { *s.add(i / 32) } >> (i % 32)) & 1) as u8
}

/// Bit `i` of a packed 4-state vector as an `svLogic`.
///
/// # Safety
/// `s` must hold bit `i`.
#[no_mangle]
pub unsafe extern "C" fn svGetBitselLogic(s: *const SvLogicVecVal, i: c_int) -> u8 {
    let i = i as usize;
    // SAFETY: (the caller's)
    let c = unsafe { *s.add(i / 32) };
    (((c.aval >> (i % 32)) & 1) | (((c.bval >> (i % 32)) & 1) << 1)) as u8
}

/// Set bit `i` of a packed 2-state vector.
///
/// # Safety
/// `d` must hold bit `i`.
#[no_mangle]
pub unsafe extern "C" fn svPutBitselBit(d: *mut SvBitVecVal, i: c_int, s: u8) {
    let i = i as usize;
    // SAFETY: (the caller's)
    let w = unsafe { &mut *d.add(i / 32) };
    *w = (*w & !(1 << (i % 32))) | (((s & 1) as u32) << (i % 32));
}

/// Set bit `i` of a packed 4-state vector from an `svLogic`.
///
/// # Safety
/// `d` must hold bit `i`.
#[no_mangle]
pub unsafe extern "C" fn svPutBitselLogic(d: *mut SvLogicVecVal, i: c_int, s: u8) {
    let i = i as usize;
    // SAFETY: (the caller's)
    let w = unsafe { &mut *d.add(i / 32) };
    let m = 1 << (i % 32);
    w.aval = (w.aval & !m) | (((s & 1) as u32) << (i % 32));
    w.bval = (w.bval & !m) | ((((s >> 1) & 1) as u32) << (i % 32));
}

/// Bits `i .. i+w` of a packed 2-state vector into `d` (from its bit 0).
///
/// # Safety
/// `s` must hold those bits, `d` `w` bits.
#[no_mangle]
pub unsafe extern "C" fn svGetPartselBit(d: *mut SvBitVecVal, s: *const SvBitVecVal, i: c_int, w: c_int) {
    for k in 0..w.max(0) {
        // SAFETY: (the caller's)
        unsafe { svPutBitselBit(d, k, svGetBitselBit(s, i + k)) };
    }
}

/// Bits `i .. i+w` of a packed 4-state vector into `d` (from its bit 0).
///
/// # Safety
/// `s` must hold those bits, `d` `w` bits.
#[no_mangle]
pub unsafe extern "C" fn svGetPartselLogic(d: *mut SvLogicVecVal, s: *const SvLogicVecVal, i: c_int, w: c_int) {
    for k in 0..w.max(0) {
        // SAFETY: (the caller's)
        unsafe { svPutBitselLogic(d, k, svGetBitselLogic(s, i + k)) };
    }
}

/// Bits `0 .. w` of `s` into bits `i .. i+w` of a packed 2-state vector.
///
/// # Safety
/// `d` must hold those bits, `s` `w` bits.
#[no_mangle]
pub unsafe extern "C" fn svPutPartselBit(d: *mut SvBitVecVal, s: SvBitVecVal, i: c_int, w: c_int) {
    for k in 0..w.clamp(0, 32) {
        // SAFETY: (the caller's)
        unsafe { svPutBitselBit(d, i + k, ((s >> k) & 1) as u8) };
    }
}

/// Bits `0 .. w` of `s` into bits `i .. i+w` of a packed 4-state vector.
///
/// # Safety
/// `d` must hold those bits.
#[no_mangle]
pub unsafe extern "C" fn svPutPartselLogic(d: *mut SvLogicVecVal, s: SvLogicVecVal, i: c_int, w: c_int) {
    for k in 0..w.clamp(0, 32) {
        let v = ((s.aval >> k) & 1) | (((s.bval >> k) & 1) << 1);
        // SAFETY: (the caller's)
        unsafe { svPutBitselLogic(d, i + k, v as u8) };
    }
}

/// The addresses of the `svdpi.h` functions: referenced so the linker keeps them in the
/// program, where the libraries it loads find them.
pub fn exports() -> [*const c_void; 9] {
    [
        svDpiVersion as *const c_void,
        svGetBitselBit as *const c_void,
        svGetBitselLogic as *const c_void,
        svPutBitselBit as *const c_void,
        svPutBitselLogic as *const c_void,
        svGetPartselBit as *const c_void,
        svGetPartselLogic as *const c_void,
        svPutPartselBit as *const c_void,
        svPutPartselLogic as *const c_void,
    ]
}

/// `svdpi.h` (IEEE 1800-2017 annex I) for compiling foreign code: what this program
/// provides.
pub const SVDPI_H: &str = include_str!("svdpi.h");
