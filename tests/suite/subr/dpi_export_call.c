/* C side of dpi_export_call.v */
#include <string.h>
#include "svdpi.h"

extern int sv_add(int a, int b);
extern double sv_half(double x);
extern float sv_shalf(float x);
extern const char *sv_name(int k);
extern void sv_outs(int a, int *b, svLogicVecVal *v, const char **s);
extern void sv_vec(const svBitVecVal *v, int *lo);
extern int sv_count(void);
extern int sv_fact(int n);
extern svLogic sv_logic(svLogic a);
extern int sv_task(int a, int *b);
extern double sv_treal(double x);

int c_run(void) {
  int b = 0, lo = 0;
  svLogicVecVal v[1];
  const char *s = 0;
  svBitVecVal w[2] = {0x12345678, 0x3};
  int ok = 1;
  ok &= sv_add(40, 2) == 42;
  ok &= sv_half(3.0) == 1.5;
  ok &= sv_shalf(5.0f) == 2.5f;
  ok &= strcmp(sv_name(1), "one") == 0;
  sv_outs(7, &b, v, &s);
  ok &= b == 8 && v[0].aval == 0x5 && v[0].bval == 0x2 && strcmp(s, "out") == 0;
  sv_vec(w, &lo);
  ok &= lo == 0x78;
  ok &= sv_logic(sv_1) == sv_0 && sv_logic(sv_x) == sv_x;
  b = 0;
  ok &= sv_task(5, &b) == 0 && b == 50; /* (0: not disabled) */
  ok &= sv_treal(1.25) == 2.5;
  return ok;
}

/* recursion through an import */
int c_fact(int n) { return n <= 1 ? 1 : n * sv_fact(n - 1); }

/* the export of the instance svSetScope chooses */
int c_count_in(const char *inst) {
  svScope old = svSetScope(svGetScopeFromName(inst));
  int r = sv_count();
  svSetScope(old);
  return r;
}

/* the export of the import's own instance */
int c_count_here(void) { return sv_count(); }
