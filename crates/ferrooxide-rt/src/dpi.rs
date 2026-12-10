//! DPI-C (IEEE 1800-2017 clause 35, annex H): loading foreign libraries, finding imported
//! functions, calling them, and the `svdpi.h` functions they may call back.
//!
//! A call of an import goes through a trampoline compiled for its C prototype (`call`),
//! which passes any number of arguments. Without the JIT, and for calls of exports, a call
//! passes up to `INT_REGS` integer-class arguments (integers, pointers) and up to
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

/// Imports take any number of arguments (`call`); else `INT_REGS` and `FLOAT_REGS`.
pub const ANY_ARGS: bool = cfg!(feature = "jit");

/// How C receives one argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pass {
    /// an integer or a pointer, 64 bits
    Int,
    /// a `double`
    Double,
    /// a `float` (from the low 32 bits of its value, `float_bits`)
    Float,
}

/// How C returns the result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RetPass {
    /// an integer, a pointer, or nothing (bits)
    Int,
    /// a `double`
    Double,
    /// a `float`
    Float,
}

impl DpiCall {
    /// How C receives each argument, in order, and returns the result.
    pub fn passes(&self) -> (Vec<Pass>, RetPass) {
        let args = self
            .args
            .iter()
            .map(|a| match a.ty {
                _ if a.out || a.elems > 0 || a.open => Pass::Int,
                CType::Real => Pass::Double,
                CType::ShortReal => Pass::Float,
                _ => Pass::Int,
            })
            .collect();
        let ret = match self.ret.as_ref().map(|r| r.ty) {
            Some(CType::Real) => RetPass::Double,
            Some(CType::ShortReal) => RetPass::Float,
            _ => RetPass::Int,
        };
        (args, ret)
    }

    /// The trampoline for this call's C prototype (`call`; 0: the fixed entry instead).
    pub fn tramp(&self) -> usize {
        *self.tramp.get_or_init(|| {
            #[cfg(feature = "jit")]
            {
                let (args, ret) = self.passes();
                match crate::dpi_tramp::tramp(&args, ret) {
                    Ok(t) => return t as usize,
                    Err(e) => eprintln!("ferrooxide: cannot compile the call of imported {}: {e}", self.name),
                }
            }
            0
        })
    }
}

/// Call the imported function at `addr` through trampoline `tramp` (`DpiCall::tramp`; 0:
/// the fixed entry, `float_ret` for a floating-point result) with integer-class arguments
/// `i` and floating-point ones `f` (in order); the result as raw bits (a `float`'s in the
/// low 32).
///
/// # Safety
/// As `call_raw`; `tramp` as `DpiCall::tramp` gave it for this function.
pub unsafe fn call(addr: usize, tramp: usize, i: &[u64], f: &[f64], float_ret: bool) -> u64 {
    if tramp != 0 {
        #[cfg(feature = "jit")]
        {
            // SAFETY: (the caller's): a trampoline reading as many values as there are
            let t = unsafe { std::mem::transmute::<usize, crate::dpi_tramp::Tramp>(tramp) };
            return unsafe { t(addr, i.as_ptr(), f.as_ptr()) };
        }
    }
    // SAFETY: (the caller's)
    unsafe { call_raw(addr, i, f, float_ret) }
}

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
    HANDLES.lock().unwrap_or_else(|e| e.into_inner()).push(h as usize);
    note_vpi_put(path);
    Ok(())
}

/// A library that names `vpi_put_value` may force any signal: note it if the one at
/// `path` does.
fn note_vpi_put(path: &str) {
    if std::fs::read(path).is_ok_and(|b| b.windows(13).any(|w| w == b"vpi_put_value")) {
        VPI_PUT.store(true, Ordering::Relaxed);
    }
}

/// The paths of the shared objects loaded in the process (not the program itself).
pub fn loaded_objects() -> Vec<String> {
    /// `dl_iterate_phdr`'s callback: adds each object's path to the vector at `data`.
    unsafe extern "C" fn each(info: *mut libc::dl_phdr_info, _: usize, data: *mut c_void) -> c_int {
        // SAFETY: the callback's arguments as dl_iterate_phdr gives them; data is the vector
        unsafe {
            let name = (*info).dlpi_name;
            if !name.is_null() && *name != 0 {
                (*(data as *mut Vec<String>)).push(CStr::from_ptr(name).to_string_lossy().into_owned());
            }
        }
        0
    }
    let mut out: Vec<String> = Vec::new();
    // SAFETY: the callback only reads the entries and writes the vector, during the call
    unsafe { libc::dl_iterate_phdr(Some(each), &mut out as *mut Vec<String> as *mut c_void) };
    out
}

/// The libraries that foreign code loaded itself since `before` was taken
/// (`loaded_objects`): note those that name `vpi_put_value`.
pub fn note_loaded_since(before: &[String]) {
    for p in loaded_objects() {
        if !before.contains(&p) {
            note_vpi_put(&p);
        }
    }
}

/// The handles of the loaded libraries.
static HANDLES: std::sync::Mutex<Vec<usize>> = std::sync::Mutex::new(Vec::new());

/// The addresses of symbol `name` in each loaded library that has one (once each).
pub fn lookup_each(name: &str) -> Vec<usize> {
    let Ok(c) = CString::new(name) else { return Vec::new() };
    let mut out = Vec::new();
    for &h in HANDLES.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        // SAFETY: dlsym on a handle dlopen gave, with a NUL-terminated name
        let p = unsafe { libc::dlsym(h as *mut c_void, c.as_ptr()) } as usize;
        if p != 0 && !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// A loaded library calls `vpi_put_value`.
static VPI_PUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether a loaded library calls `vpi_put_value` (every signal may then be forced).
pub fn uses_vpi_put() -> bool {
    VPI_PUT.load(Ordering::Relaxed)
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

/// A scope C can name (`svScope`, 35.5.3): its hierarchical name and the user data put
/// into it.
struct Scope {
    /// the hierarchical name
    name: CString,
    /// user data by key (`svPutUserData`)
    data: std::collections::HashMap<usize, usize>,
}

/// The scopes handed to C (an `svScope` is the index + 1) and their indexes by name.
static SCOPES: std::sync::Mutex<(Vec<Scope>, Option<ScopeIndex>)> = std::sync::Mutex::new((Vec::new(), None));

/// The index of each scope in `SCOPES` by name.
type ScopeIndex = std::collections::HashMap<Vec<u8>, usize>;

/// The scope of the running call (`svGetScope`, 0: none).
static CURRENT: AtomicUsize = AtomicUsize::new(0);

/// The `svScope` of the scope named `name` (registered when new).
pub fn scope_id(name: &str) -> usize {
    let mut g = SCOPES.lock().unwrap();
    let (v, by_name) = &mut *g;
    let by_name = by_name.get_or_insert_with(Default::default);
    if let Some(&i) = by_name.get(name.as_bytes()) {
        return i + 1;
    }
    v.push(Scope { name: CString::new(name).unwrap_or_default(), data: Default::default() });
    by_name.insert(name.as_bytes().to_vec(), v.len() - 1);
    v.len()
}

/// The scope of the running call.
pub fn current_scope() -> usize {
    CURRENT.load(Ordering::Relaxed)
}

/// Make `scope` the scope of the running call; the previous one.
pub fn enter_scope(scope: usize) -> usize {
    CURRENT.swap(scope, Ordering::Relaxed)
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
    /// a C struct of the members of an unpacked struct (`DpiArg::members`), by pointer
    Struct,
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
    /// an open array (`int a[]`, 35.5.6.1): C gets an `svOpenArrayHandle` (an
    /// `OpenArray`); the variable is a dynamic array, or with `dims` the actual, a fixed-size
    /// array of `elems` elements
    pub open: bool,
    /// an open array given a fixed-size array: the (left, right) bounds of its unpacked
    /// dimensions, the outermost first
    pub dims: Vec<(i32, i32)>,
    /// a struct (`CType::Struct`): its members, nested structs' flattened
    pub members: Vec<DpiMember>,
    /// a struct: its size in C (bytes)
    pub size: u32,
}

/// A member of an unpacked struct argument: where it is in the value and in C's struct.
#[derive(Clone, Copy, Debug)]
pub struct DpiMember {
    /// its C type (not a struct)
    pub ty: CType,
    /// its width in bits
    pub w: u32,
    /// its lowest bit in the struct's value
    pub bit: u32,
    /// its offset in C's struct
    pub byte: u32,
}

impl DpiArg {
    /// The bytes one element (or the value) takes in C.
    pub fn csize(&self) -> usize {
        if self.ty == CType::Struct {
            self.size as usize
        } else {
            self.ty.size(self.w)
        }
    }

    /// A value of C type `ty`, `w` bits wide, as an argument of its own (for its layout).
    pub fn leaf(ty: CType, w: u32) -> DpiArg {
        DpiArg { slot: 0, w, signed: false, ty, out: false, inp: true, elems: 0, order: Vec::new(), open: false, dims: Vec::new(), members: Vec::new(), size: 0 }
    }
}

/// What an `svOpenArrayHandle` points at during a call: the elements of an open array
/// argument in C's layout (the left index of each dimension first) and how to find them
/// (IEEE 1800-2017 H.12). Its packed dimension is [w-1:0].
pub struct OpenArray {
    /// the first element
    pub data: *mut u8,
    /// the bytes of one element
    pub size: usize,
    /// the number of elements
    pub n: usize,
    /// the element's C type
    pub ty: CType,
    /// the element's width in bits
    pub w: u32,
    /// the (left, right) bounds of each unpacked dimension, the outermost first
    pub dims: Vec<(c_int, c_int)>,
}

/// The unpacked dimensions an open array can have (the indexes the variadic functions
/// read).
pub const MAX_OPEN_DIMS: u32 = 3;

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
            // (`DpiArg::csize` knows a struct's)
            CType::Struct => 0,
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
    /// the scope of the import's declaration (`scope_id`): the call's context (35.5.3)
    pub scope: usize,
    /// an imported task
    pub is_task: bool,
    /// a context import: the file and line of the call (`svGetCallerInfo`)
    pub caller: Option<(std::sync::Arc<CString>, c_int)>,
    /// the trampoline calling it (`call`; 0: none, once built)
    pub tramp: std::sync::OnceLock<usize>,
}

/// A function of the design foreign code can call (35.7): one instance of it.
#[derive(Clone, Debug)]
pub struct DpiExport {
    /// the C name
    pub c_name: String,
    /// the scope it is declared in (`scope_id`): the instance `svSetScope` chooses
    pub scope: usize,
    /// its shared subroutine (`Program::units`)
    pub unit: u32,
    /// its formal arguments in order (their variables in the unit's frame)
    pub args: Vec<DpiArg>,
    /// its result
    pub ret: Option<DpiArg>,
    /// where the call's results go: the result, then the outputs and inouts in order
    pub dsts: Vec<u32>,
    /// an exported task
    pub is_task: bool,
}

/// The C names of the exports the loaded shim defines, by the id it calls with
/// (`set_export_names`).
static EXPORT_NAMES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The C names of the exports, in the order of the ids the shim (`export_shim`) passes.
pub fn set_export_names(names: Vec<String>) {
    *EXPORT_NAMES.lock().unwrap() = names;
}

/// The C name of export `id`.
pub fn export_name(id: usize) -> Option<String> {
    EXPORT_NAMES.lock().unwrap().get(id).cloned()
}

/// C source defining each exported function `names[i]` (true: it returns a floating-point
/// value), forwarding to `fx_dpi_export` with id `i`. Each takes the most arguments any call
/// passes (`INT_REGS` integer-class, `FLOAT_REGS` floating-point): a caller passing fewer
/// leaves the rest unread (see `call_raw`).
pub fn export_shim(names: &[(String, bool)]) -> String {
    let ia: Vec<String> = (0..INT_REGS).map(|k| format!("uint64_t a{k}")).collect();
    let fa: Vec<String> = (0..FLOAT_REGS).map(|k| format!("double d{k}")).collect();
    let iv: Vec<String> = (0..INT_REGS).map(|k| format!("a{k}")).collect();
    let fv: Vec<String> = (0..FLOAT_REGS).map(|k| format!("d{k}")).collect();
    let mut s = String::from("#include <stdint.h>\n#include <string.h>\nextern uint64_t fx_dpi_export(int id, const uint64_t *a, const double *d);\n");
    let params = format!("{}, {}", ia.join(", "), fa.join(", "));
    let body = format!("uint64_t a[{INT_REGS}] = {{{}}}; double d[{FLOAT_REGS}] = {{{}}};", iv.join(", "), fv.join(", "));
    for (k, (n, float)) in names.iter().enumerate() {
        if *float {
            s += &format!("double {n}({params}) {{ {body} uint64_t r = fx_dpi_export({k}, a, d); double x; memcpy(&x, &r, 8); return x; }}\n");
        } else {
            s += &format!("uint64_t {n}({params}) {{ {body} return fx_dpi_export({k}, a, d); }}\n");
        }
    }
    s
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

// ---- open arrays (H.12) ----

/// The open array of handle `h`.
///
/// # Safety
/// `h` must be a handle C got for an open array argument of the running call.
unsafe fn open<'x>(h: *const c_void) -> &'x OpenArray {
    // SAFETY: (the caller's)
    unsafe { &*(h as *const OpenArray) }
}

/// The bounds (left, right) of dimension `d` of an open array: 0 the packed one, 1.. the
/// unpacked ones, the outermost first; None for another.
fn bounds(a: &OpenArray, d: c_int) -> Option<(c_int, c_int)> {
    match d {
        0 => Some((a.w as c_int - 1, 0)),
        _ => a.dims.get(d as usize - 1).copied().filter(|_| d > 0),
    }
}

/// The left bound of dimension `d` (H.12.2).
///
/// # Safety
/// `h` must be an open array handle of the running call.
#[no_mangle]
pub unsafe extern "C" fn svLeft(h: *const c_void, d: c_int) -> c_int {
    // SAFETY: (the caller's)
    bounds(unsafe { open(h) }, d).map_or(0, |b| b.0)
}

/// The right bound of dimension `d`.
///
/// # Safety
/// `h` must be an open array handle of the running call.
#[no_mangle]
pub unsafe extern "C" fn svRight(h: *const c_void, d: c_int) -> c_int {
    // SAFETY: (the caller's)
    bounds(unsafe { open(h) }, d).map_or(0, |b| b.1)
}

/// The lower bound of dimension `d` (0 for an empty dynamic array, [0:-1]).
///
/// # Safety
/// `h` must be an open array handle of the running call.
#[no_mangle]
pub unsafe extern "C" fn svLow(h: *const c_void, d: c_int) -> c_int {
    // SAFETY: (the caller's)
    bounds(unsafe { open(h) }, d).map_or(0, |b| if b == (0, -1) { 0 } else { b.0.min(b.1) })
}

/// The upper bound of dimension `d` (-1 for an empty dynamic array).
///
/// # Safety
/// `h` must be an open array handle of the running call.
#[no_mangle]
pub unsafe extern "C" fn svHigh(h: *const c_void, d: c_int) -> c_int {
    // SAFETY: (the caller's)
    bounds(unsafe { open(h) }, d).map_or(0, |b| if b == (0, -1) { -1 } else { b.0.max(b.1) })
}

/// 1 if the left bound of dimension `d` is not below its right one, else -1.
///
/// # Safety
/// `h` must be an open array handle of the running call.
#[no_mangle]
pub unsafe extern "C" fn svIncrement(h: *const c_void, d: c_int) -> c_int {
    // SAFETY: (the caller's)
    bounds(unsafe { open(h) }, d).map_or(0, |b| if b.0 >= b.1 { 1 } else { -1 })
}

/// The number of elements of dimension `d`.
///
/// # Safety
/// `h` must be an open array handle of the running call.
#[no_mangle]
pub unsafe extern "C" fn svSize(h: *const c_void, d: c_int) -> c_int {
    // SAFETY: (the caller's)
    bounds(unsafe { open(h) }, d).map_or(0, |b| if b == (0, -1) { 0 } else { (b.0 - b.1).abs() + 1 })
}

/// The number of unpacked dimensions.
///
/// # Safety
/// `h` must be an open array handle of the running call.
#[no_mangle]
pub unsafe extern "C" fn svDimensions(h: *const c_void) -> c_int {
    // SAFETY: (the caller's)
    unsafe { open(h) }.dims.len() as c_int
}

/// The elements in C's layout (H.12.3).
///
/// # Safety
/// `h` must be an open array handle of the running call.
#[no_mangle]
pub unsafe extern "C" fn svGetArrayPtr(h: *const c_void) -> *mut c_void {
    // SAFETY: (the caller's)
    unsafe { open(h) }.data as *mut c_void
}

/// The bytes the elements take.
///
/// # Safety
/// `h` must be an open array handle of the running call.
#[no_mangle]
pub unsafe extern "C" fn svSizeOfArray(h: *const c_void) -> c_int {
    // SAFETY: (the caller's)
    let a = unsafe { open(h) };
    (a.size * a.n) as c_int
}

/// The element at indexes `ix` of open array `h` as a byte slice (None outside the array):
/// the first of `ix` as many as it has dimensions, or (`exact`) exactly that many.
///
/// # Safety
/// `h` must be an open array handle of the running call.
unsafe fn elem<'x>(h: *const c_void, ix: &[c_int], exact: bool) -> Option<(&'x OpenArray, &'x mut [u8])> {
    // SAFETY: (the caller's)
    let a = unsafe { open(h) };
    if ix.len() < a.dims.len() || (exact && ix.len() != a.dims.len()) {
        return None;
    }
    let mut at = 0usize;
    for (&(l, r), &i) in a.dims.iter().zip(ix) {
        let (k, n) = if l <= r { (i - l, r - l + 1) } else { (l - i, l - r + 1) };
        if k < 0 || k >= n {
            return None;
        }
        at = at * n as usize + k as usize;
    }
    // SAFETY: an element of `size` bytes inside the array
    Some((a, unsafe { std::slice::from_raw_parts_mut(a.data.add(at * a.size), a.size) }))
}

/// `svGetArrElemPtr`: the element's address (null outside the array).
///
/// # Safety
/// As `elem`.
unsafe fn elem_ptr(h: *const c_void, ix: &[c_int], exact: bool) -> *mut c_void {
    // SAFETY: (the caller's)
    unsafe { elem(h, ix, exact) }.map_or(std::ptr::null_mut(), |(_, e)| e.as_mut_ptr() as *mut c_void)
}

/// `svGetBitArrElemVecVal`: the element as `svBitVecVal` chunks into `d` (H.12.5); an
/// integer type's element as its packed value.
///
/// # Safety
/// As `elem`; `d` must hold the element's chunks.
unsafe fn get_bit_vec(d: *mut SvBitVecVal, h: *const c_void, ix: &[c_int], exact: bool) {
    // SAFETY: (the caller's)
    let Some((a, e)) = (unsafe { elem(h, ix, exact) }) else { return };
    for k in 0..a.w.div_ceil(32) as usize {
        let c = match a.ty {
            CType::LogicVec => u32::from_le_bytes(e[8 * k..8 * k + 4].try_into().unwrap()),
            CType::Logic => (e[0] & 1) as u32,
            _ => {
                let mut b = [0u8; 4];
                let from = (4 * k).min(e.len());
                let to = (4 * k + 4).min(e.len());
                b[..to - from].copy_from_slice(&e[from..to]);
                u32::from_le_bytes(b)
            }
        };
        // SAFETY: (the caller's)
        unsafe { *d.add(k) = c };
    }
}

/// `svGetLogicArrElemVecVal`: the element as `svLogicVecVal` chunks into `d`.
///
/// # Safety
/// As `elem`; `d` must hold the element's chunks.
unsafe fn get_logic_vec(d: *mut SvLogicVecVal, h: *const c_void, ix: &[c_int], exact: bool) {
    // SAFETY: (the caller's)
    let Some((a, e)) = (unsafe { elem(h, ix, exact) }) else { return };
    for k in 0..a.w.div_ceil(32) as usize {
        let c = match a.ty {
            CType::LogicVec => SvLogicVecVal {
                aval: u32::from_le_bytes(e[8 * k..8 * k + 4].try_into().unwrap()),
                bval: u32::from_le_bytes(e[8 * k + 4..8 * k + 8].try_into().unwrap()),
            },
            CType::Logic => SvLogicVecVal { aval: (e[0] & 1) as u32, bval: ((e[0] >> 1) & 1) as u32 },
            _ => {
                let mut b = [0u8; 4];
                let from = (4 * k).min(e.len());
                let to = (4 * k + 4).min(e.len());
                b[..to - from].copy_from_slice(&e[from..to]);
                SvLogicVecVal { aval: u32::from_le_bytes(b), bval: 0 }
            }
        };
        // SAFETY: (the caller's)
        unsafe { *d.add(k) = c };
    }
}

/// `svPutBitArrElemVecVal`: set the element from `svBitVecVal` chunks `s`.
///
/// # Safety
/// As `elem`; `s` must hold the element's chunks.
unsafe fn put_bit_vec(h: *const c_void, s: *const SvBitVecVal, ix: &[c_int], exact: bool) {
    // SAFETY: (the caller's)
    let Some((a, e)) = (unsafe { elem(h, ix, exact) }) else { return };
    for k in 0..a.w.div_ceil(32) as usize {
        // SAFETY: (the caller's)
        let c = unsafe { *s.add(k) };
        match a.ty {
            CType::LogicVec => {
                e[8 * k..8 * k + 4].copy_from_slice(&c.to_le_bytes());
                e[8 * k + 4..8 * k + 8].fill(0);
            }
            CType::Logic | CType::Bit => e[0] = (c & 1) as u8,
            _ => {
                let from = (4 * k).min(e.len());
                let to = (4 * k + 4).min(e.len());
                e[from..to].copy_from_slice(&c.to_le_bytes()[..to - from]);
            }
        }
    }
}

/// `svPutLogicArrElemVecVal`: set the element from `svLogicVecVal` chunks `s`.
///
/// # Safety
/// As `elem`; `s` must hold the element's chunks.
unsafe fn put_logic_vec(h: *const c_void, s: *const SvLogicVecVal, ix: &[c_int], exact: bool) {
    // SAFETY: (the caller's)
    let Some((a, e)) = (unsafe { elem(h, ix, exact) }) else { return };
    for k in 0..a.w.div_ceil(32) as usize {
        // SAFETY: (the caller's)
        let c = unsafe { *s.add(k) };
        match a.ty {
            CType::LogicVec => {
                e[8 * k..8 * k + 4].copy_from_slice(&c.aval.to_le_bytes());
                e[8 * k + 4..8 * k + 8].copy_from_slice(&c.bval.to_le_bytes());
            }
            CType::Logic => e[0] = ((c.aval & 1) | ((c.bval & 1) << 1)) as u8,
            CType::Bit => e[0] = (c.aval & !c.bval & 1) as u8,
            _ => {
                let from = (4 * k).min(e.len());
                let to = (4 * k + 4).min(e.len());
                e[from..to].copy_from_slice(&(c.aval & !c.bval).to_le_bytes()[..to - from]);
            }
        }
    }
}

/// `svGetBitArrElem`: the element of an array of scalar bits (or bit 0 of another).
///
/// # Safety
/// As `elem`.
unsafe fn get_bit(h: *const c_void, ix: &[c_int], exact: bool) -> u8 {
    // SAFETY: (the caller's)
    unsafe { elem(h, ix, exact) }.map_or(0, |(_, e)| e[0] & 1)
}

/// `svGetLogicArrElem`: the element of an array of scalar logic values (or bit 0 of
/// another); x outside the array.
///
/// # Safety
/// As `elem`.
unsafe fn get_logic(h: *const c_void, ix: &[c_int], exact: bool) -> u8 {
    // SAFETY: (the caller's)
    unsafe { elem(h, ix, exact) }.map_or(3, |(a, e)| match a.ty {
        CType::Logic => e[0] & 3,
        CType::LogicVec => (e[0] & 1) | ((e[4] & 1) << 1),
        _ => e[0] & 1,
    })
}

/// `svPutBitArrElem`: set the element of an array of scalar bits.
///
/// # Safety
/// As `elem`.
unsafe fn put_bit(h: *const c_void, v: u8, ix: &[c_int], exact: bool) {
    let v = v as u32 & 1;
    // SAFETY: (the caller's)
    unsafe { put_bit_vec(h, &v, ix, exact) }
}

/// `svPutLogicArrElem`: set the element of an array of scalar logic values.
///
/// # Safety
/// As `elem`.
unsafe fn put_logic(h: *const c_void, v: u8, ix: &[c_int], exact: bool) {
    let c = SvLogicVecVal { aval: v as u32 & 1, bval: (v as u32 >> 1) & 1 };
    // SAFETY: (the caller's)
    unsafe { put_logic_vec(h, &c, ix, exact) }
}

/// The `svdpi.h` functions of an element of an open array (H.12.4, H.12.5) for one core
/// function: the variadic one, which reads as many indexes as the array has dimensions (up
/// to `MAX_OPEN_DIMS`; they arrive where fixed arguments would on x86-64 System V and
/// AArch64 other than Apple's), and those taking 1, 2 or 3 indexes, which must match them.
macro_rules! indexed {
    ($core:ident ($($p:ident: $t:ty),*) $(-> $r:ty)?; $var:ident, $one:ident, $two:ident, $three:ident) => {
        #[doc = concat!("`", stringify!($var), "` (H.12): see `", stringify!($core), "`; variadic in `svdpi.h`.")]
        ///
        /// # Safety
        /// The handle must be an open array handle of the running call, pointers valid for
        /// its element.
        #[no_mangle]
        pub unsafe extern "C" fn $var($($p: $t,)* i1: c_int, i2: c_int, i3: c_int) $(-> $r)? {
            // SAFETY: (the caller's)
            unsafe { $core($($p,)* &[i1, i2, i3], false) }
        }

        #[doc = concat!("`", stringify!($var), "` with one index.")]
        ///
        /// # Safety
        /// As the variadic one.
        #[no_mangle]
        pub unsafe extern "C" fn $one($($p: $t,)* i1: c_int) $(-> $r)? {
            // SAFETY: (the caller's)
            unsafe { $core($($p,)* &[i1], true) }
        }

        #[doc = concat!("`", stringify!($var), "` with two indexes.")]
        ///
        /// # Safety
        /// As the variadic one.
        #[no_mangle]
        pub unsafe extern "C" fn $two($($p: $t,)* i1: c_int, i2: c_int) $(-> $r)? {
            // SAFETY: (the caller's)
            unsafe { $core($($p,)* &[i1, i2], true) }
        }

        #[doc = concat!("`", stringify!($var), "` with three indexes.")]
        ///
        /// # Safety
        /// As the variadic one.
        #[no_mangle]
        pub unsafe extern "C" fn $three($($p: $t,)* i1: c_int, i2: c_int, i3: c_int) $(-> $r)? {
            // SAFETY: (the caller's)
            unsafe { $core($($p,)* &[i1, i2, i3], true) }
        }
    };
}

indexed!(elem_ptr(h: *const c_void) -> *mut c_void; svGetArrElemPtr, svGetArrElemPtr1, svGetArrElemPtr2, svGetArrElemPtr3);
indexed!(get_bit_vec(d: *mut SvBitVecVal, h: *const c_void); svGetBitArrElemVecVal, svGetBitArrElem1VecVal, svGetBitArrElem2VecVal, svGetBitArrElem3VecVal);
indexed!(get_logic_vec(d: *mut SvLogicVecVal, h: *const c_void); svGetLogicArrElemVecVal, svGetLogicArrElem1VecVal, svGetLogicArrElem2VecVal, svGetLogicArrElem3VecVal);
indexed!(put_bit_vec(h: *const c_void, s: *const SvBitVecVal); svPutBitArrElemVecVal, svPutBitArrElem1VecVal, svPutBitArrElem2VecVal, svPutBitArrElem3VecVal);
indexed!(put_logic_vec(h: *const c_void, s: *const SvLogicVecVal); svPutLogicArrElemVecVal, svPutLogicArrElem1VecVal, svPutLogicArrElem2VecVal, svPutLogicArrElem3VecVal);
indexed!(get_bit(h: *const c_void) -> u8; svGetBitArrElem, svGetBitArrElem1, svGetBitArrElem2, svGetBitArrElem3);
indexed!(get_logic(h: *const c_void) -> u8; svGetLogicArrElem, svGetLogicArrElem1, svGetLogicArrElem2, svGetLogicArrElem3);
indexed!(put_bit(h: *const c_void, v: u8); svPutBitArrElem, svPutBitArrElem1, svPutBitArrElem2, svPutBitArrElem3);
indexed!(put_logic(h: *const c_void, v: u8); svPutLogicArrElem, svPutLogicArrElem1, svPutLogicArrElem2, svPutLogicArrElem3);

// ---- scopes (35.5.3, H.9) ----

/// The context scope of the running call.
#[no_mangle]
pub extern "C" fn svGetScope() -> *mut c_void {
    CURRENT.load(Ordering::Relaxed) as *mut c_void
}

/// Make `s` the context scope; the previous one.
#[no_mangle]
pub extern "C" fn svSetScope(s: *const c_void) -> *mut c_void {
    enter_scope(s as usize) as *mut c_void
}

/// The hierarchical name of scope `s` (null for no scope).
#[no_mangle]
pub extern "C" fn svGetNameFromScope(s: *const c_void) -> *const c_char {
    let g = SCOPES.lock().unwrap();
    match (s as usize).checked_sub(1).and_then(|i| g.0.get(i)) {
        // (the name lives as long as the program: scopes are never removed)
        Some(x) => x.name.as_ptr(),
        None => std::ptr::null(),
    }
}

/// The scope with hierarchical name `name` (null if there is none).
///
/// # Safety
/// `name` must be a NUL-terminated string or null.
#[no_mangle]
pub unsafe extern "C" fn svGetScopeFromName(name: *const c_char) -> *mut c_void {
    if name.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: (the caller's)
    let n = unsafe { CStr::from_ptr(name) }.to_bytes();
    let g = SCOPES.lock().unwrap();
    match g.1.as_ref().and_then(|m| m.get(n)) {
        Some(&i) => (i + 1) as *mut c_void,
        None => std::ptr::null_mut(),
    }
}

/// Keep `data` under `key` in scope `s`: 0, or -1 for no scope or a null key or data.
#[no_mangle]
pub extern "C" fn svPutUserData(s: *const c_void, key: *const c_void, data: *const c_void) -> c_int {
    let mut g = SCOPES.lock().unwrap();
    match (s as usize).checked_sub(1).and_then(|i| g.0.get_mut(i)) {
        Some(x) if !key.is_null() && !data.is_null() => {
            x.data.insert(key as usize, data as usize);
            0
        }
        _ => -1,
    }
}

/// The data kept under `key` in scope `s` (null if none).
#[no_mangle]
pub extern "C" fn svGetUserData(s: *const c_void, key: *const c_void) -> *mut c_void {
    let g = SCOPES.lock().unwrap();
    (s as usize).checked_sub(1).and_then(|i| g.0.get(i)).and_then(|x| x.data.get(&(key as usize))).map_or(std::ptr::null_mut(), |&d| d as *mut c_void)
}

/// The file and line of the running call of a context import (`svGetCallerInfo`).
static CALLER: std::sync::Mutex<Option<(std::sync::Arc<CString>, c_int)>> = std::sync::Mutex::new(None);

/// Make `c` the caller of the running call; the previous one.
pub fn enter_caller(c: Option<(std::sync::Arc<CString>, c_int)>) -> Option<(std::sync::Arc<CString>, c_int)> {
    std::mem::replace(&mut *CALLER.lock().unwrap(), c)
}

/// The file and line of the call of the running context import: 1, or 0 outside one
/// (IEEE 1800-2017 35.5.3, H.9.4).
///
/// # Safety
/// `file` and `line` must be null or valid for a write.
#[no_mangle]
pub unsafe extern "C" fn svGetCallerInfo(file: *mut *const c_char, line: *mut c_int) -> c_int {
    let g = CALLER.lock().unwrap();
    let Some((f, l)) = g.as_ref() else { return 0 };
    // SAFETY: (the caller's); the name lives as long as the program's calls
    unsafe {
        if !file.is_null() {
            *file = f.as_ptr();
        }
        if !line.is_null() {
            *line = *l;
        }
    }
    1
}

/// The addresses of the `svdpi.h` functions: referenced so the linker keeps them in the
/// program, where the libraries it loads find them.
pub fn exports() -> Vec<*const c_void> {
    vec![
        svDpiVersion as *const c_void,
        svGetBitselBit as *const c_void,
        svGetBitselLogic as *const c_void,
        svPutBitselBit as *const c_void,
        svPutBitselLogic as *const c_void,
        svGetPartselBit as *const c_void,
        svGetPartselLogic as *const c_void,
        svPutPartselBit as *const c_void,
        svPutPartselLogic as *const c_void,
        svLeft as *const c_void,
        svRight as *const c_void,
        svLow as *const c_void,
        svHigh as *const c_void,
        svIncrement as *const c_void,
        svSize as *const c_void,
        svDimensions as *const c_void,
        svGetArrayPtr as *const c_void,
        svSizeOfArray as *const c_void,
        svGetArrElemPtr as *const c_void,
        svGetArrElemPtr1 as *const c_void,
        svGetArrElemPtr2 as *const c_void,
        svGetArrElemPtr3 as *const c_void,
        svGetBitArrElemVecVal as *const c_void,
        svGetBitArrElem1VecVal as *const c_void,
        svGetBitArrElem2VecVal as *const c_void,
        svGetBitArrElem3VecVal as *const c_void,
        svGetLogicArrElemVecVal as *const c_void,
        svGetLogicArrElem1VecVal as *const c_void,
        svGetLogicArrElem2VecVal as *const c_void,
        svGetLogicArrElem3VecVal as *const c_void,
        svPutBitArrElemVecVal as *const c_void,
        svPutBitArrElem1VecVal as *const c_void,
        svPutBitArrElem2VecVal as *const c_void,
        svPutBitArrElem3VecVal as *const c_void,
        svPutLogicArrElemVecVal as *const c_void,
        svPutLogicArrElem1VecVal as *const c_void,
        svPutLogicArrElem2VecVal as *const c_void,
        svPutLogicArrElem3VecVal as *const c_void,
        svGetBitArrElem as *const c_void,
        svGetBitArrElem1 as *const c_void,
        svGetBitArrElem2 as *const c_void,
        svGetBitArrElem3 as *const c_void,
        svGetLogicArrElem as *const c_void,
        svGetLogicArrElem1 as *const c_void,
        svGetLogicArrElem2 as *const c_void,
        svGetLogicArrElem3 as *const c_void,
        svPutBitArrElem as *const c_void,
        svPutBitArrElem1 as *const c_void,
        svPutBitArrElem2 as *const c_void,
        svPutBitArrElem3 as *const c_void,
        svPutLogicArrElem as *const c_void,
        svPutLogicArrElem1 as *const c_void,
        svPutLogicArrElem2 as *const c_void,
        svPutLogicArrElem3 as *const c_void,
        svGetScope as *const c_void,
        svSetScope as *const c_void,
        svGetNameFromScope as *const c_void,
        svGetScopeFromName as *const c_void,
        svPutUserData as *const c_void,
        svGetUserData as *const c_void,
        svGetCallerInfo as *const c_void,
        crate::vm::svIsDisabledState as *const c_void,
        crate::vm::svAckDisabledState as *const c_void,
        crate::vm::fx_dpi_export as *const c_void,
    ]
}

/// `svdpi.h` (IEEE 1800-2017 annex I) for compiling foreign code: what this program
/// provides.
pub const SVDPI_H: &str = include_str!("svdpi.h");
