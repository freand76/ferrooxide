/* C side of dpi_many_args.v: more arguments than fit in registers, of mixed classes */
#include <stdint.h>
#include "svdpi.h"

long long sum_mixed(int i0, double d0, char c1, float f0, int i2, double d1, short s3, int i4,
                    double d2, double d3, int i5, int i6, double d4, int i7, int i8, double d5,
                    int i9, double d6, int i10, double d7, int i11, double d8, float f1, int i12,
                    long long i13, double d9, int i14, int i15, int i16, const char *s,
                    int i17, float f2, int *out) {
  long long a = i0 + c1 + i2 + s3 + i4 + i5 + i6 + i7 + i8 + i9 + i10 + i11 + i12 + i13 + i14 + i15 + i16 + i17;
  double b = d0 + d1 + d2 + d3 + d4 + d5 + d6 + d7 + d8 + d9;
  float f = f0 + f1 + f2;
  int n = 0;
  while (s[n]) n++;
  *out = n;
  return a * 1000000 + (long long)(b * 100) * 100 + (long long)f;
}

/* the arguments' positions: each weighted by its place */
double weigh(double a, double b, double c, double d, double e, double f, double g, double h,
             double i, double j, double k, int x, double l) {
  return a * 1 + b * 2 + c * 3 + d * 4 + e * 5 + f * 6 + g * 7 + h * 8 + i * 9 + j * 10 + k * 11 + l * 12 + x * 1000;
}

float halve(float a, float b, float c, float d, float e, float f, float g, float h, float i, float j) {
  return (a + b + c + d + e + f + g + h + i + j) / 2;
}
