/* C side of dpi_export_array.v: unpacked array arguments of exported functions */
#include <stdio.h>
#include "svdpi.h"

extern int sv_sum(const int *a);
extern void sv_scale(int k, int *a);
extern void sv_rows(const svLogicVecVal *in, svLogicVecVal *out);
extern void sv_tick(int *a);

int c_run(void) {
  int errors = 0;
  /* int a[4]: C index 0 is the left bound */
  int a[4] = {1, 2, 3, 4};
  int s = sv_sum(a);
  if (s != 1 * 1 + 2 * 2 + 3 * 3 + 4 * 4) { printf("FAILED sum %d\n", s); errors++; }
  sv_scale(10, a);
  if (a[0] != 10 || a[3] != 40) { printf("FAILED scale %d %d\n", a[0], a[3]); errors++; }
  /* logic [7:0] m[0:1][2:0]: six elements, row by row from the left bounds */
  svLogicVecVal in[6], out[6];
  for (int k = 0; k < 6; k++) { in[k].aval = k + 1; in[k].bval = k == 5 ? 1 : 0; }
  sv_rows(in, out);
  for (int k = 0; k < 6; k++) {
    unsigned want = k == 5 ? 0xff : (k + 1) * 2;
    if (out[5 - k].aval != want || out[5 - k].bval != (k == 5 ? 0xff : 0)) {
      printf("FAILED rows %d: %x/%x\n", k, out[5 - k].aval, out[5 - k].bval);
      errors++;
    }
  }
  return errors;
}

/* an imported task calling an exported task with an inout array that waits */
void c_task(void) {
  int t[3] = {5, 6, 7};
  sv_tick(t);
  printf("tick: %d %d %d\n", t[0], t[1], t[2]);
}
