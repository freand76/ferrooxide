/* C side of dpi_struct_arrays.v: struct members that are arrays or packed arrays */
#include <stdio.h>
#include <string.h>
#include "svdpi.h"

typedef struct {
  int a[3];
  char tag;
  svLogic l[2];
  svBitVecVal p[1]; /* bit [1:0][7:0] */
  svLogicVecVal q[2][1]; /* logic [7:0] q[2] */
} rec_t;

int c_check(const rec_t *s) {
  int e = 0;
  if (s->a[0] != 10 || s->a[1] != 20 || s->a[2] != 30) { printf("FAILED a %d %d %d\n", s->a[0], s->a[1], s->a[2]); e++; }
  if (s->tag != 'T') { printf("FAILED tag\n"); e++; }
  if (s->l[0] != sv_1 || s->l[1] != sv_x) { printf("FAILED l %d %d\n", s->l[0], s->l[1]); e++; }
  if (s->p[0] != 0xbeef) { printf("FAILED p %x\n", s->p[0]); e++; }
  if (s->q[0][0].aval != 0x12 || s->q[1][0].bval != 0xff) { printf("FAILED q\n"); e++; }
  return e;
}

void c_make(rec_t *s) {
  for (int k = 0; k < 3; k++) s->a[k] = -k;
  s->tag = 'M';
  s->l[0] = sv_z;
  s->l[1] = sv_0;
  s->p[0] = 0x1234;
  s->q[0][0].aval = 0xaa; s->q[0][0].bval = 0;
  s->q[1][0].aval = 0x0f; s->q[1][0].bval = 0x0f;
}
