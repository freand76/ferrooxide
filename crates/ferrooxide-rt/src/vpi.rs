//! VPI (IEEE 1800-2017 clauses 36-38, `vpi_user.h`): foreign code running inside a DPI-C
//! call finds nets, variables and instances by name, walks the instance tree, and reads and
//! writes values (deposit, force, release). The variadic functions (`vpi_printf`,
//! `vpi_control`) are C (`VPI_SHIM_C`) calling `fx_vpi_write` and `fx_vpi_control`.

use crate::vm::{vpi_sim, Sim, VpiPut, VpiWhen};
use crate::SigKind;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::ffi::{c_char, c_double, c_int, c_uint, c_void, CStr, CString};

/// `vpi_user.h` for compiling foreign code.
pub const VPI_USER_H: &str = include_str!("vpi_user.h");
/// `sv_vpi_user.h`: the SystemVerilog additions (in `vpi_user.h` here).
pub const SV_VPI_USER_H: &str = "#include \"vpi_user.h\"\n";
/// `veriuser.h`: of the old TF routines (IEEE 1364-2001 clause 25, gone from later
/// standards) only those ending the simulation, which libraries still call.
pub const VERIUSER_H: &str = "#ifndef VERIUSER_H\n#define VERIUSER_H\n#ifdef __cplusplus\nextern \"C\" {\n#endif\nint tf_dofinish(void);\nint tf_dostop(void);\n#ifdef __cplusplus\n}\n#endif\n#endif\n";
/// The variadic VPI functions, compiled with foreign code.
pub const VPI_SHIM_C: &str = include_str!("vpi_shim.c");

// object types, relations, properties and formats (`vpi_user.h`)
/// `vpiIntegerVar`
const VPI_INTEGER_VAR: c_int = 25;
/// `vpiIterator`
const VPI_ITERATOR: c_int = 27;
/// `vpiConstant`
const VPI_CONSTANT: c_int = 7;
/// `vpiOperation`
const VPI_OPERATION: c_int = 39;
/// `vpiSysFuncCall`
const VPI_SYS_FUNC_CALL: c_int = 56;
/// `vpiSysTaskCall`
const VPI_SYS_TASK_CALL: c_int = 57;
/// `vpiUserSystf`
const VPI_USER_SYSTF: c_int = 67;
/// `vpiSysTfCall`
const VPI_SYS_TF_CALL: c_int = 85;
/// `vpiArgument`
const VPI_ARGUMENT: c_int = 89;
/// `vpiFile`
const VPI_FILE: c_int = 5;
/// `vpiLineNo`
const VPI_LINE_NO: c_int = 6;
/// `vpiConstType`
const VPI_CONST_TYPE: c_int = 40;
/// `vpiDecConst`
const VPI_DEC_CONST: c_int = 1;
/// `vpiStringConst`
const VPI_STRING_CONST: c_int = 6;
/// `vpiFuncType` (`vpiSysFuncType`)
const VPI_FUNC_TYPE: c_int = 44;
/// `vpiUserDefn`
const VPI_USER_DEFN: c_int = 45;
/// `vpiSysTask` (`s_vpi_systf_data.type`)
const SYS_TASK: c_int = 1;
/// `vpiIntFunc`
const INT_FUNC: c_int = 1;
/// `vpiRealFunc`
const REAL_FUNC: c_int = 2;
/// `vpiTimeFunc`
const TIME_FUNC: c_int = 3;
/// `vpiSizedFunc`
const SIZED_FUNC: c_int = 4;
/// `vpiSizedSignedFunc`
const SIZED_SIGNED_FUNC: c_int = 5;
/// `vpiCallback`
const VPI_CALLBACK: c_int = 107;
/// `vpiLeftRange`
const VPI_LEFT_RANGE: c_int = 79;
/// `vpiRightRange`
const VPI_RIGHT_RANGE: c_int = 83;
/// `vpiSuppressTime`
const SUPPRESS_TIME: c_int = 3;
/// `cbValueChange`
const CB_VALUE_CHANGE: c_int = 1;
/// `cbAtStartOfSimTime`
const CB_AT_START_OF_SIM_TIME: c_int = 5;
/// `cbReadWriteSynch`
const CB_READ_WRITE_SYNCH: c_int = 6;
/// `cbReadOnlySynch`
const CB_READ_ONLY_SYNCH: c_int = 7;
/// `cbNextSimTime`
const CB_NEXT_SIM_TIME: c_int = 8;
/// `cbAfterDelay`
const CB_AFTER_DELAY: c_int = 9;
/// `cbEndOfCompile`
const CB_END_OF_COMPILE: c_int = 10;
/// `cbStartOfSimulation`
const CB_START_OF_SIMULATION: c_int = 11;
/// `cbEndOfSimulation`
const CB_END_OF_SIMULATION: c_int = 12;
/// `cbAtEndOfSimTime`
const CB_AT_END_OF_SIM_TIME: c_int = 31;
/// `vpiMemory`
const VPI_MEMORY: c_int = 29;
/// `vpiModule`
const VPI_MODULE: c_int = 32;
/// `vpiNamedEvent`
const VPI_NAMED_EVENT: c_int = 34;
/// `vpiNet`
const VPI_NET: c_int = 36;
/// `vpiNetBit`
const VPI_NET_BIT: c_int = 37;
/// `vpiRealVar`
const VPI_REAL_VAR: c_int = 47;
/// `vpiReg`
const VPI_REG: c_int = 48;
/// `vpiRegBit`
const VPI_REG_BIT: c_int = 49;
/// `vpiNetArray`
const VPI_NET_ARRAY: c_int = 114;
/// `vpiRegArray`
const VPI_REG_ARRAY: c_int = 116;
/// `vpiStringVar`
const VPI_STRING_VAR: c_int = 616;
/// `vpiTimeVar`
const VPI_TIME_VAR: c_int = 63;
/// `vpiLongIntVar`
const VPI_LONG_INT_VAR: c_int = 610;
/// `vpiShortIntVar`
const VPI_SHORT_INT_VAR: c_int = 611;
/// `vpiIntVar`
const VPI_INT_VAR: c_int = 612;
/// `vpiByteVar`
const VPI_BYTE_VAR: c_int = 614;
/// `vpiBitVar`
const VPI_BIT_VAR: c_int = 620;
/// `vpiPort`
const VPI_PORT: c_int = 44;
/// `vpiDirection`
const VPI_DIRECTION: c_int = 20;
/// `vpiPortIndex`
const VPI_PORT_INDEX: c_int = 29;
/// `vpiLowConn`
const VPI_LOW_CONN: c_int = 104;
/// `vpiInstance` (IEEE 1800-2017 37.10: modules, interfaces, programs, packages)
const VPI_INSTANCE: c_int = 745;
/// `vpiMemoryWord`
const VPI_MEMORY_WORD: c_int = 30;
/// `vpiPacked`
const VPI_PACKED: c_int = 630;
/// `vpiPackedArrayVar`
const VPI_PACKED_ARRAY_VAR: c_int = 623;
/// `vpiRange`
const VPI_RANGE: c_int = 115;
/// `vpiPackage`
const VPI_PACKAGE: c_int = 600;
/// `vpiNamedBegin`
const VPI_NAMED_BEGIN: c_int = 33;
/// `vpiGenScope`
const VPI_GEN_SCOPE: c_int = 134;
/// `vpiPartSelect`
const VPI_PART_SELECT: c_int = 42;
/// `vpiParameter`
const VPI_PARAMETER: c_int = 41;
/// `vpiLocalParam`
const VPI_LOCAL_PARAM: c_int = 70;
/// `vpiEnumVar`
const VPI_ENUM_VAR: c_int = 617;
/// `vpiStructVar`
const VPI_STRUCT_VAR: c_int = 618;
/// `vpiUnionVar`
const VPI_UNION_VAR: c_int = 619;
/// `vpiParent`
const VPI_PARENT: c_int = 81;
/// `vpiScope`
const VPI_SCOPE: c_int = 84;
/// `vpiInternalScope`
const VPI_INTERNAL_SCOPE: c_int = 92;
/// `vpiVariables`
const VPI_VARIABLES: c_int = 100;

/// `vpiUndefined`
const VPI_UNDEFINED: c_int = -1;
/// `vpiType`
const VPI_TYPE: c_int = 1;
/// `vpiName`
const VPI_NAME: c_int = 2;
/// `vpiFullName`
const VPI_FULL_NAME: c_int = 3;
/// `vpiSize`
const VPI_SIZE: c_int = 4;
/// `vpiTopModule`
const VPI_TOP_MODULE: c_int = 7;
/// `vpiDefName`
const VPI_DEF_NAME: c_int = 9;
/// `vpiTimeUnit`
const VPI_TIME_UNIT: c_int = 11;
/// `vpiTimePrecision`
const VPI_TIME_PRECISION: c_int = 12;
/// `vpiScalar`
const VPI_SCALAR: c_int = 17;
/// `vpiVector`
const VPI_VECTOR: c_int = 18;
/// `vpiArray`
const VPI_ARRAY: c_int = 28;
/// `vpiSigned`
const VPI_SIGNED: c_int = 65;

/// `vpiBinStrVal`
const BIN_STR: c_int = 1;
/// `vpiOctStrVal`
const OCT_STR: c_int = 2;
/// `vpiDecStrVal`
const DEC_STR: c_int = 3;
/// `vpiHexStrVal`
const HEX_STR: c_int = 4;
/// `vpiScalarVal`
const SCALAR: c_int = 5;
/// `vpiIntVal`
const INT: c_int = 6;
/// `vpiRealVal`
const REAL: c_int = 7;
/// `vpiStringVal`
const STRING: c_int = 8;
/// `vpiVectorVal`
const VECTOR: c_int = 9;
/// `vpiObjTypeVal`
const OBJ_TYPE: c_int = 12;
/// `vpiSuppressVal`
const SUPPRESS: c_int = 13;
/// `vpiShortIntVal`
const SHORT_INT: c_int = 14;
/// `vpiLongIntVal`
const LONG_INT: c_int = 15;

/// `vpiNoDelay`
const NO_DELAY: c_int = 1;
/// `vpiInertialDelay`
const INERTIAL: c_int = 2;
/// `vpiTransportDelay`
const TRANSPORT: c_int = 3;
/// `vpiPureTransportDelay`
const PURE_TRANSPORT: c_int = 4;
/// `vpiForceFlag`
const FORCE: c_int = 5;
/// `vpiReleaseFlag`
const RELEASE: c_int = 6;
/// `vpiReturnEvent`
const RETURN_EVENT: c_int = 0x1000;

/// `vpiScaledRealTime`
const SCALED_REAL_TIME: c_int = 1;
/// `vpiSimTime`
const SIM_TIME: c_int = 2;

/// `vpiStop`
const STOP: c_int = 66;
/// `vpiFinish`
const FINISH: c_int = 67;

/// `vpiError`
const ERROR: c_int = 3;

/// `s_vpi_time`.
#[repr(C)]
pub struct VpiTime {
    /// vpiScaledRealTime, vpiSimTime or vpiSuppressTime
    pub ty: c_int,
    /// the high 32 bits of a simulation time
    pub high: c_uint,
    /// the low 32 bits
    pub low: c_uint,
    /// a scaled real time
    pub real: c_double,
}

/// `s_vpi_vecval`: 32 bits of a 4-state value.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct VpiVecval {
    /// the value bits (x and z: 0 and 1 with `bval` 1)
    pub aval: c_uint,
    /// the unknown bits
    pub bval: c_uint,
}

/// `s_vpi_value`.
#[repr(C)]
pub struct VpiValue {
    /// the format (vpiBinStrVal, ...)
    pub format: c_int,
    /// the value as the format says
    pub value: VpiValueU,
}

/// The value of `s_vpi_value`.
#[repr(C)]
#[derive(Clone, Copy)]
pub union VpiValueU {
    /// a string format's text
    pub str: *mut c_char,
    /// vpiScalarVal, vpiIntVal (and the short and long ones' low bits)
    pub integer: c_int,
    /// vpiRealVal
    pub real: c_double,
    /// vpiVectorVal
    pub vector: *mut VpiVecval,
    /// a 64-bit integer (vpiLongIntVal)
    pub long: i64,
}

/// `s_vpi_vlog_info`.
#[repr(C)]
pub struct VpiVlogInfo {
    /// the number of command-line arguments
    pub argc: c_int,
    /// the arguments
    pub argv: *mut *mut c_char,
    /// the simulator's name
    pub product: *mut c_char,
    /// its version
    pub version: *mut c_char,
}

/// `s_vpi_error_info`.
#[repr(C)]
pub struct VpiErrorInfo {
    /// when it happened (vpiRun)
    pub state: c_int,
    /// how bad (vpiError)
    pub level: c_int,
    /// what
    pub message: *mut c_char,
    /// the simulator's name
    pub product: *mut c_char,
    /// an error code (none)
    pub code: *mut c_char,
    /// the file (none)
    pub file: *mut c_char,
    /// the line (0)
    pub line: c_int,
}

/// What a `vpiHandle` points at.
enum Obj {
    /// an instance or top module, by its hierarchical name
    Scope(String),
    /// a net or variable (or array of them)
    Sig {
        /// the signal
        sig: u32,
        /// the name it was found by
        name: String,
    },
    /// an element of an array
    Word {
        /// the array
        sig: u32,
        /// the element in memory
        elem: u32,
        /// the name it was found by (`a[3]`)
        name: String,
    },
    /// a bit or part select of a vector or of an array element
    Bit {
        /// the vector or array
        sig: u32,
        /// the element (None: a vector)
        elem: Option<u32>,
        /// the (lowest) bit, from bit 0
        pos: u32,
        /// the number of bits (1: a bit)
        w: u32,
        /// the number of packed dimensions it selects in (0: a bit or a part select); fewer
        /// than the vector has: a packed subarray (`v[1]` of `logic [1:0][3:0] v`)
        dim: u32,
        /// the name it was found by (`v[3]`)
        name: String,
    },
    /// a subarray of a multi-dimensional array (`a[1]` of `a[0:1][0:3]`)
    Sub {
        /// the array
        sig: u32,
        /// its first element in memory
        first: u32,
        /// the number of the array's dimensions its name indexes
        dim: u32,
        /// the name it was found by (`a[1]`)
        name: String,
    },
    /// an unpacked dimension of an array (vpiRange): its left and right bounds
    Range(i64, i64),
    /// the objects `vpi_scan` gives
    Iter(VecDeque<*mut Obj>),
    /// an integer constant (a bound of a declared range)
    Const(i64),
    /// a call of a VPI system task or function (in the program's code)
    Call(*const VpiCall),
    /// argument `.1` of a call, when it is no signal
    Arg(*const VpiCall, usize),
    /// a registered system task or function (its index in `SYSTFS`)
    Systf(u32),
    /// a parameter (`Program::params`)
    Param(u32),
    /// a port (`Program::vpi_ports`)
    Port(u32),
    /// a registered callback (its key in `CBS`)
    Cb(u32),
}

/// An argument of a call of a VPI system task or function.
#[derive(Clone, Debug)]
pub enum VpiArg {
    /// left out (`$f(a, , b)`)
    Empty,
    /// a string literal
    Lit(String),
    /// a signal named whole: the routine may read and write it
    Sig(u32),
    /// an integral value
    Val {
        /// its slot
        s: u32,
        /// its width
        w: u32,
        /// signed
        signed: bool,
    },
    /// a real value
    Real {
        /// its slot
        s: u32,
    },
    /// a `string` value
    SVar {
        /// its slot
        s: u32,
    },
}

/// The result of a call of a VPI system function.
#[derive(Clone, Copy, Debug)]
pub struct VpiRet {
    /// where it goes
    pub slot: u32,
    /// its width
    pub width: u32,
    /// signed
    pub signed: bool,
    /// a real
    pub real: bool,
}

/// A call of a system task or function foreign code registered (`vpi_register_systf`).
#[derive(Clone, Debug)]
pub struct VpiCall {
    /// the registration (`SYSTFS`)
    pub key: u32,
    /// the call in the source (`next_site`): what `vpi_put_userdata` keys on
    pub site: u32,
    /// its name (`$hello`)
    pub name: String,
    /// the arguments
    pub args: Vec<VpiArg>,
    /// the result of a function (None: called as a task)
    pub ret: Option<VpiRet>,
    /// the scope of the call
    pub scope: String,
    /// "file:line" of the call
    pub loc: String,
}

/// `s_vpi_systf_data`
#[repr(C)]
pub struct SystfData {
    /// vpiSysTask or vpiSysFunc
    pub ty: c_int,
    /// a function's result: vpiIntFunc, vpiRealFunc, vpiTimeFunc, vpiSized(Signed)Func
    pub sysfunctype: c_int,
    /// its name, with the `$`
    pub tfname: *mut c_char,
    /// called for each call
    pub calltf: Option<unsafe extern "C" fn(*mut c_char) -> c_int>,
    /// called once per call in the design, before the simulation
    pub compiletf: Option<unsafe extern "C" fn(*mut c_char) -> c_int>,
    /// a sized function's width
    pub sizetf: Option<unsafe extern "C" fn(*mut c_char) -> c_int>,
    /// the user's data, given to the routines
    pub user_data: *mut c_char,
}

/// A registered system task or function.
struct Systf {
    /// its name, with the `$`
    name: CString,
    /// vpiSysTask or vpiSysFunc
    ty: c_int,
    /// a function's result type
    functype: c_int,
    /// the routines
    calltf: Option<unsafe extern "C" fn(*mut c_char) -> c_int>,
    /// (see `SystfData`)
    compiletf: Option<unsafe extern "C" fn(*mut c_char) -> c_int>,
    /// (see `SystfData`)
    sizetf: Option<unsafe extern "C" fn(*mut c_char) -> c_int>,
    /// the user's data
    user_data: *mut c_char,
}

/// The registered system tasks and functions; the user data of calls (by site); the
/// callbacks registered before the simulator existed (key, when, delay).
#[derive(Default)]
struct Registry {
    /// (see the type)
    systfs: Vec<Systf>,
    /// (see the type)
    userdata: std::collections::HashMap<usize, usize>,
    /// (see the type)
    pending: Vec<(u32, VpiWhen, u64)>,
}

// SAFETY: as `Cbs`
unsafe impl Send for Registry {}

/// (see `Registry`)
static REGISTRY: std::sync::Mutex<Option<Registry>> = std::sync::Mutex::new(None);

/// `f` on the registry.
fn registry<R>(f: impl FnOnce(&mut Registry) -> R) -> R {
    let mut g = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(Default::default))
}

/// What the compiler needs of a registered system task or function.
#[derive(Clone, Copy, Debug)]
pub struct SystfInfo {
    /// its key (`VpiCall::key`)
    pub key: u32,
    /// a function: its result's width, signedness, and whether it is a real
    pub func: Option<(u32, bool, bool)>,
}

/// The system task or function `name` foreign code registered, if any (a sized function's
/// sizetf is called here).
pub fn systf(name: &str) -> Option<SystfInfo> {
    let (key, ty, functype, sizetf, user) = registry(|r| {
        r.systfs.iter().enumerate().rev().find(|(_, t)| t.name.as_bytes() == name.as_bytes()).map(|(k, t)| (k as u32, t.ty, t.functype, t.sizetf, t.user_data))
    })?;
    if ty == SYS_TASK {
        return Some(SystfInfo { key, func: None });
    }
    let sized = |signed| {
        // SAFETY: the routine foreign code registered for this
        let w = sizetf.map_or(32, |f| unsafe { f(user) });
        (w.clamp(1, 1 << 20) as u32, signed, false)
    };
    let f = match functype {
        REAL_FUNC => (64, false, true),
        TIME_FUNC => (64, false, false),
        SIZED_FUNC => sized(false),
        SIZED_SIGNED_FUNC => sized(true),
        _ => (32, true, false),
    };
    Some(SystfInfo { key, func: Some(f) })
}

/// A new call site id (`VpiCall::site`).
pub fn next_site() -> u32 {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The words of a plane of a `w`-bit value.
fn nwords(w: u32) -> usize {
    w.div_ceil(64).max(1) as usize
}

/// The call foreign code runs in (`vpi_handle(vpiSysTfCall, NULL)`; null: none).
static CURRENT: std::sync::atomic::AtomicPtr<VpiCall> = std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());

/// Run routine `f` of the registration of `c` as call `c`.
fn run_as(c: &VpiCall, f: impl FnOnce(&Systf) -> Option<unsafe extern "C" fn(*mut c_char) -> c_int>) {
    let Some((rtn, user)) = registry(|r| r.systfs.get(c.key as usize).and_then(|t| f(t).map(|x| (x, t.user_data)))) else { return };
    let prev = CURRENT.swap(c as *const VpiCall as *mut VpiCall, Ordering::SeqCst);
    clear_error();
    // SAFETY: the routine foreign code registered for this
    unsafe { rtn(user) };
    CURRENT.store(prev, Ordering::SeqCst);
}

/// Call `c`'s calltf (the simulator's `vpi_systf`).
pub(crate) fn call(c: &VpiCall) {
    run_as(c, |t| t.calltf);
}

/// Call `c`'s compiletf (before the simulation starts).
pub(crate) fn compile(c: &VpiCall) {
    run_as(c, |t| t.compiletf);
}

/// The callbacks registered before the simulator existed.
pub(crate) fn take_pending() -> Vec<(u32, VpiWhen, u64)> {
    registry(|r| std::mem::take(&mut r.pending))
}

/// Register a system task or function (IEEE 1800-2017 38.37), to be called by its name
/// in the design: from a startup routine, before the design is compiled.
///
/// # Safety
/// `d` must be a valid `s_vpi_systf_data`.
#[no_mangle]
pub unsafe extern "C" fn vpi_register_systf(d: *const SystfData) -> *mut c_void {
    clear_error();
    // SAFETY: (the caller's)
    let Some(d) = (unsafe { d.as_ref() }) else { return std::ptr::null_mut() };
    if d.tfname.is_null() {
        error("vpi_register_systf: no name");
        return std::ptr::null_mut();
    }
    // SAFETY: (the caller's)
    let name = unsafe { CStr::from_ptr(d.tfname) }.to_owned();
    if !name.as_bytes().starts_with(b"$") {
        error("vpi_register_systf: the name must start with $");
        return std::ptr::null_mut();
    }
    let key = registry(|r| {
        r.systfs.push(Systf { name, ty: d.ty, functype: d.sysfunctype, calltf: d.calltf, compiletf: d.compiletf, sizetf: d.sizetf, user_data: d.user_data });
        r.systfs.len() as u32 - 1
    });
    handle(Obj::Systf(key))
}

/// The registration of system task or function `h` (or of a call's) into `d`.
///
/// # Safety
/// `h` must be a handle, `d` a valid `s_vpi_systf_data`.
#[no_mangle]
pub unsafe extern "C" fn vpi_get_systf_info(h: *const c_void, d: *mut SystfData) {
    clear_error();
    // SAFETY: (the caller's)
    let key = match unsafe { obj(h) } {
        Some(Obj::Systf(k)) => *k,
        // SAFETY: a call in the program's code
        Some(Obj::Call(c)) => unsafe { (**c).key },
        _ => return,
    };
    // SAFETY: (the caller's)
    let Some(d) = (unsafe { d.as_mut() }) else { return };
    registry(|r| {
        if let Some(t) = r.systfs.get(key as usize) {
            d.ty = t.ty;
            d.sysfunctype = t.functype;
            d.tfname = t.name.as_ptr() as *mut c_char;
            d.calltf = t.calltf;
            d.compiletf = t.compiletf;
            d.sizetf = t.sizetf;
            d.user_data = t.user_data;
        }
    });
}

/// Keep `data` with call `h` (`vpi_get_userdata`).
///
/// # Safety
/// `h` must be a handle.
#[no_mangle]
pub unsafe extern "C" fn vpi_put_userdata(h: *const c_void, data: *mut c_void) -> c_int {
    clear_error();
    // SAFETY: (the caller's)
    let Some(Obj::Call(c)) = (unsafe { obj(h) }) else {
        error("vpi_put_userdata: not a system task or function call");
        return 0;
    };
    // SAFETY: a call in the program's code
    let c = unsafe { (**c).site } as usize;
    registry(|r| r.userdata.insert(c, data as usize));
    1
}

/// The data `vpi_put_userdata` kept with call `h` (null: none).
///
/// # Safety
/// `h` must be a handle.
#[no_mangle]
pub unsafe extern "C" fn vpi_get_userdata(h: *const c_void) -> *mut c_void {
    clear_error();
    // SAFETY: (the caller's)
    let Some(Obj::Call(c)) = (unsafe { obj(h) }) else { return std::ptr::null_mut() };
    // SAFETY: a call in the program's code
    let c = unsafe { (**c).site } as usize;
    registry(|r| r.userdata.get(&c).copied().unwrap_or(0)) as *mut c_void
}

/// `s_cb_data`: a callback's reason, routine, object and what it is given.
#[repr(C)]
pub struct CbData {
    /// cbValueChange, cbAfterDelay, ...
    pub reason: c_int,
    /// the routine
    pub cb_rtn: Option<unsafe extern "C" fn(*mut CbData) -> c_int>,
    /// the object (cbValueChange)
    pub obj: *mut c_void,
    /// the delay (when registered), the time and its format (when called)
    pub time: *mut VpiTime,
    /// the value format (when registered), the new value (when called)
    pub value: *mut VpiValue,
    /// (the index of a changed array element: not given)
    pub index: c_int,
    /// the user's data, given back
    pub user_data: *mut c_char,
}

/// A registered callback.
struct Cb {
    /// its reason (cbValueChange, ...)
    reason: c_int,
    /// the routine
    rtn: unsafe extern "C" fn(*mut CbData) -> c_int,
    /// its own handle of the object the routine gets (null: none)
    obj: *mut c_void,
    /// the time format the routine gets (vpiSuppressTime: none)
    time: c_int,
    /// the value format the routine gets (vpiSuppressVal: none)
    format: c_int,
    /// the user's data
    user_data: *mut c_char,
    /// cbValueChange: the object's value when last seen
    last: Vec<u64>,
    /// the handle `vpi_register_cb` gave for it
    handle: *mut c_void,
}

/// The registered callbacks, by key, the next key, and the handles of callbacks that ended,
/// for new ones: callback handles belong to the simulator (releasing one does nothing), so
/// that one-shot callbacks, whose handles nobody releases, do not pile up.
struct Cbs(std::collections::HashMap<u32, Cb>, u32, Vec<usize>);

// SAFETY: the pointers are foreign code's, used only on the thread that runs it while the
// simulator waits (as all of VPI)
unsafe impl Send for Cbs {}

/// The registered callbacks.
static CBS: std::sync::Mutex<Option<Cbs>> = std::sync::Mutex::new(None);

/// `f` on the registered callbacks.
fn cbs<R>(f: impl FnOnce(&mut Cbs) -> R) -> R {
    let mut g = CBS.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(|| Cbs(Default::default(), 1, Vec::new())))
}

/// A new handle for `o`.
fn handle(o: Obj) -> *mut c_void {
    Box::into_raw(Box::new(o)) as *mut c_void
}

/// The object of handle `h` (None for null).
///
/// # Safety
/// `h` must be null or a handle this module gave and foreign code has not released.
unsafe fn obj<'x>(h: *const c_void) -> Option<&'x mut Obj> {
    // SAFETY: (the caller's)
    (!h.is_null()).then(|| unsafe { &mut *(h as *mut Obj) })
}

thread_local! {
    /// The error of the last VPI call (level, message).
    static LAST_ERROR: RefCell<Option<(c_int, CString)>> = const { RefCell::new(None) };
    /// The texts `vpi_get_str` and string values gave, the latest last (each valid for
    /// the next `TEXTS` calls that give text).
    static TEXT: RefCell<VecDeque<CString>> = const { RefCell::new(VecDeque::new()) };
    /// The chunks a vpiVectorVal value gives (valid until the next call).
    static VECTOR_BUF: RefCell<Vec<VpiVecval>> = const { RefCell::new(Vec::new()) };
}

/// Start a VPI call: no error yet.
fn clear_error() {
    LAST_ERROR.with(|e| *e.borrow_mut() = None);
}

/// The call fails with `msg` (`vpi_chk_error`).
fn error(msg: impl Into<String>) {
    let m = CString::new(msg.into()).unwrap_or_default();
    LAST_ERROR.with(|e| *e.borrow_mut() = Some((ERROR, m)));
}

/// How many texts stay valid (several `vpi_get_str` results in one `printf`).
const TEXTS: usize = 64;

/// `s` as the text a call gives (valid for the next `TEXTS` such calls).
fn text(s: &[u8]) -> *mut c_char {
    let end = s.iter().position(|&b| b == 0).unwrap_or(s.len());
    let c = CString::new(&s[..end]).unwrap_or_default();
    TEXT.with(|t| {
        let mut t = t.borrow_mut();
        if t.len() == TEXTS {
            t.pop_front();
        }
        // (the text does not move when the queue does: it lives on the heap)
        let p = c.as_ptr() as *mut c_char;
        t.push_back(c);
        p
    })
}

/// The simulator, or an error for a call outside foreign code it runs.
fn sim<'x>() -> Option<&'x mut Sim> {
    // SAFETY: VPI is called by foreign code the simulator runs (`vpi_sim`)
    let s = unsafe { vpi_sim() };
    if s.is_none() {
        error("VPI is available only to foreign code the simulator runs (DPI-C calls, callbacks, startup routines)");
    }
    s
}

/// The last component of a hierarchical name.
fn leaf(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

/// The full name and the name of a net or variable (or of an element or select of one)
/// that `name` names, when its identifier is an escaped one (`\a.b `, 5.6.1): with the
/// backslash and the ending space, as declared.
fn escaped_names(s: &Sim, o: &Obj, name: &str) -> Option<(String, String)> {
    let (Obj::Sig { sig, .. } | Obj::Word { sig, .. } | Obj::Bit { sig, .. } | Obj::Sub { sig, .. }) = *o else { return None };
    let id = s.vpi_escaped(sig)?;
    let base = &s.vpi_info(sig).name;
    let suffix = name.strip_prefix(base.as_str())?;
    let scope = &base[..base.len() - id.len()];
    let local = format!("\\{id} {suffix}");
    Some((format!("{scope}{local}"), local))
}

/// `name` with its escaped identifiers (`\a.b `) as the simulator names them (`a.b`).
fn unescape(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut rest = name;
    while let Some(i) = rest.find('\\') {
        // (a backslash that starts a component)
        if i > 0 && !rest[..i].ends_with('.') {
            out.push_str(&rest[..=i]);
            rest = &rest[i + 1..];
            continue;
        }
        out.push_str(&rest[..i]);
        let id = &rest[i + 1..];
        let end = id.find(' ').unwrap_or(id.len());
        out.push_str(&id[..end]);
        rest = id.get(end + 1..).unwrap_or("");
    }
    out.push_str(rest);
    out
}

/// The instance `name` is in: its prefix that is a scope (None at the top).
fn parent_scope(s: &Sim, name: &str) -> Option<String> {
    let mut n = name;
    while let Some((p, _)) = n.rsplit_once('.') {
        if s.vpi_is_scope(p) {
            return Some(p.to_string());
        }
        n = p;
    }
    None
}

/// The VPI type of scope `name`: vpiModule, vpiPackage, vpiGenScope or vpiNamedBegin.
fn scope_type(s: &Sim, name: &str) -> c_int {
    if s.vpi_is_package(name) {
        return VPI_PACKAGE;
    }
    match s.vpi_block(name) {
        Some(true) => VPI_GEN_SCOPE,
        Some(false) => VPI_NAMED_BEGIN,
        None => VPI_MODULE,
    }
}

/// The object named `name` (a full hierarchical name).
fn find(s: &mut Sim, name: &str) -> Option<Obj> {
    if let Some(sig) = s.vpi_signal(name) {
        return Some(Obj::Sig { sig, name: name.to_string() });
    }
    if s.vpi_is_scope(name) {
        return Some(Obj::Scope(name.to_string()));
    }
    if let Some(k) = s.vpi_param_named(name) {
        return Some(Obj::Param(k));
    }
    // a name in a package: `pkg::name`
    if let Some((p, n)) = name.split_once("::") {
        if let Some(k) = s.vpi_param_named(&format!("{p}.{n}")) {
            return Some(Obj::Param(k));
        }
        if let Some(sig) = s.vpi_signal(&format!("{p}.{n}")) {
            return Some(Obj::Sig { sig, name: name.to_string() });
        }
    }
    // an element of an array, or a bit of a vector or element: `name[index]`
    let base = name.strip_suffix(']')?;
    let (base, ix) = base.rsplit_once('[')?;
    if let Some((a, b)) = ix.split_once(':') {
        let (a, b): (i64, i64) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
        return match find(s, base)? {
            Obj::Sig { sig, .. } if s.vpi_info(sig).depth == 0 => part(s, sig, None, a, b, name),
            Obj::Word { sig, elem, .. } => part(s, sig, Some(elem), a, b, name),
            _ => None,
        };
    }
    let index: i64 = ix.trim().parse().ok()?;
    match find(s, base)? {
        Obj::Sig { sig, .. } if s.vpi_info(sig).depth > 0 => index_into(s, sig, 0, 0, index, name),
        Obj::Sub { sig, first, dim, .. } => index_into(s, sig, first, dim, index, name),
        Obj::Sig { sig, .. } if s.vpi_packed(sig).len() > 1 => packed_into(s, sig, None, 0, s.vpi_info(sig).width, 0, index, name),
        Obj::Word { sig, elem, .. } if s.vpi_packed(sig).len() > 1 => packed_into(s, sig, Some(elem), 0, s.vpi_info(sig).width, 0, index, name),
        Obj::Bit { sig, elem, pos, w, dim, .. } if dim > 0 && (dim as usize) < s.vpi_packed(sig).len() => packed_into(s, sig, elem, pos, w, dim, index, name),
        Obj::Sig { sig, .. } => bit(s, sig, None, index, name),
        Obj::Word { sig, elem, .. } => bit(s, sig, Some(elem), index, name),
        _ => None,
    }
}

/// Element or subarray `index` (as declared) of the subarray of array `sig` whose first
/// element is `first` and whose name indexes its first `dim` dimensions.
fn index_into(s: &Sim, sig: u32, first: u32, dim: u32, index: i64, name: &str) -> Option<Obj> {
    let d = s.vpi_dims(sig);
    let &(l, r) = d.get(dim as usize)?;
    if index < l.min(r) || index > l.max(r) {
        return None;
    }
    let stride: u64 = d[dim as usize + 1..].iter().map(|&(l, r)| l.abs_diff(r) + 1).product();
    let at = first + ((index - l.min(r)) as u64 * stride) as u32;
    Some(if dim as usize + 1 == d.len() {
        Obj::Word { sig, elem: at, name: name.to_string() }
    } else {
        Obj::Sub { sig, first: at, dim: dim + 1, name: name.to_string() }
    })
}

/// Element `index` (as declared) of packed dimension `dim` of the bits `pos`.. (`w` of
/// them) of vector `sig` (element `elem` of an array) that select in its first `dim`
/// packed dimensions: a packed subarray, or a bit in the last dimension.
#[allow(clippy::too_many_arguments)]
fn packed_into(s: &Sim, sig: u32, elem: Option<u32>, pos: u32, w: u32, dim: u32, index: i64, name: &str) -> Option<Obj> {
    let d = s.vpi_packed(sig);
    let &(l, r) = d.get(dim as usize)?;
    if index < l.min(r) || index > l.max(r) {
        return None;
    }
    // (the element at the right bound holds the lowest bits)
    let ew = w / (l.abs_diff(r) as u32 + 1);
    Some(Obj::Bit { sig, elem, pos: pos + index.abs_diff(r) as u32 * ew, w: ew, dim: dim + 1, name: name.to_string() })
}

/// The packed dimensions a select or vector still has: from dimension `dim` on (a packed
/// subarray's), or all of a vector's; those of a packed array of structs or unions end
/// before the element's bits.
fn packed_left(s: &Sim, o: &Obj) -> Vec<(i64, i64)> {
    let (sig, from) = match *o {
        Obj::Bit { sig, dim, .. } if dim > 0 => (sig, dim as usize),
        Obj::Sig { sig, .. } if s.vpi_info(sig).depth == 0 => (sig, 0),
        Obj::Word { sig, .. } => (sig, 0),
        _ => return Vec::new(),
    };
    let mut d = s.vpi_packed(sig);
    if struct_type(s, sig).is_some() {
        d.pop();
    }
    d.into_iter().skip(from).collect()
}

/// vpiStructVar or vpiUnionVar for a variable of (a packed array of) packed structs or
/// unions.
fn struct_type(s: &Sim, sig: u32) -> Option<c_int> {
    let t = s.vpi_info(sig).vpi_type as c_int;
    matches!(t, VPI_STRUCT_VAR | VPI_UNION_VAR).then_some(t)
}

/// Signal `sig` is an array (not an element of one, `elem`).
fn i_array(s: &Sim, sig: u32, elem: bool) -> bool {
    s.vpi_info(sig).depth > 0 && !elem
}

/// The VPI type of vector `sig` (or of its packed subarray that selects in its first `dim`
/// packed dimensions) when it is a packed array of structs or unions (vpiPackedArrayVar),
/// or one of their elements.
fn packed_struct_type(s: &Sim, sig: u32, dim: usize) -> Option<c_int> {
    let t = struct_type(s, sig)?;
    let n = s.vpi_packed(sig).len();
    match () {
        _ if n > 1 && dim + 1 < n => Some(VPI_PACKED_ARRAY_VAR),
        _ if dim + 1 == n => Some(t),
        _ => None,
    }
}

/// The ranges of the dimensions of array `sig` from dimension `dim` on.
fn ranges(s: &Sim, sig: u32, dim: u32) -> Vec<(i64, i64)> {
    s.vpi_dims(sig).into_iter().skip(dim as usize).collect()
}

/// Bit `index` (as declared) of vector `sig` (element `elem` of an array).
fn bit(s: &Sim, sig: u32, elem: Option<u32>, index: i64, name: &str) -> Option<Obj> {
    let i = s.vpi_info(sig);
    let pos = if i.msb >= i.lsb { index - i.lsb } else { i.lsb - index };
    (pos >= 0 && pos < i.width as i64 && !i.real && !i.string).then(|| Obj::Bit { sig, elem, pos: pos as u32, w: 1, dim: 0, name: name.to_string() })
}

/// Part select `[a:b]` (indices as declared, either order) of vector `sig` (element `elem`).
fn part(s: &Sim, sig: u32, elem: Option<u32>, a: i64, b: i64, name: &str) -> Option<Obj> {
    let (Obj::Bit { pos: pa, .. }, Obj::Bit { pos: pb, .. }) = (bit(s, sig, elem, a, name)?, bit(s, sig, elem, b, name)?) else { return None };
    Some(Obj::Bit { sig, elem, pos: pa.min(pb), w: pa.abs_diff(pb) + 1, dim: 0, name: name.to_string() })
}

/// The object named `name`, in scope `scope` or from the top.
///
/// # Safety
/// `name` must be a NUL-terminated string; `scope` null or a handle.
#[no_mangle]
pub unsafe extern "C" fn vpi_handle_by_name(name: *const c_char, scope: *const c_void) -> *mut c_void {
    clear_error();
    let Some(s) = sim() else { return std::ptr::null_mut() };
    if name.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: (the caller's)
    let n = unescape(&unsafe { CStr::from_ptr(name) }.to_string_lossy());
    // SAFETY: (the caller's)
    let within = match unsafe { obj(scope) } {
        Some(Obj::Scope(sc)) => Some(format!("{sc}.{n}")),
        _ => None,
    };
    match within.and_then(|w| find(s, &w)).or_else(|| find(s, &n)) {
        Some(o) => handle(o),
        None => std::ptr::null_mut(),
    }
}

/// Element (or bit) `index` of array (or vector) `h`.
///
/// # Safety
/// `h` must be null or a handle.
#[no_mangle]
pub unsafe extern "C" fn vpi_handle_by_index(h: *const c_void, index: c_int) -> *mut c_void {
    clear_error();
    let Some(s) = sim() else { return std::ptr::null_mut() };
    // SAFETY: (the caller's)
    let name = match unsafe { obj(h) } {
        Some(Obj::Sig { name, .. } | Obj::Word { name, .. } | Obj::Sub { name, .. } | Obj::Bit { name, .. }) => format!("{name}[{index}]"),
        _ => return std::ptr::null_mut(),
    };
    find(s, &name).map_or(std::ptr::null_mut(), handle)
}

/// The object related to `h` by `ty`: its scope or module (vpiScope, vpiModule), or the
/// array or vector of an element or bit (vpiParent).
///
/// # Safety
/// `h` must be null or a handle.
#[no_mangle]
pub unsafe extern "C" fn vpi_handle(ty: c_int, h: *const c_void) -> *mut c_void {
    clear_error();
    let Some(s) = sim() else { return std::ptr::null_mut() };
    if ty == VPI_SYS_TF_CALL && h.is_null() {
        let c = CURRENT.load(Ordering::SeqCst);
        return if c.is_null() { std::ptr::null_mut() } else { handle(Obj::Call(c)) };
    }
    // SAFETY: (the caller's)
    let Some(o) = (unsafe { obj(h) }) else { return std::ptr::null_mut() };
    if let Obj::Call(c) = o {
        // SAFETY: a call in the program's code
        let c = unsafe { &**c };
        return match ty {
            VPI_SCOPE => handle(Obj::Scope(c.scope.clone())),
            VPI_USER_SYSTF => handle(Obj::Systf(c.key)),
            _ => {
                error(format!("vpi_handle: relation {ty} of a call is not supported"));
                std::ptr::null_mut()
            }
        };
    }
    // (the bounds of an unpacked dimension: of a range, or the first of an array's)
    let bounds = match o {
        Obj::Range(l, r) => Some((*l, *r)),
        Obj::Sub { sig, dim, .. } => ranges(s, *sig, *dim).first().copied(),
        Obj::Sig { sig, .. } if s.vpi_info(*sig).depth > 0 => ranges(s, *sig, 0).first().copied(),
        // (a packed subarray, or a vector of several packed dimensions: the first)
        Obj::Bit { dim, .. } if *dim > 0 => packed_left(s, o).first().copied(),
        Obj::Sig { sig, .. } | Obj::Word { sig, .. } if s.vpi_packed(*sig).len() > 1 => packed_left(s, o).first().copied(),
        _ => None,
    };
    if let (VPI_LEFT_RANGE | VPI_RIGHT_RANGE, Some((l, r))) = (ty, bounds) {
        return handle(Obj::Const(if ty == VPI_LEFT_RANGE { l } else { r }));
    }
    let name = match o {
        Obj::Scope(n) | Obj::Sig { name: n, .. } | Obj::Word { name: n, .. } | Obj::Bit { name: n, .. } | Obj::Sub { name: n, .. } => n.clone(),
        Obj::Param(k) => s.vpi_param(*k).name.clone(),
        Obj::Port(k) => {
            let p = s.vpi_port(*k);
            if ty == VPI_LOW_CONN {
                return p.sig.map_or(std::ptr::null_mut(), |sig| handle(Obj::Sig { sig, name: format!("{}.{}", p.scope, p.name) }));
            }
            format!("{}.{}", p.scope, p.name)
        }
        _ => return std::ptr::null_mut(),
    };
    match (ty, &*o) {
        (VPI_LEFT_RANGE | VPI_RIGHT_RANGE, Obj::Sig { sig, .. } | Obj::Word { sig, .. }) => {
            let i = s.vpi_info(*sig);
            if i.real || i.string || i.event || (i.depth > 0 && matches!(o, Obj::Sig { .. })) {
                return std::ptr::null_mut();
            }
            handle(Obj::Const(if ty == VPI_LEFT_RANGE { i.msb } else { i.lsb }))
        }
        // (an element, subarray or select: what its name selects in)
        (VPI_PARENT, Obj::Word { .. } | Obj::Bit { .. } | Obj::Sub { .. }) => {
            let base = name.rsplit_once('[').map_or(name.as_str(), |x| x.0);
            find(s, base).map_or(std::ptr::null_mut(), handle)
        }
        (VPI_MODULE, _) => {
            // (the module instance around it, through generate and named blocks)
            let mut p = parent_scope(s, &name);
            while let Some(n) = p.as_deref().filter(|n| scope_type(s, n) != VPI_MODULE) {
                p = parent_scope(s, n);
            }
            p.map_or(std::ptr::null_mut(), |p| handle(Obj::Scope(p)))
        }
        (VPI_SCOPE | VPI_PARENT, _) => parent_scope(s, &name).map_or(std::ptr::null_mut(), |p| handle(Obj::Scope(p))),
        _ => {
            error(format!("vpi_handle: relation {ty} is not supported"));
            std::ptr::null_mut()
        }
    }
}

/// The VPI type of signal `sig` (an array of them: `array`; an element: `elem`).
fn sig_type(s: &Sim, sig: u32, elem: bool) -> c_int {
    let i = s.vpi_info(sig);
    let net = i.kind == SigKind::Wire;
    if i.depth > 0 && !elem {
        return if net { VPI_NET_ARRAY } else { VPI_REG_ARRAY };
    }
    match () {
        _ if net => VPI_NET,
        _ if i.vpi_type != 0 => i.vpi_type as c_int,
        _ if i.real => VPI_REAL_VAR,
        _ if i.string => VPI_STRING_VAR,
        _ if i.event => VPI_NAMED_EVENT,
        _ if i.kind == SigKind::Integer => VPI_INTEGER_VAR,
        _ => VPI_REG,
    }
}

/// An iterator over the objects of type `ty` in scope `h` (the top modules for a null
/// `h` and vpiModule, the top modules and the packages for vpiInstance); null when there
/// are none.
///
/// # Safety
/// `h` must be null or a handle.
#[no_mangle]
pub unsafe extern "C" fn vpi_iterate(ty: c_int, h: *const c_void) -> *mut c_void {
    clear_error();
    let Some(s) = sim() else { return std::ptr::null_mut() };
    // SAFETY: (the caller's)
    let scope = match unsafe { obj(h) } {
        None => None,
        Some(Obj::Scope(n)) => Some(n.clone()),
        Some(Obj::Call(c)) if ty == VPI_ARGUMENT => {
            let c = *c;
            // SAFETY: a call in the program's code
            let args = unsafe { &(*c).args };
            if args.is_empty() {
                return std::ptr::null_mut();
            }
            let items = args
                .iter()
                .enumerate()
                .map(|(k, a)| match a {
                    VpiArg::Sig(sig) => handle(Obj::Sig { sig: *sig, name: s.vpi_info(*sig).name.clone() }) as *mut Obj,
                    _ => handle(Obj::Arg(c, k)) as *mut Obj,
                })
                .collect();
            return handle(Obj::Iter(items));
        }
        // the unpacked dimensions of an array or subarray
        Some(Obj::Sig { sig, .. }) if ty == VPI_RANGE && s.vpi_info(*sig).depth > 0 => {
            return iter(ranges(s, *sig, 0).into_iter().map(|(l, r)| Obj::Range(l, r)).collect());
        }
        Some(Obj::Sub { sig, dim, .. }) if ty == VPI_RANGE => return iter(ranges(s, *sig, *dim).into_iter().map(|(l, r)| Obj::Range(l, r)).collect()),
        // the packed dimensions of a vector or packed subarray
        Some(o @ (Obj::Sig { .. } | Obj::Word { .. } | Obj::Bit { .. })) if ty == VPI_RANGE => {
            let vector = match o {
                Obj::Sig { sig, .. } | Obj::Word { sig, .. } => {
                    let i = s.vpi_info(*sig);
                    !i.real && !i.string && !i.event
                }
                _ => true,
            };
            return if vector { iter(packed_left(s, o).into_iter().map(|(l, r)| Obj::Range(l, r)).collect()) } else { std::ptr::null_mut() };
        }
        // the elements of an array or subarray, each dimension from left to right
        Some(o @ (Obj::Sig { .. } | Obj::Sub { .. })) if matches!(ty, VPI_REG | VPI_NET | VPI_MEMORY_WORD | VPI_VARIABLES) => {
            let start = match o {
                Obj::Sig { sig, name } if s.vpi_info(*sig).depth > 0 => Obj::Sub { sig: *sig, first: 0, dim: 0, name: name.clone() },
                Obj::Sub { sig, first, dim, name } => Obj::Sub { sig: *sig, first: *first, dim: *dim, name: name.clone() },
                _ => return std::ptr::null_mut(),
            };
            let mut items = Vec::new();
            let mut todo = vec![start];
            while let Some(o) = todo.pop() {
                let Obj::Sub { sig, first, dim, name } = o else {
                    items.push(o);
                    continue;
                };
                let (l, r) = ranges(s, sig, dim)[0];
                let step = if l <= r { 1 } else { -1 };
                // (pushed last to first: taken first to last)
                for k in (0..=l.abs_diff(r) as i64).rev() {
                    let i = l + k * step;
                    todo.extend(index_into(s, sig, first, dim, i, &format!("{name}[{i}]")));
                }
            }
            return iter(items);
        }
        Some(_) => {
            error(format!("vpi_iterate: {ty} of this object is not supported"));
            return std::ptr::null_mut();
        }
    };
    let mut items: VecDeque<*mut Obj> = VecDeque::new();
    match ty {
        VPI_MODULE | VPI_INSTANCE | VPI_INTERNAL_SCOPE | VPI_GEN_SCOPE | VPI_NAMED_BEGIN | VPI_PACKAGE => {
            for n in s.vpi_scopes() {
                let t = scope_type(s, &n);
                let ok = match ty {
                    VPI_INTERNAL_SCOPE => true,
                    VPI_INSTANCE => t == VPI_MODULE || t == VPI_PACKAGE,
                    _ => t == ty,
                };
                if parent_scope(s, &n) == scope && ok {
                    items.push_back(handle(Obj::Scope(n)) as *mut Obj);
                }
            }
        }
        VPI_NET | VPI_REG | VPI_VARIABLES | VPI_MEMORY | VPI_REG_ARRAY | VPI_NET_ARRAY | VPI_INTEGER_VAR | VPI_REAL_VAR | VPI_STRING_VAR | VPI_TIME_VAR | VPI_LONG_INT_VAR | VPI_SHORT_INT_VAR | VPI_INT_VAR | VPI_BYTE_VAR | VPI_BIT_VAR | VPI_ENUM_VAR | VPI_STRUCT_VAR | VPI_UNION_VAR => {
            let Some(sc) = scope else { return std::ptr::null_mut() };
            let prefix = format!("{sc}.");
            // (a name with a dot after the scope's: its own only if an escaped identifier)
            let names: Vec<(String, u32)> = s
                .vpi_names()
                .into_iter()
                .filter(|(n, sg)| n.strip_prefix(&prefix).is_some_and(|r| !r.contains('.') || s.vpi_escaped(*sg).is_some_and(|id| id == r)))
                .collect();
            for (n, sig) in names {
                let t = sig_type(s, sig, false);
                let net = s.vpi_info(sig).kind == SigKind::Wire;
                let ok = match ty {
                    VPI_VARIABLES => !net && t != VPI_NAMED_EVENT,
                    VPI_MEMORY => t == VPI_REG_ARRAY,
                    _ => t == ty,
                };
                if ok {
                    items.push_back(handle(Obj::Sig { sig, name: n }) as *mut Obj);
                }
            }
        }
        VPI_PORT => {
            let Some(sc) = scope else { return std::ptr::null_mut() };
            for k in s.vpi_ports_of(&sc) {
                items.push_back(handle(Obj::Port(k)) as *mut Obj);
            }
        }
        VPI_PARAMETER => {
            let Some(sc) = scope else { return std::ptr::null_mut() };
            for k in s.vpi_params_in(&sc) {
                items.push_back(handle(Obj::Param(k)) as *mut Obj);
            }
        }
        _ => {
            error(format!("vpi_iterate: objects of type {ty} are not supported"));
            return std::ptr::null_mut();
        }
    }
    if items.is_empty() {
        return std::ptr::null_mut();
    }
    handle(Obj::Iter(items))
}

/// An iterator over `items` (null when there are none).
fn iter(items: Vec<Obj>) -> *mut c_void {
    if items.is_empty() {
        return std::ptr::null_mut();
    }
    handle(Obj::Iter(items.into_iter().map(|o| handle(o) as *mut Obj).collect()))
}

/// The next object of iterator `h`; at the end null, and the iterator is freed.
///
/// # Safety
/// `h` must be a handle of an iterator.
#[no_mangle]
pub unsafe extern "C" fn vpi_scan(h: *mut c_void) -> *mut c_void {
    clear_error();
    // SAFETY: (the caller's)
    let Some(Obj::Iter(items)) = (unsafe { obj(h) }) else { return std::ptr::null_mut() };
    match items.pop_front() {
        Some(o) => o as *mut c_void,
        None => {
            // SAFETY: the iterator's box, given up by foreign code at its end
            drop(unsafe { Box::from_raw(h as *mut Obj) });
            std::ptr::null_mut()
        }
    }
}

/// Integer property `prop` of `h` (vpiUndefined if it has none).
///
/// # Safety
/// `h` must be null or a handle.
#[no_mangle]
pub unsafe extern "C" fn vpi_get(prop: c_int, h: *const c_void) -> c_int {
    clear_error();
    let Some(s) = sim() else { return VPI_UNDEFINED };
    // SAFETY: (the caller's)
    let o = unsafe { obj(h) };
    if matches!(prop, VPI_TIME_UNIT | VPI_TIME_PRECISION) {
        return s.vpi_time().1;
    }
    let Some(o) = o else { return VPI_UNDEFINED };
    let (sig, elem) = match o {
        Obj::Scope(n) => {
            return match prop {
                VPI_TYPE => scope_type(s, n),
                VPI_TOP_MODULE => (scope_type(s, n) == VPI_MODULE && parent_scope(s, n).is_none()) as c_int,
                _ => VPI_UNDEFINED,
            }
        }
        Obj::Iter(_) => return if prop == VPI_TYPE { VPI_ITERATOR } else { VPI_UNDEFINED },
        Obj::Cb(_) => return if prop == VPI_TYPE { VPI_CALLBACK } else { VPI_UNDEFINED },
        Obj::Systf(_) => return if prop == VPI_TYPE { VPI_USER_SYSTF } else { VPI_UNDEFINED },
        Obj::Port(k) => {
            let p = s.vpi_port(*k);
            let (dir, index, sig) = (p.dir, p.index, p.sig);
            return match prop {
                VPI_TYPE => VPI_PORT,
                VPI_DIRECTION if dir != 0 => dir as c_int,
                VPI_PORT_INDEX => index as c_int,
                VPI_SIZE | VPI_SIGNED | VPI_SCALAR | VPI_VECTOR => match sig {
                    // SAFETY: an object handle made here
                    Some(sig) => unsafe { vpi_get(prop, &Obj::Sig { sig, name: String::new() } as *const Obj as *const c_void) },
                    None => VPI_UNDEFINED,
                },
                _ => VPI_UNDEFINED,
            };
        }
        Obj::Param(k) => {
            let p = s.vpi_param(*k);
            return match prop {
                VPI_TYPE => VPI_PARAMETER,
                VPI_SIZE => p.width as c_int,
                VPI_SIGNED => p.signed as c_int,
                VPI_LOCAL_PARAM => p.local as c_int,
                VPI_CONST_TYPE => match () {
                    _ if p.real => 2,
                    _ if p.string => VPI_STRING_CONST,
                    _ => 3,
                },
                _ => VPI_UNDEFINED,
            };
        }
        Obj::Call(c) => {
            // SAFETY: a call in the program's code
            let c = unsafe { &**c };
            let func = c.ret.is_some();
            return match prop {
                VPI_TYPE => if func { VPI_SYS_FUNC_CALL } else { VPI_SYS_TASK_CALL },
                VPI_LINE_NO => c.loc.rsplit_once(':').and_then(|x| x.1.parse().ok()).unwrap_or(0),
                VPI_USER_DEFN => 1,
                VPI_FUNC_TYPE if func => registry(|r| r.systfs.get(c.key as usize).map_or(INT_FUNC, |t| t.functype)),
                VPI_SIZE => c.ret.map_or(VPI_UNDEFINED, |r| r.width as c_int),
                _ => VPI_UNDEFINED,
            };
        }
        Obj::Arg(c, k) => {
            // SAFETY: a call in the program's code
            let a = unsafe { &(&(**c).args)[*k] };
            return match (prop, a) {
                (VPI_TYPE, VpiArg::Lit(_)) => VPI_CONSTANT,
                (VPI_TYPE, _) => VPI_OPERATION,
                (VPI_CONST_TYPE, VpiArg::Lit(_)) => VPI_STRING_CONST,
                (VPI_SIZE, VpiArg::Lit(t)) => 8 * t.len() as c_int,
                (VPI_SIZE, VpiArg::Val { w, .. }) => *w as c_int,
                (VPI_SIZE, VpiArg::Real { .. }) => 64,
                (VPI_SIGNED, VpiArg::Val { signed, .. }) => *signed as c_int,
                (VPI_SIGNED, _) => 0,
                _ => VPI_UNDEFINED,
            };
        }
        Obj::Const(_) => {
            return match prop {
                VPI_TYPE => VPI_CONSTANT,
                VPI_CONST_TYPE => VPI_DEC_CONST,
                VPI_SIZE => 32,
                VPI_SIGNED => 1,
                _ => VPI_UNDEFINED,
            }
        }
        Obj::Bit { sig, w, dim, .. } => {
            let net = s.vpi_info(*sig).kind == SigKind::Wire;
            // (a packed subarray is a vector)
            let sub = *dim > 0 && (*dim as usize) < s.vpi_packed(*sig).len();
            let st = if *dim > 0 { packed_struct_type(s, *sig, *dim as usize) } else { None };
            return match prop {
                VPI_TYPE if st.is_some() => st.unwrap_or_default(),
                VPI_PACKED if st.is_some() => 1,
                VPI_TYPE if sub => if net { VPI_NET } else { VPI_REG },
                VPI_TYPE if *w > 1 => VPI_PART_SELECT,
                VPI_TYPE => if net { VPI_NET_BIT } else { VPI_REG_BIT },
                VPI_SIZE => *w as c_int,
                VPI_SCALAR => (*w == 1) as c_int,
                VPI_VECTOR => (*w > 1) as c_int,
                VPI_SIGNED | VPI_ARRAY => 0,
                _ => VPI_UNDEFINED,
            };
        }
        Obj::Range(l, r) => {
            return match prop {
                VPI_TYPE => VPI_RANGE,
                VPI_SIZE => (l.abs_diff(*r) + 1) as c_int,
                _ => VPI_UNDEFINED,
            }
        }
        Obj::Sub { sig, dim, .. } => {
            let i = s.vpi_info(*sig);
            return match prop {
                VPI_TYPE => sig_type(s, *sig, false),
                VPI_SIZE => ranges(s, *sig, *dim).iter().map(|&(l, r)| l.abs_diff(r) + 1).product::<u64>() as c_int,
                VPI_SIGNED => i.signed as c_int,
                VPI_ARRAY => 1,
                VPI_SCALAR | VPI_VECTOR => 0,
                _ => VPI_UNDEFINED,
            };
        }
        Obj::Sig { sig, .. } => (*sig, false),
        Obj::Word { sig, .. } => (*sig, true),
    };
    let st = if i_array(s, sig, elem) { None } else { packed_struct_type(s, sig, 0) };
    let i = s.vpi_info(sig);
    let array = i.depth > 0 && !elem;
    match prop {
        VPI_TYPE if st.is_some() => st.unwrap_or_default(),
        VPI_PACKED if st.is_some() || i.vpi_type as c_int == VPI_ENUM_VAR => 1,
        VPI_TYPE => sig_type(s, sig, elem),
        VPI_SIZE if array => i.depth as c_int,
        VPI_SIZE => i.width as c_int,
        VPI_SIGNED => i.signed as c_int,
        VPI_SCALAR => (!array && i.width == 1 && !s.vpi_vector1(sig)) as c_int,
        VPI_VECTOR => (!array && (i.width > 1 || s.vpi_vector1(sig)) && !i.real && !i.string) as c_int,
        VPI_ARRAY => array as c_int,
        _ => VPI_UNDEFINED,
    }
}

/// `vpi_get` as a 64-bit value.
///
/// # Safety
/// As `vpi_get`.
#[no_mangle]
pub unsafe extern "C" fn vpi_get64(prop: c_int, h: *const c_void) -> i64 {
    // SAFETY: (the caller's)
    unsafe { vpi_get(prop, h) as i64 }
}

/// String property `prop` of `h` (null if it has none); valid until the next call.
///
/// # Safety
/// `h` must be null or a handle.
#[no_mangle]
pub unsafe extern "C" fn vpi_get_str(prop: c_int, h: *const c_void) -> *mut c_char {
    clear_error();
    let Some(s) = sim() else { return std::ptr::null_mut() };
    // SAFETY: (the caller's)
    let Some(o) = (unsafe { obj(h) }) else { return std::ptr::null_mut() };
    let name = match o {
        Obj::Scope(n) | Obj::Sig { name: n, .. } | Obj::Word { name: n, .. } | Obj::Bit { name: n, .. } | Obj::Sub { name: n, .. } => n.clone(),
        Obj::Range(..) if prop == VPI_TYPE => return text(b"vpiRange"),
        Obj::Call(c) => {
            // SAFETY: a call in the program's code
            let c = unsafe { &**c };
            return match prop {
                VPI_NAME => text(c.name.as_bytes()),
                VPI_FILE => text(c.loc.rsplit_once(':').map_or(c.loc.as_str(), |x| x.0).as_bytes()),
                _ => std::ptr::null_mut(),
            };
        }
        Obj::Port(k) => {
            let p = s.vpi_port(*k);
            format!("{}.{}", p.scope, p.name)
        }
        Obj::Param(k) => {
            // (a package's: `p::name`)
            let n = s.vpi_param(*k).name.clone();
            match n.split_once('.') {
                Some((p, rest)) if s.vpi_is_package(p) => format!("{p}::{rest}"),
                _ => n,
            }
        }
        Obj::Systf(k) if prop == VPI_NAME => {
            return registry(|r| r.systfs.get(*k as usize).map(|t| t.name.as_bytes().to_vec())).map_or(std::ptr::null_mut(), |n| text(&n))
        }
        Obj::Arg(c, k) if prop == VPI_NAME || prop == VPI_DEF_NAME => {
            // SAFETY: a call in the program's code
            return match unsafe { &(&(**c).args)[*k] } {
                VpiArg::Lit(t) => text(t.as_bytes()),
                _ => std::ptr::null_mut(),
            };
        }
        _ => return std::ptr::null_mut(),
    };
    if let (VPI_NAME | VPI_FULL_NAME, Some((full, local))) = (prop, escaped_names(s, o, &name)) {
        return text(if prop == VPI_NAME { local } else { full }.as_bytes());
    }
    match prop {
        VPI_NAME => text(leaf(&name).as_bytes()),
        VPI_FULL_NAME => text(name.as_bytes()),
        VPI_DEF_NAME => match o {
            Obj::Scope(n) => s.vpi_module_of(n).map_or(std::ptr::null_mut(), |m| text(m.as_bytes())),
            _ => std::ptr::null_mut(),
        },
        VPI_TYPE => {
            // SAFETY: (the caller's)
            let t = unsafe { vpi_get(VPI_TYPE, h) };
            let n = match t {
                VPI_MODULE => "vpiModule",
                VPI_NET => "vpiNet",
                VPI_NET_BIT => "vpiNetBit",
                VPI_REG => "vpiReg",
                VPI_REG_BIT => "vpiRegBit",
                VPI_INTEGER_VAR => "vpiIntegerVar",
                VPI_REAL_VAR => "vpiRealVar",
                VPI_STRING_VAR => "vpiStringVar",
                VPI_TIME_VAR => "vpiTimeVar",
                VPI_LONG_INT_VAR => "vpiLongIntVar",
                VPI_SHORT_INT_VAR => "vpiShortIntVar",
                VPI_INT_VAR => "vpiIntVar",
                VPI_BYTE_VAR => "vpiByteVar",
                VPI_BIT_VAR => "vpiBitVar",
                VPI_NAMED_EVENT => "vpiNamedEvent",
                VPI_NET_ARRAY => "vpiNetArray",
                VPI_REG_ARRAY => "vpiRegArray",
                VPI_ITERATOR => "vpiIterator",
                VPI_PARAMETER => "vpiParameter",
                VPI_PORT => "vpiPort",
                VPI_ENUM_VAR => "vpiEnumVar",
                VPI_STRUCT_VAR => "vpiStructVar",
                VPI_PACKED_ARRAY_VAR => "vpiPackedArrayVar",
                VPI_UNION_VAR => "vpiUnionVar",
                VPI_GEN_SCOPE => "vpiGenScope",
                VPI_PACKAGE => "vpiPackage",
                VPI_PART_SELECT => "vpiPartSelect",
                VPI_NAMED_BEGIN => "vpiNamedBegin",
                _ => return std::ptr::null_mut(),
            };
            text(n.as_bytes())
        }
        _ => std::ptr::null_mut(),
    }
}

/// The value of `o` (planes: value words then unknown words), its width, signedness, and
/// whether it is a real or a string.
fn read(s: &mut Sim, o: &Obj) -> Option<(Vec<u64>, u32, bool, bool, bool)> {
    let (sig, elem, pos) = match *o {
        Obj::Const(v) => return Some((vec![v as u32 as u64, 0], 32, true, false, false)),
        Obj::Param(k) => {
            let p = s.vpi_param(k);
            return Some((p.planes.clone(), p.width, p.signed, p.real, p.string));
        }
        Obj::Port(k) => {
            let sig = s.vpi_port(k).sig?;
            let name = s.vpi_info(sig).name.clone();
            return read(s, &Obj::Sig { sig, name });
        }
        Obj::Arg(c, k) => {
            // SAFETY: a call in the program's code
            return match unsafe { &(&(*c).args)[k] } {
                VpiArg::Empty | VpiArg::Sig(_) => None,
                VpiArg::Lit(t) => {
                    // (8 bits a character, the first in the highest bits)
                    let w = (8 * t.len()).max(8) as u32;
                    let n = nwords(w);
                    let mut p = vec![0u64; 2 * n];
                    for (i, b) in t.bytes().rev().enumerate() {
                        p[i / 8] |= (b as u64) << (8 * (i % 8));
                    }
                    Some((p, w, false, false, true))
                }
                &VpiArg::Val { s: slot, w, signed } => Some((s.vpi_slot(slot, 2 * nwords(w)), w, signed, false, false)),
                &VpiArg::Real { s: slot } => Some((s.vpi_slot(slot, 2), 64, false, true, false)),
                &VpiArg::SVar { s: slot } => {
                    let t = s.vpi_str_at(slot);
                    let w = (8 * t.len()).max(8) as u32;
                    let mut p = vec![0u64; 2 * nwords(w)];
                    for (i, b) in t.iter().rev().enumerate() {
                        p[i / 8] |= (*b as u64) << (8 * (i % 8));
                    }
                    Some((p, w, false, false, true))
                }
            };
        }
        Obj::Sig { sig, .. } => (sig, None, None),
        Obj::Word { sig, elem, .. } => (sig, Some(elem), None),
        Obj::Bit { sig, elem, pos, w, .. } => (sig, elem, Some((pos, w))),
        _ => return None,
    };
    let i = s.vpi_info(sig);
    if i.depth > 0 && elem.is_none() {
        return None;
    }
    let (w, signed, real, string) = (i.width, i.signed, i.real, i.string);
    let p = s.vpi_read(sig, elem);
    match pos {
        Some((b, pw)) => {
            let n = p.len() / 2;
            let m = nwords(pw);
            let mut out = vec![0u64; 2 * m];
            for k in 0..pw {
                let src = b + k;
                for plane in 0..2 {
                    let bit = (p[plane * n + (src / 64) as usize] >> (src % 64)) & 1;
                    out[plane * m + (k / 64) as usize] |= bit << (k % 64);
                }
            }
            Some((out, pw, false, false, false))
        }
        None => Some((p, w, signed, real, string)),
    }
}

/// Bit `k` of the value and unknown planes `p` (`n` words each): 0, 1, z (2) or x (3).
fn bit_of(p: &[u64], n: usize, k: u32) -> u8 {
    let a = (p[(k / 64) as usize] >> (k % 64)) & 1;
    let b = (p[n + (k / 64) as usize] >> (k % 64)) & 1;
    match (a, b) {
        (0, 0) => 0,
        (1, 0) => 1,
        (0, _) => 2,
        _ => 3,
    }
}

/// The digits of a `w`-bit value in base 2^`bits`, the most significant first.
fn radix(p: &[u64], w: u32, bits: u32) -> String {
    let n = p.len() / 2;
    let digits = w.div_ceil(bits);
    let mut out = String::new();
    for d in (0..digits).rev() {
        let lo = d * bits;
        let hi = (lo + bits).min(w);
        let bs: Vec<u8> = (lo..hi).map(|k| bit_of(p, n, k)).collect();
        let c = if bs.iter().all(|&b| b == 3) {
            'x'
        } else if bs.iter().all(|&b| b == 2) {
            'z'
        } else if bs.contains(&3) {
            'X'
        } else if bs.contains(&2) {
            'Z'
        } else {
            let v: u32 = bs.iter().enumerate().map(|(k, &b)| (b as u32) << k).sum();
            std::char::from_digit(v, 16).unwrap()
        };
        out.push(c);
    }
    out
}

/// The value in decimal (x or z if unknown).
fn decimal(p: &[u64], w: u32, signed: bool) -> String {
    let n = p.len() / 2;
    if p[n..].iter().any(|&b| b != 0) {
        let all = |v: u8| (0..w).all(|k| bit_of(p, n, k) == v);
        return if all(3) {
            "x".into()
        } else if all(2) {
            "z".into()
        } else if (0..w).any(|k| bit_of(p, n, k) == 3) {
            "X".into()
        } else {
            "Z".into()
        };
    }
    let v = crate::fmt::Val { a: &p[..n], b: &p[n..], w, signed };
    crate::fmt::fmt_dec(&v, false).trim().to_string()
}

/// The value's low 64 bits as an integer (unknown bits 0), sign-extended if signed.
fn int_of(p: &[u64], w: u32, signed: bool) -> i64 {
    let n = p.len() / 2;
    let v = p[0] & !p[n];
    if w < 64 && signed && (v >> (w - 1)) & 1 == 1 {
        (v | !((1u64 << w) - 1)) as i64
    } else if w < 64 {
        (v & ((1u64 << w) - 1)) as i64
    } else {
        v as i64
    }
}

/// The value of `h` in the format `v.format` asks (vpiObjTypeVal: its own) into `v`;
/// strings and vectors live until the next call.
///
/// # Safety
/// `h` must be null or a handle, `v` a valid `s_vpi_value`.
#[no_mangle]
pub unsafe extern "C" fn vpi_get_value(h: *const c_void, v: *mut VpiValue) {
    clear_error();
    let Some(s) = sim() else { return };
    // SAFETY: (the caller's)
    let (Some(o), Some(v)) = (unsafe { obj(h) }, unsafe { v.as_mut() }) else { return };
    let Some((p, w, signed, real, string)) = read(s, o) else {
        error("vpi_get_value: this object has no value");
        return;
    };
    let mut format = v.format;
    if format == OBJ_TYPE {
        format = match () {
            _ if real => REAL,
            _ if string => STRING,
            _ if w == 1 => SCALAR,
            _ if w <= 32 => INT,
            _ => VECTOR,
        };
        v.format = format;
    }
    let n = p.len() / 2;
    match format {
        SUPPRESS => {}
        BIN_STR => v.value.str = text(radix(&p, w, 1).as_bytes()),
        OCT_STR => v.value.str = text(radix(&p, w, 3).as_bytes()),
        HEX_STR => v.value.str = text(radix(&p, w, 4).as_bytes()),
        DEC_STR if real => v.value.str = text(format!("{}", f64::from_bits(p[0])).as_bytes()),
        DEC_STR => v.value.str = text(decimal(&p, w, signed).as_bytes()),
        SCALAR => v.value.integer = bit_of(&p, n, 0) as c_int,
        INT | SHORT_INT if real => v.value.integer = f64::from_bits(p[0]).round() as c_int,
        INT | SHORT_INT => v.value.integer = int_of(&p, w, signed) as c_int,
        LONG_INT => v.value.long = if real { f64::from_bits(p[0]).round() as i64 } else { int_of(&p, w, signed) },
        REAL if real => v.value.real = f64::from_bits(p[0]),
        REAL => v.value.real = int_of(&p, w, signed) as f64,
        STRING if string && !matches!(o, Obj::Param(_)) => {
            let sig = match *o {
                Obj::Sig { sig, .. } => sig,
                Obj::Arg(c, k) => {
                    // SAFETY: a call in the program's code
                    let t = match unsafe { &(&(*c).args)[k] } {
                        VpiArg::Lit(t) => t.as_bytes().to_vec(),
                        &VpiArg::SVar { s: slot } => s.vpi_str_at(slot),
                        _ => Vec::new(),
                    };
                    v.value.str = text(&t);
                    return;
                }
                _ => return,
            };
            let t = s.vpi_read_str(sig);
            v.value.str = text(&t);
        }
        STRING => {
            // (8 bits a character, the first in the highest bits; leading NULs dropped)
            let mut t = Vec::new();
            for c in (0..w.div_ceil(8)).rev() {
                let byte: u32 = (0..8).filter(|&k| c * 8 + k < w).map(|k| ((bit_of(&p, n, c * 8 + k) == 1) as u32) << k).sum();
                if byte != 0 || !t.is_empty() {
                    t.push(byte as u8);
                }
            }
            v.value.str = text(&t);
        }
        VECTOR => {
            let chunks: Vec<VpiVecval> = (0..w.div_ceil(32))
                .map(|c| {
                    let get = |k: usize| ((p[k + (c / 2) as usize] >> (32 * (c % 2))) & 0xffff_ffff) as c_uint;
                    VpiVecval { aval: get(0), bval: get(n) }
                })
                .collect();
            v.value.vector = VECTOR_BUF.with(|b| {
                *b.borrow_mut() = chunks;
                b.borrow_mut().as_mut_ptr()
            });
        }
        _ => error(format!("vpi_get_value: format {format} is not supported")),
    }
}

/// The planes of a `w`-bit value from `v` (None: a format that cannot be read).
///
/// # Safety
/// `v`'s pointers must be valid for its format.
unsafe fn planes_of(v: &VpiValue, w: u32, real: bool) -> Option<Vec<u64>> {
    let n = w.div_ceil(64).max(1) as usize;
    let mut p = vec![0u64; 2 * n];
    let set = |p: &mut [u64], k: u32, b: u8| {
        if k < w {
            let (q, r) = ((k / 64) as usize, k % 64);
            p[q] = (p[q] & !(1 << r)) | (((b & 1) as u64) << r);
            p[n + q] = (p[n + q] & !(1 << r)) | ((((b >> 1) & 1) as u64) << r);
        }
    };
    let from_int = |p: &mut [u64], x: i64| {
        for k in 0..w {
            set(p, k, ((x >> k.min(63)) & 1) as u8);
        }
    };
    match v.format {
        BIN_STR | OCT_STR | HEX_STR => {
            let bits = match v.format {
                BIN_STR => 1,
                OCT_STR => 3,
                _ => 4,
            };
            // SAFETY: (the caller's)
            let t = unsafe { CStr::from_ptr(v.value.str) }.to_bytes();
            let mut k = 0;
            for &c in t.iter().rev().filter(|&&c| c != b'_') {
                let d: u8 = match c {
                    b'x' | b'X' => 0xff,
                    b'z' | b'Z' | b'?' => 0xfe,
                    _ => (c as char).to_digit(16)? as u8,
                };
                for j in 0..bits {
                    let b = match d {
                        0xff => 3,
                        0xfe => 2,
                        _ => (d >> j) & 1,
                    };
                    set(&mut p, k + j, b);
                }
                k += bits;
            }
        }
        DEC_STR => {
            // SAFETY: (the caller's)
            let t = unsafe { CStr::from_ptr(v.value.str) }.to_string_lossy().trim().to_string();
            if real {
                p[0] = t.parse::<f64>().ok()?.to_bits();
            } else {
                from_int(&mut p, t.parse::<i128>().ok()? as i64);
            }
        }
        // SAFETY: the union member the format names (here and below)
        SCALAR => (0..w).for_each(|k| set(&mut p, k, if k == 0 { unsafe { v.value.integer as u8 & 3 } } else { 0 })),
        INT | SHORT_INT if real => p[0] = (unsafe { v.value.integer } as f64).to_bits(),
        INT | SHORT_INT => from_int(&mut p, unsafe { v.value.integer } as i64),
        LONG_INT if real => p[0] = (unsafe { v.value.long } as f64).to_bits(),
        LONG_INT => from_int(&mut p, unsafe { v.value.long }),
        REAL if real => p[0] = unsafe { v.value.real }.to_bits(),
        REAL => from_int(&mut p, unsafe { v.value.real }.round() as i64),
        STRING => {
            // SAFETY: (the caller's)
            let t = unsafe { CStr::from_ptr(v.value.str) }.to_bytes();
            for (c, &byte) in t.iter().rev().enumerate() {
                for j in 0..8 {
                    set(&mut p, c as u32 * 8 + j, (byte >> j) & 1);
                }
            }
        }
        VECTOR => {
            for c in 0..w.div_ceil(32) {
                // SAFETY: (the caller's): one chunk per 32 bits
                let x = unsafe { *v.value.vector.add(c as usize) };
                for j in 0..32 {
                    let b = ((x.aval >> j) & 1) as u8 | ((((x.bval >> j) & 1) as u8) << 1);
                    set(&mut p, c * 32 + j, b);
                }
            }
        }
        _ => return None,
    }
    Some(p)
}

/// Write `v` to `h`: at once (vpiNoDelay, or a delay of 0), forced (vpiForceFlag) or
/// released (vpiReleaseFlag). Returns null (no event handles).
///
/// # Safety
/// `h` must be null or a handle; `v` null or a valid `s_vpi_value`, `t` null or a valid
/// `s_vpi_time`.
#[no_mangle]
pub unsafe extern "C" fn vpi_put_value(h: *const c_void, v: *const VpiValue, t: *const VpiTime, flags: c_int) -> *mut c_void {
    clear_error();
    let Some(s) = sim() else { return std::ptr::null_mut() };
    // SAFETY: (the caller's)
    let Some(o) = (unsafe { obj(h) }) else { return std::ptr::null_mut() };
    if let Obj::Call(c) = *o {
        // (a system function's result)
        // SAFETY: a call in the program's code
        let Some(r) = (unsafe { &*c }).ret else {
            error("vpi_put_value: a system task has no result");
            return std::ptr::null_mut();
        };
        // SAFETY: (the caller's)
        let Some(p) = (unsafe { v.as_ref() }).and_then(|v| unsafe { planes_of(v, r.width, r.real) }) else {
            error("vpi_put_value: a value that cannot be read");
            return std::ptr::null_mut();
        };
        s.vpi_set_slot(r.slot, &p);
        return std::ptr::null_mut();
    }
    let (sig, elem, pos) = match *o {
        Obj::Sig { sig, .. } => (sig, None, None),
        Obj::Word { sig, elem, .. } => (sig, Some(elem), None),
        Obj::Bit { sig, elem, pos, w, .. } => (sig, elem, Some((pos, w))),
        Obj::Param(_) => {
            error("vpi_put_value: a parameter cannot be written");
            return std::ptr::null_mut();
        }
        _ => {
            error("vpi_put_value: this object has no value");
            return std::ptr::null_mut();
        }
    };
    // (a delay: ticks, and whether it is inertial; None: none)
    let mut delay = None;
    let how = match flags & !RETURN_EVENT {
        RELEASE => VpiPut::Release,
        FORCE => VpiPut::Force,
        NO_DELAY => VpiPut::Deposit,
        INERTIAL | TRANSPORT | PURE_TRANSPORT => {
            // SAFETY: (the caller's)
            let Some(t) = (unsafe { t.as_ref() }) else {
                error("vpi_put_value: a delayed write needs a time");
                return std::ptr::null_mut();
            };
            delay = Some((ticks(t), flags & !RETURN_EVENT == INERTIAL));
            VpiPut::Deposit
        }
        f => {
            error(format!("vpi_put_value: flags {f} are not supported"));
            return std::ptr::null_mut();
        }
    };
    let i = s.vpi_info(sig);
    let (w, real, string) = (i.width, i.real, i.string);
    if i.depth > 0 && elem.is_none() {
        error("vpi_put_value: an array has no value");
        return std::ptr::null_mut();
    }
    let mut planes = if how == VpiPut::Release {
        Vec::new()
    } else if string {
        // (a string variable: the handle of the text, vpiStringVal only)
        // SAFETY: (the caller's)
        let Some(v) = (unsafe { v.as_ref() }) else { return std::ptr::null_mut() };
        // SAFETY: (the caller's) a string value holds a NUL-terminated string or null
        let text = (v.format == STRING).then_some(unsafe { v.value.str }).filter(|p| !p.is_null());
        let Some(text) = text else {
            error("vpi_put_value: a string variable takes vpiStringVal");
            return std::ptr::null_mut();
        };
        // SAFETY: (as above)
        let b = unsafe { CStr::from_ptr(text) }.to_bytes().to_vec();
        vec![s.vpi_intern(&b), 0]
    } else {
        // SAFETY: (the caller's)
        let Some(v) = (unsafe { v.as_ref() }) else { return std::ptr::null_mut() };
        // SAFETY: (the caller's)
        match unsafe { planes_of(v, pos.map_or(w, |p| p.1), real && pos.is_none()) } {
            Some(p) => p,
            None => {
                error(format!("vpi_put_value: format {} is not supported here", v.format));
                return std::ptr::null_mut();
            }
        }
    };
    // (a 2-state variable: x and z become 0)
    if s.vpi_two_state(sig) && !string {
        let n = planes.len() / 2;
        let (a, b) = planes.split_at_mut(n);
        for (a, b) in a.iter_mut().zip(b) {
            *a &= !*b;
            *b = 0;
        }
    }
    if let Some((d, inertial)) = delay {
        // (IEEE 1800-2017 38.34: the value is written when the delay has passed, a scheduled
        // event even for none; an inertial write first cancels the object's pending ones)
        s.vpi_write_later(sig, elem, pos, &planes, d, inertial);
        return std::ptr::null_mut();
    }
    // a bit or part select: the whole value with those bits changed
    let planes = match pos {
        Some((b, pw)) if how != VpiPut::Release => {
            let mut cur = s.vpi_read(sig, elem);
            let n = cur.len() / 2;
            let m = planes.len() / 2;
            for k in 0..pw {
                let (q, r) = (((b + k) / 64) as usize, (b + k) % 64);
                for plane in 0..2 {
                    let bit = (planes[plane * m + (k / 64) as usize] >> (k % 64)) & 1;
                    cur[plane * n + q] = (cur[plane * n + q] & !(1 << r)) | (bit << r);
                }
            }
            cur
        }
        _ => planes,
    };
    if let Err(e) = s.vpi_write(sig, elem, &planes, how) {
        error(format!("vpi_put_value: {e}"));
    }
    std::ptr::null_mut()
}

/// The simulation time into `t` (vpiSimTime: in ticks of the precision; vpiScaledRealTime:
/// in the precision's unit too).
///
/// # Safety
/// `t` must be a valid `s_vpi_time`.
#[no_mangle]
pub unsafe extern "C" fn vpi_get_time(_h: *const c_void, t: *mut VpiTime) {
    clear_error();
    let Some(s) = sim() else { return };
    // SAFETY: (the caller's)
    let Some(t) = (unsafe { t.as_mut() }) else { return };
    let (now, _) = s.vpi_time();
    match t.ty {
        SCALED_REAL_TIME => t.real = now as f64,
        _ => {
            t.ty = SIM_TIME;
            t.high = (now >> 32) as c_uint;
            t.low = now as c_uint;
        }
    }
}

/// The simulator's name, version and command line.
///
/// # Safety
/// `info` must be a valid `s_vpi_vlog_info`.
#[no_mangle]
pub unsafe extern "C" fn vpi_get_vlog_info(info: *mut VpiVlogInfo) -> c_int {
    clear_error();
    // SAFETY: (the caller's)
    let Some(info) = (unsafe { info.as_mut() }) else { return 0 };
    // (kept for the program's life)
    let args: &'static [*mut c_char] = Box::leak(std::env::args().map(|a| CString::new(a).unwrap_or_default().into_raw()).collect::<Vec<_>>().into_boxed_slice());
    info.argc = args.len() as c_int;
    info.argv = args.as_ptr() as *mut *mut c_char;
    info.product = c"ferrooxide".as_ptr() as *mut c_char;
    info.version = Box::leak(CString::new(env!("CARGO_PKG_VERSION")).unwrap_or_default().into_boxed_c_str()).as_ptr() as *mut c_char;
    1
}

/// The level of the last call's error (0: none), its details into `info`.
///
/// # Safety
/// `info` must be null or a valid `s_vpi_error_info`.
#[no_mangle]
pub unsafe extern "C" fn vpi_chk_error(info: *mut VpiErrorInfo) -> c_int {
    LAST_ERROR.with(|e| {
        let e = e.borrow();
        let Some((level, msg)) = e.as_ref() else { return 0 };
        // SAFETY: (the caller's)
        if let Some(info) = unsafe { info.as_mut() } {
            info.state = 3;
            info.level = *level;
            info.message = msg.as_ptr() as *mut c_char;
            info.product = c"ferrooxide".as_ptr() as *mut c_char;
            info.code = std::ptr::null_mut();
            info.file = std::ptr::null_mut();
            info.line = 0;
        }
        *level
    })
}

/// 1 if `a` and `b` are the same object.
///
/// # Safety
/// `a` and `b` must be null or handles.
#[no_mangle]
pub unsafe extern "C" fn vpi_compare_objects(a: *const c_void, b: *const c_void) -> c_int {
    // SAFETY: (the caller's)
    let same = match unsafe { (obj(a), obj(b)) } {
        (Some(Obj::Scope(x)), Some(Obj::Scope(y))) => x == y,
        (Some(Obj::Sig { sig: x, .. }), Some(Obj::Sig { sig: y, .. })) => x == y,
        (Some(Obj::Word { sig: x, elem: e, .. }), Some(Obj::Word { sig: y, elem: f, .. })) => x == y && e == f,
        (Some(Obj::Sub { sig: x, first: e, dim: d, .. }), Some(Obj::Sub { sig: y, first: f, dim: g, .. })) => x == y && e == f && d == g,
        (Some(Obj::Bit { sig: x, elem: e, pos: p, w: a, .. }), Some(Obj::Bit { sig: y, elem: f, pos: q, w: b, .. })) => x == y && e == f && p == q && a == b,
        _ => a == b,
    };
    same as c_int
}

/// Free handle `h` (an iterator with the objects it has not given).
///
/// # Safety
/// `h` must be null or a handle, not used again.
#[no_mangle]
pub unsafe extern "C" fn vpi_release_handle(h: *mut c_void) -> c_int {
    if h.is_null() {
        return 0;
    }
    // (a callback's handle belongs to the simulator)
    // SAFETY: (the caller's)
    if matches!(unsafe { obj(h) }, Some(Obj::Cb(_))) {
        return 1;
    }
    // SAFETY: (the caller's)
    let o = unsafe { Box::from_raw(h as *mut Obj) };
    if let Obj::Iter(items) = *o {
        for x in items {
            // SAFETY: handles the iterator owns
            drop(unsafe { Box::from_raw(x) });
        }
    }
    1
}

/// (`vpi_release_handle`)
///
/// # Safety
/// As `vpi_release_handle`.
#[no_mangle]
pub unsafe extern "C" fn vpi_free_object(h: *mut c_void) -> c_int {
    // SAFETY: (the caller's)
    unsafe { vpi_release_handle(h) }
}

/// Write `text` to the simulation's output (channel 1 of `mcd`; other channels are not
/// open): the C side of `vpi_printf` and `vpi_mcd_printf`.
///
/// # Safety
/// `text` must be a NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn fx_vpi_write(mcd: c_uint, text: *const c_char) -> c_int {
    // SAFETY: (the caller's)
    let t = unsafe { CStr::from_ptr(text) }.to_bytes();
    if mcd & 1 == 0 {
        return -1;
    }
    // SAFETY: as `sim`, without an error outside a call
    match unsafe { vpi_sim() } {
        Some(s) => s.vpi_print(t),
        None => {
            use std::io::Write;
            let _ = std::io::stdout().write_all(t);
            let _ = std::io::stdout().flush();
        }
    }
    0
}

/// Flush the simulation's output.
#[no_mangle]
pub extern "C" fn vpi_flush() -> c_int {
    // SAFETY: as `sim`
    if let Some(s) = unsafe { vpi_sim() } {
        s.vpi_print(b"");
    }
    0
}

/// (`vpi_flush`)
#[no_mangle]
pub extern "C" fn vpi_mcd_flush(_mcd: c_uint) -> c_int {
    vpi_flush()
}

/// `vpi_control`: vpiFinish and vpiStop end the simulation when the foreign call returns
/// (an interactive stop is not supported); 1 if done.
#[no_mangle]
pub extern "C" fn fx_vpi_control(op: c_int, _arg: c_int) -> c_int {
    clear_error();
    match op {
        FINISH | STOP => match sim() {
            Some(s) => {
                s.vpi_finish();
                1
            }
            None => 0,
        },
        _ => {
            error(format!("vpi_control: operation {op} is not supported"));
            0
        }
    }
}

/// What object `o` reads (signal, element, bit), for a copy of it.
fn same_obj(o: &Obj) -> Option<Obj> {
    Some(match o {
        Obj::Sig { sig, name } => Obj::Sig { sig: *sig, name: name.clone() },
        Obj::Word { sig, elem, name } => Obj::Word { sig: *sig, elem: *elem, name: name.clone() },
        Obj::Sub { sig, first, dim, name } => Obj::Sub { sig: *sig, first: *first, dim: *dim, name: name.clone() },
        Obj::Bit { sig, elem, pos, w, dim, name } => Obj::Bit { sig: *sig, elem: *elem, pos: *pos, w: *w, dim: *dim, name: name.clone() },
        _ => return None,
    })
}

/// The ticks of time `t` (a delay or an absolute time).
fn ticks(t: &VpiTime) -> u64 {
    match t.ty {
        SCALED_REAL_TIME => t.real.max(0.0).round() as u64,
        _ => ((t.high as u64) << 32) | t.low as u64,
    }
}

/// Register callback `d` (IEEE 1800-2017 38.36): value changes of an object; a delay,
/// or a region of a time step; the start and end of the simulation. Reasons for events this
/// simulator does not have (save, restart, reset, interactive mode) are registered and never
/// called.
///
/// # Safety
/// `d` must be a valid `s_cb_data`, its pointers valid for its reason.
#[no_mangle]
pub unsafe extern "C" fn vpi_register_cb(d: *const CbData) -> *mut c_void {
    clear_error();
    // (from a startup routine: no simulator yet; the registration waits for it)
    // SAFETY: called by foreign code the simulator runs, or before there is one
    let mut s = unsafe { vpi_sim() };
    // SAFETY: (the caller's)
    let Some(d) = (unsafe { d.as_ref() }) else { return std::ptr::null_mut() };
    let Some(rtn) = d.cb_rtn else {
        error("vpi_register_cb: no routine");
        return std::ptr::null_mut();
    };
    // SAFETY: (the caller's)
    let (time, value) = unsafe { (d.time.as_ref(), d.value.as_ref()) };
    let mut cb = Cb {
        reason: d.reason,
        rtn,
        obj: std::ptr::null_mut(),
        time: time.map_or(SUPPRESS_TIME, |t| t.ty),
        format: value.map_or(SUPPRESS, |v| v.format),
        user_data: d.user_data,
        last: Vec::new(),
        handle: std::ptr::null_mut(),
    };
    let mut due = false;
    let when = match d.reason {
        CB_VALUE_CHANGE => {
            // SAFETY: (the caller's)
            let Some(o) = (unsafe { obj(d.obj) }).and_then(|o| same_obj(o)) else {
                error("vpi_register_cb: cbValueChange needs a net, variable, element or bit");
                return std::ptr::null_mut();
            };
            let Some(s) = s.as_deref_mut() else {
                error("vpi_register_cb: no objects before the simulation starts");
                return std::ptr::null_mut();
            };
            let Some((p, ..)) = read(s, &o) else {
                error("vpi_register_cb: cbValueChange needs an object with a value");
                return std::ptr::null_mut();
            };
            let sig = match o {
                Obj::Sig { sig, .. } | Obj::Word { sig, .. } | Obj::Bit { sig, .. } => sig,
                _ => unreachable!(),
            };
            // (a change whose callbacks are still to come: this one is called for it too)
            due = s.vpi_unseen(sig);
            cb.last = if due { Vec::new() } else { p };
            cb.obj = handle(o);
            Some((VpiWhen::Change(sig), 0))
        }
        CB_AFTER_DELAY | CB_READ_WRITE_SYNCH | CB_READ_ONLY_SYNCH | CB_AT_START_OF_SIM_TIME | CB_AT_END_OF_SIM_TIME => {
            let Some(t) = time else {
                error("vpi_register_cb: this reason needs a time");
                return std::ptr::null_mut();
            };
            let now = s.as_deref().map_or(0, |s| s.vpi_time().0);
            let at = match d.reason {
                // (an absolute time; a past one: now)
                CB_AT_START_OF_SIM_TIME | CB_AT_END_OF_SIM_TIME => ticks(t).max(now),
                _ => now + ticks(t),
            };
            let w = match d.reason {
                CB_READ_WRITE_SYNCH => VpiWhen::ReadWrite,
                CB_READ_ONLY_SYNCH | CB_AT_END_OF_SIM_TIME => VpiWhen::ReadOnly,
                CB_AT_START_OF_SIM_TIME if at > now => VpiWhen::Start,
                _ => VpiWhen::Now,
            };
            Some((w, at - now))
        }
        CB_NEXT_SIM_TIME => Some((VpiWhen::NextTime, 0)),
        CB_END_OF_COMPILE | CB_START_OF_SIMULATION => Some((VpiWhen::StartOfSim, 0)),
        CB_END_OF_SIMULATION => Some((VpiWhen::EndOfSim, 0)),
        // (events that do not happen here)
        14..=24 => None,
        r => {
            error(format!("vpi_register_cb: reason {r} is not supported"));
            return std::ptr::null_mut();
        }
    };
    let (key, h) = cbs(|c| {
        let k = c.1;
        c.1 += 1;
        let h = match c.2.pop() {
            Some(p) => {
                // SAFETY: the handle of a callback that ended, kept for reuse
                unsafe { *(p as *mut Obj) = Obj::Cb(k) };
                p as *mut c_void
            }
            None => handle(Obj::Cb(k)),
        };
        cb.handle = h;
        c.0.insert(k, cb);
        (k, h)
    });
    if let Some((w, delay)) = when {
        match s {
            Some(s) => s.vpi_schedule(key, w, delay),
            None => registry(|r| r.pending.push((key, w, delay))),
        }
    }
    if due {
        // SAFETY: called by foreign code the simulator runs
        if let Some(s) = unsafe { vpi_sim() } {
            s.vpi_due(key);
        }
    }
    h
}

/// Remove callback `h` and free its handle.
///
/// # Safety
/// `h` must be a handle `vpi_register_cb` gave, not used again.
#[no_mangle]
pub unsafe extern "C" fn vpi_remove_cb(h: *mut c_void) -> c_int {
    clear_error();
    // SAFETY: (the caller's)
    let Some(Obj::Cb(k)) = (unsafe { obj(h) }).map(|o| match o {
        Obj::Cb(k) => Obj::Cb(*k),
        _ => Obj::Const(0),
    }) else {
        error("vpi_remove_cb: not a callback");
        return 0;
    };
    let cb = cbs(|c| {
        let cb = c.0.remove(&k);
        if let Some(cb) = &cb {
            c.2.push(cb.handle as usize);
        }
        cb
    });
    // SAFETY: called by foreign code the simulator runs
    if let Some(s) = unsafe { vpi_sim() } {
        s.vpi_unschedule(k);
    }
    if let Some(cb) = &cb {
        // SAFETY: its own handle
        unsafe { vpi_release_handle(cb.obj) };
    }
    cb.is_some() as c_int
}

/// The registration of callback `h` into `d` (its time and value pointers: null).
///
/// # Safety
/// `h` must be a callback handle, `d` a valid `s_cb_data`.
#[no_mangle]
pub unsafe extern "C" fn vpi_get_cb_info(h: *const c_void, d: *mut CbData) {
    clear_error();
    // SAFETY: (the caller's)
    let (Some(Obj::Cb(k)), Some(d)) = (unsafe { obj(h) }, unsafe { d.as_mut() }) else { return };
    cbs(|c| {
        if let Some(cb) = c.0.get(k) {
            d.reason = cb.reason;
            d.cb_rtn = Some(cb.rtn);
            d.obj = cb.obj;
            d.time = std::ptr::null_mut();
            d.value = std::ptr::null_mut();
            d.index = 0;
            d.user_data = cb.user_data;
        }
    });
}

/// Call callback `key` (the simulator's `vpi_fire`); a value-change callback only if its
/// object's value differs from the last one seen. Returns whether it stays registered.
pub(crate) fn fire(key: u32) -> bool {
    // SAFETY: the simulator calls this with itself entered (`Sim::vpi_fire`)
    let Some(s) = (unsafe { vpi_sim() }) else { return false };
    let Some((reason, rtn, objp, tfmt, vfmt, user, last)) =
        cbs(|c| c.0.get(&key).map(|cb| (cb.reason, cb.rtn, cb.obj, cb.time, cb.format, cb.user_data, cb.last.clone())))
    else {
        return false;
    };
    let keep = reason == CB_VALUE_CHANGE;
    if keep {
        // SAFETY: its own handle
        let Some(o) = (unsafe { obj(objp) }) else { return false };
        let Some((p, ..)) = read(s, o) else { return true };
        if p == last {
            return true;
        }
        cbs(|c| {
            if let Some(cb) = c.0.get_mut(&key) {
                cb.last = p;
            }
        });
    }
    let (now, _) = s.vpi_time();
    let mut t = VpiTime { ty: tfmt, high: (now >> 32) as c_uint, low: now as c_uint, real: now as f64 };
    let mut v = VpiValue { format: vfmt, value: VpiValueU { integer: 0 } };
    if keep && vfmt != SUPPRESS {
        // SAFETY: its own handle, a valid value
        unsafe { vpi_get_value(objp, &mut v) };
    }
    let mut d = CbData {
        reason,
        cb_rtn: Some(rtn),
        obj: objp,
        time: if tfmt == SUPPRESS_TIME { std::ptr::null_mut() } else { &mut t },
        value: if keep && vfmt != SUPPRESS { &mut v } else { std::ptr::null_mut() },
        index: 0,
        user_data: user,
    };
    clear_error();
    // SAFETY: the routine foreign code registered for this
    unsafe { rtn(&mut d) };
    if !keep {
        // (called once: its handle is for a new callback)
        cbs(|c| {
            if let Some(cb) = c.0.remove(&key) {
                c.2.push(cb.handle as usize);
            }
        });
    }
    keep && cbs(|c| c.0.contains_key(&key))
}

/// Run the `vlog_startup_routines` of the loaded libraries (IEEE 1800-2017 36.9.1): before
/// the design is compiled, so that it may call the system tasks and functions they
/// register. A library a routine loads itself that names `vpi_put_value` makes every
/// signal forceable, as one loaded from the command line does.
pub fn startup() {
    let before = crate::dpi::loaded_objects();
    for a in crate::dpi::lookup_each("vlog_startup_routines") {
        let mut p = a as *const Option<unsafe extern "C" fn()>;
        // SAFETY: the null-terminated array of routines the standard defines
        unsafe {
            while let Some(f) = *p {
                f();
                p = p.add(1);
            }
        }
    }
    crate::dpi::note_loaded_since(&before);
}

/// `tf_dofinish` (`veriuser.h`): as `vpi_control(vpiFinish)`.
#[no_mangle]
pub extern "C" fn tf_dofinish() -> c_int {
    fx_vpi_control(FINISH, 1);
    0
}

/// `tf_dostop`: as `vpi_control(vpiStop)`.
#[no_mangle]
pub extern "C" fn tf_dostop() -> c_int {
    fx_vpi_control(STOP, 1);
    0
}

/// The addresses of the VPI functions: referenced so the linker keeps them in the program,
/// where the libraries it loads find them.
pub fn exports() -> Vec<*const c_void> {
    vec![
        vpi_handle_by_name as *const c_void,
        vpi_handle_by_index as *const c_void,
        vpi_handle as *const c_void,
        vpi_iterate as *const c_void,
        vpi_scan as *const c_void,
        vpi_get as *const c_void,
        vpi_get64 as *const c_void,
        vpi_get_str as *const c_void,
        vpi_get_value as *const c_void,
        vpi_put_value as *const c_void,
        vpi_get_time as *const c_void,
        vpi_get_vlog_info as *const c_void,
        vpi_chk_error as *const c_void,
        vpi_compare_objects as *const c_void,
        vpi_release_handle as *const c_void,
        vpi_free_object as *const c_void,
        vpi_flush as *const c_void,
        vpi_mcd_flush as *const c_void,
        fx_vpi_write as *const c_void,
        fx_vpi_control as *const c_void,
        tf_dofinish as *const c_void,
        tf_dostop as *const c_void,
        vpi_register_cb as *const c_void,
        vpi_remove_cb as *const c_void,
        vpi_get_cb_info as *const c_void,
        vpi_register_systf as *const c_void,
        vpi_get_systf_info as *const c_void,
        vpi_put_userdata as *const c_void,
        vpi_get_userdata as *const c_void,
    ]
}
