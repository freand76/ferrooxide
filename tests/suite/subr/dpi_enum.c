/* C side of dpi_enum.v: enum arguments and results as their base types */
#include <stdio.h>
#include "svdpi.h"
int nx(int c) { return c + 1; }
void pr(char c, svBitVecVal *v) { printf("%d %x\n", c, *v); }
