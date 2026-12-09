/* C side of dpi_call.v */
#include <string.h>
#include <stdio.h>
#include "svdpi.h"

int c_add(int a, int b) { return a + b; }
char c_byte(char a) { return (char)(a - 1); }
short c_short(short a) { return (short)(a * 2); }
long long c_long(long long a) { return a * 3; }
double c_real(double a, int k, double b) { return a * k + b; }
float c_short_real(float a) { return a / 2; }
svBit c_bit(svBit a) { return !a; }
svLogic c_logic(svLogic a) { return a == sv_x ? sv_z : a; }
void c_outs(int a, int *b, double *r, char *c, svLogic *l) { *b = a + 1; *r = a / 4.0; *c = (char)a; *l = sv_x; }
void c_inout(int *a) { *a = *a * 10; }
int c_strlen(const char *s) { return (int)strlen(s); }
const char *c_str(int k) { return k ? "yes" : "no"; }
void c_str_out(const char **s) { *s = "from C"; }
void *c_handle(void *p) { return (char *)p + 8; }
void c_vec(const svBitVecVal *a, svBitVecVal *b) { b[0] = ~a[0]; b[1] = a[1] + 1; b[2] = a[2] & 0xf; }
void c_lvec(const svLogicVecVal *a, svLogicVecVal *b) { b[0].aval = a[0].aval; b[0].bval = a[0].bval ^ 1; }
svBit c_bitsel(const svBitVecVal *a, int i) { return svGetBitselBit(a, i); }
void c_print(int k) { printf("C says %d\n", k); }
int c_many(int a, int b, int c, int d, int e, int f, int g, int h, double x, int i) { return a + b + c + d + e + f + g + h + (int)x + i; }
