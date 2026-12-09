/* C side of dpi_open_array.v */
#include "svdpi.h"

int c_osum(const svOpenArrayHandle h) {
  int s = 0;
  for (int i = svLow(h, 1); i <= svHigh(h, 1); i++) s += *(int *)svGetArrElemPtr1(h, i);
  return s * 100 + svSize(h, 1);
}
void c_ofill(const svOpenArrayHandle h) {
  int *p = (int *)svGetArrayPtr(h);
  for (int i = 0; i < svSize(h, 1); i++) p[i] = i * i;
}
int c_obits(const svOpenArrayHandle h) {
  /* bit [11:0] elements: packed dimension 0 */
  svBitVecVal v;
  svGetBitArrElemVecVal(&v, h, 1);
  v += 1;
  svPutBitArrElemVecVal(h, &v, 0);
  return svLeft(h, 0) * 100 + svRight(h, 0) + svSizeOfArray(h) * 1000;
}
void c_ologic(const svOpenArrayHandle h) {
  svPutLogicArrElem1(h, sv_x, 0);
  svPutLogicArrElem(h, svGetLogicArrElem(h, 2) == sv_z ? sv_1 : sv_0, 1);
}
double c_oreal(const svOpenArrayHandle h) {
  double s = 0;
  for (int i = 0; i < svSize(h, 1); i++) s += ((double *)svGetArrayPtr(h))[i];
  return s;
}
