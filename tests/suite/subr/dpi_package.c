/* C side of dpi_package.v */
#include "svdpi.h"

int pkg_scale(int a) { return a * 3; }
long long pkg_acc(long long a, long long b) { return a + b; }
void pkg_split(const svBitVecVal *v, int *hi, int *lo) { *hi = (int)v[1]; *lo = (int)v[0]; }
