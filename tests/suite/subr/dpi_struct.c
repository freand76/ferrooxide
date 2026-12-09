/* C side of dpi_struct.v */
#include <string.h>
#include "svdpi.h"

typedef struct { int x; double y; } inner_t;
typedef struct {
  char c;
  int i;
  svBit b;
  svLogic l;
  double r;
  float f;
  svBitVecVal v[2];      /* bit [39:0] */
  svLogicVecVal lv[1];   /* logic [3:0] */
  const char *s;
  inner_t in;
  long long q;
} rec_t;

int c_check(const rec_t *r) {
  return r->c == -3 && r->i == 100000 && r->b == 1 && r->l == sv_x && r->r == 2.5 && r->f == 0.5f &&
         r->v[0] == 0x89abcdef && r->v[1] == 0x12 && r->lv[0].aval == 0xa && r->lv[0].bval == 0x1 &&
         strcmp(r->s, "hi") == 0 && r->in.x == 7 && r->in.y == -1.0 && r->q == -2;
}

void c_change(rec_t *r) {
  r->c += 1;
  r->i *= 2;
  r->b = 0;
  r->l = sv_z;
  r->r = 4.0;
  r->f = 1.5f;
  r->v[0] = 1; r->v[1] = 0xff;
  r->lv[0].aval = 0x3; r->lv[0].bval = 0;
  r->s = "C";
  r->in.x = 8;
  r->in.y = 0.25;
  r->q = 1LL << 40;
}

typedef struct { short a; char b; } small_t;
int c_sum(const small_t *v) { int s = 0; for (int i = 0; i < 3; i++) s += v[i].a * 10 + v[i].b; return s; }

/* an exported function taking a struct */
extern int sv_inner(const inner_t *p, inner_t *q);
int c_call_export(void) {
  inner_t a = {3, 1.5}, b = {0, 0};
  int r = sv_inner(&a, &b);
  return r == 4 && b.x == 6 && b.y == 3.0;
}
