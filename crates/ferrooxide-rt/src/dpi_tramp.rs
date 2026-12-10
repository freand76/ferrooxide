//! Calls of imported DPI-C functions with any number of arguments: a trampoline compiled
//! per signature takes the arguments from arrays and calls the function with its exact C
//! prototype (each argument in its class and order, registers then stack as the platform's
//! C calling convention places them).

use crate::dpi::{Pass, RetPass};
use cranelift_codegen::ir::{types, AbiParam, InstBuilder, MemFlags};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{default_libcall_names, Module};
use std::collections::HashMap;
use std::sync::Mutex;

/// A trampoline: (function, integer-class arguments, floating-point ones) -> the result's
/// bits.
pub type Tramp = unsafe extern "C" fn(usize, *const u64, *const f64) -> u64;

/// A C prototype: its arguments and result.
type Proto = (Vec<Pass>, RetPass);

/// The trampolines compiled so far, by prototype (their code lives as long as the program).
static TRAMPS: Mutex<Option<HashMap<Proto, usize>>> = Mutex::new(None);

/// The trampoline for a C function taking `args` and returning `ret`.
pub fn tramp(args: &[Pass], ret: RetPass) -> Result<Tramp, String> {
    let mut g = TRAMPS.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    let key = (args.to_vec(), ret);
    let addr = match m.get(&key) {
        Some(&a) => a,
        None => {
            let a = build(args, ret)?;
            m.insert(key, a);
            a
        }
    };
    // SAFETY: `build` compiled a function of type `Tramp` at this address
    Ok(unsafe { std::mem::transmute::<usize, Tramp>(addr) })
}

/// Compile the trampoline for `args` and `ret`; its address.
fn build(args: &[Pass], ret: RetPass) -> Result<usize, String> {
    let mut flags = settings::builder();
    flags.set("opt_level", "speed").map_err(|e| e.to_string())?;
    flags.set("is_pic", "false").map_err(|e| e.to_string())?;
    let isa = cranelift_native::builder().map_err(|e| e.to_string())?.finish(settings::Flags::new(flags)).map_err(|e| e.to_string())?;
    let mut module = JITModule::new(JITBuilder::with_isa(isa, default_libcall_names()));
    let ptr = module.target_config().pointer_type();

    // the callee's prototype
    let mut callee = module.make_signature();
    for p in args {
        callee.params.push(AbiParam::new(match p {
            Pass::Int => types::I64,
            Pass::Double => types::F64,
            Pass::Float => types::F32,
        }));
    }
    match ret {
        RetPass::Int => callee.returns.push(AbiParam::new(types::I64)),
        RetPass::Double => callee.returns.push(AbiParam::new(types::F64)),
        RetPass::Float => callee.returns.push(AbiParam::new(types::F32)),
    }
    // the trampoline's own
    let mut sig = module.make_signature();
    sig.params.extend([AbiParam::new(ptr), AbiParam::new(ptr), AbiParam::new(ptr)]);
    sig.returns.push(AbiParam::new(types::I64));
    let id = module.declare_anonymous_function(&sig).map_err(|e| e.to_string())?;

    let mut ctx = module.make_context();
    ctx.func.signature = sig;
    let mut fctx = FunctionBuilderContext::new();
    {
        let mut b = FunctionBuilder::new(&mut ctx.func, &mut fctx);
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        b.seal_block(entry);
        let (f, ia, da) = (b.block_params(entry)[0], b.block_params(entry)[1], b.block_params(entry)[2]);
        let flags = MemFlags::trusted();
        let (mut ni, mut nd) = (0i32, 0i32);
        let mut vals = Vec::with_capacity(args.len());
        for p in args {
            let v = match p {
                Pass::Int => {
                    ni += 1;
                    b.ins().load(types::I64, flags, ia, 8 * (ni - 1))
                }
                Pass::Double => {
                    nd += 1;
                    b.ins().load(types::F64, flags, da, 8 * (nd - 1))
                }
                Pass::Float => {
                    // (a `float` in the low 32 bits of its double, `dpi::float_bits`; little-endian)
                    nd += 1;
                    b.ins().load(types::F32, flags, da, 8 * (nd - 1))
                }
            };
            vals.push(v);
        }
        let sref = b.import_signature(callee);
        let call = b.ins().call_indirect(sref, f, &vals);
        let r = b.inst_results(call)[0];
        let bits = match ret {
            RetPass::Int => r,
            RetPass::Double => b.ins().bitcast(types::I64, MemFlags::new(), r),
            RetPass::Float => {
                let x = b.ins().bitcast(types::I32, MemFlags::new(), r);
                b.ins().uextend(types::I64, x)
            }
        };
        b.ins().return_(&[bits]);
        b.finalize();
    }
    module.define_function(id, &mut ctx).map_err(|e| e.to_string())?;
    module.finalize_definitions().map_err(|e| e.to_string())?;
    let addr = module.get_finalized_function(id) as usize;
    // (the code stays: trampolines are kept for the program's life)
    std::mem::forget(module);
    Ok(addr)
}
