/* C side of dpi_array.v */
#include <string.h>
#include "svdpi.h"

int c_sum(const int *a) { int s = 0; for (int i = 0; i < 4; i++) s += a[i] * (i + 1); return s; }
void c_fill(int *a) { for (int i = 0; i < 4; i++) a[i] = 10 * i; }
void c_bytes(char *a) { for (int i = 0; i < 3; i++) a[i] = (char)(a[i] + 1); }
void c_reals(const double *a, double *b) { for (int i = 0; i < 2; i++) b[i] = a[i] * 2; }
void c_bits(svBit *a) { for (int i = 0; i < 4; i++) a[i] = !a[i]; }
void c_logics(svLogic *a) { a[0] = sv_x; a[1] = sv_z; a[2] = sv_1; }
void c_vecs(svBitVecVal *a) { for (int i = 0; i < 3; i++) { a[2 * i] += 1; a[2 * i + 1] = (unsigned)i; } }
void c_lvecs(svLogicVecVal *a) { for (int i = 0; i < 2; i++) { a[i].aval = a[i].aval ^ 0xf; a[i].bval = (unsigned)i; } }
int c_md(const int *a) { int s = 0; for (int i = 0; i < 6; i++) s = s * 10 + a[i]; return s; }
int c_strs(const char **in, const char **out) {
  out[0] = in[1];
  out[1] = "C";
  return (int)(strlen(in[0]) * 10 + strlen(in[1]));
}
