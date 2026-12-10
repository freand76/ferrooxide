/* C side of dpi_open_multi.v: open arrays of several dimensions with the actual's bounds */
#include <stdio.h>
#include "svdpi.h"

static int errors;
#define CHECK(c) do { if (!(c)) { printf("FAILED line %d: %s\n", __LINE__, #c); errors++; } } while (0)

/* int a[][] given int x[2:0][5:7] = 10*i+j */
int grid(const svOpenArrayHandle a) {
  CHECK(svDimensions(a) == 2);
  CHECK(svLeft(a, 1) == 2 && svRight(a, 1) == 0 && svLow(a, 1) == 0 && svHigh(a, 1) == 2);
  CHECK(svIncrement(a, 1) == 1 && svSize(a, 1) == 3);
  CHECK(svLeft(a, 2) == 5 && svRight(a, 2) == 7 && svIncrement(a, 2) == -1 && svSize(a, 2) == 3);
  CHECK(svLeft(a, 0) == 31 && svRight(a, 0) == 0);
  CHECK(svSizeOfArray(a) == 9 * 4);
  for (int i = 0; i <= 2; i++)
    for (int j = 5; j <= 7; j++) {
      CHECK(*(int *)svGetArrElemPtr2(a, i, j) == 10 * i + j);
      CHECK(*(int *)svGetArrElemPtr(a, i, j) == 10 * i + j);
    }
  /* C's layout: the left index of each dimension first */
  int *p = (int *)svGetArrayPtr(a);
  CHECK(p[0] == 25 && p[1] == 26 && p[3] == 15 && p[8] == 7);
  /* outside the array, or the wrong number of indexes */
  CHECK(svGetArrElemPtr2(a, 3, 5) == 0 && svGetArrElemPtr2(a, 0, 4) == 0);
  CHECK(svGetArrElemPtr1(a, 0) == 0 && svGetArrElemPtr3(a, 0, 5, 0) == 0);
  *(int *)svGetArrElemPtr2(a, 1, 6) = -16;
  return errors;
}

/* logic a[][][] given logic m[0:1][1:0][0:2] */
int cube(const svOpenArrayHandle a) {
  CHECK(svDimensions(a) == 3);
  CHECK(svLeft(a, 3) == 0 && svRight(a, 3) == 2 && svLeft(a, 2) == 1 && svRight(a, 2) == 0);
  CHECK(svGetLogicArrElem3(a, 0, 0, 0) == sv_0 && svGetLogicArrElem3(a, 1, 1, 2) == sv_x);
  CHECK(svGetLogicArrElem(a, 0, 1, 1) == sv_1 && svGetLogicArrElem(a, 1, 0, 1) == sv_z);
  CHECK(svGetLogicArrElem3(a, 2, 0, 0) == sv_x);
  svPutLogicArrElem3(a, sv_z, 0, 0, 2);
  svPutLogicArrElem(a, sv_1, 1, 1, 0);
  return errors;
}

/* bit [11:0] a[][] given w[1:0][0:1] */
int words(const svOpenArrayHandle a) {
  svBitVecVal v = 0;
  svGetBitArrElem2VecVal(&v, a, 1, 0);
  CHECK(v == 0xabc);
  svGetBitArrElemVecVal(&v, a, 0, 1);
  CHECK(v == 0x123);
  v = 0xfed;
  svPutBitArrElem2VecVal(a, &v, 0, 0);
  svLogicVecVal l;
  svGetLogicArrElem2VecVal(&l, a, 1, 1);
  CHECK(l.aval == 0x456 && l.bval == 0);
  return errors;
}

/* output int a[] given int z[3:6] */
void fill(const svOpenArrayHandle a) {
  for (int i = svLow(a, 1); i <= svHigh(a, 1); i++) *(int *)svGetArrElemPtr1(a, i) = i * i;
}
