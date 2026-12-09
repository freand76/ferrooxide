/* A prebuilt DPI-C library for sv_lib.v (crates/ferrooxide/tests/cli.rs builds it) */
#include "svdpi.h"

int lib_mul(int a, int b) { return a * b; }
svLogic lib_bit(const svLogicVecVal *v, int i) { return svGetBitselLogic(v, i); }
