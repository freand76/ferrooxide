/* The variadic VPI functions (IEEE 1800-2017 38.x): formatted here, written and run by
 * ferrooxide (fx_vpi_write, fx_vpi_control). Compiled with foreign code. */
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "vpi_user.h"

extern PLI_INT32 fx_vpi_write(PLI_UINT32 mcd, const char *text);
extern PLI_INT32 fx_vpi_control(PLI_INT32 op, PLI_INT32 arg);

PLI_INT32 vpi_mcd_vprintf(PLI_UINT32 mcd, PLI_BYTE8 *format, va_list ap) {
  char small[512];
  va_list aq;
  va_copy(aq, ap);
  int n = vsnprintf(small, sizeof small, format, aq);
  va_end(aq);
  if (n < 0) return -1;
  if ((size_t)n < sizeof small) return fx_vpi_write(mcd, small) < 0 ? -1 : n;
  char *big = malloc((size_t)n + 1);
  if (!big) return -1;
  vsnprintf(big, (size_t)n + 1, format, ap);
  PLI_INT32 r = fx_vpi_write(mcd, big);
  free(big);
  return r < 0 ? -1 : n;
}

PLI_INT32 vpi_vprintf(PLI_BYTE8 *format, va_list ap) { return vpi_mcd_vprintf(1, format, ap); }

PLI_INT32 vpi_printf(PLI_BYTE8 *format, ...) {
  va_list ap;
  va_start(ap, format);
  PLI_INT32 r = vpi_mcd_vprintf(1, format, ap);
  va_end(ap);
  return r;
}

PLI_INT32 vpi_mcd_printf(PLI_UINT32 mcd, PLI_BYTE8 *format, ...) {
  va_list ap;
  va_start(ap, format);
  PLI_INT32 r = vpi_mcd_vprintf(mcd, format, ap);
  va_end(ap);
  return r;
}

/* vpiStop and vpiFinish take a diagnostic level */
PLI_INT32 vpi_control(PLI_INT32 operation, ...) {
  va_list ap;
  va_start(ap, operation);
  PLI_INT32 arg = (operation == vpiStop || operation == vpiFinish) ? va_arg(ap, PLI_INT32) : 0;
  va_end(ap);
  return fx_vpi_control(operation, arg);
}
