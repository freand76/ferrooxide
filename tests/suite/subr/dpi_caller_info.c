/* C side of dpi_caller_info.v */
#include <stdio.h>
#include "svdpi.h"

void where(void) {
  const char *f = 0;
  int l = 0;
  int r = svGetCallerInfo(&f, &l);
  printf("%d %s:%d\n", r, f ? f : "-", l);
}

void where_plain(void) { where(); }
