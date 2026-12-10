/* C side of vpi_types.v: the VPI types of SystemVerilog variables */
#include "vpi_user.h"
void types(void) {
  const char *n[] = {"top.i", "top.b", "top.s", "top.l", "top.bt", "top.t", "top.g", "top.w", "top.e", "top.st", "top.un", "top.ie"};
  for (int k = 0; k < 12; k++) {
    vpiHandle h = vpi_handle_by_name((PLI_BYTE8 *)n[k], 0);
    vpi_printf("%s %s %d %d\n", n[k], vpi_get_str(vpiType, h), vpi_get(vpiSize, h), vpi_get(vpiSigned, h));
  }
  vpiHandle it = vpi_iterate(vpiIntVar, vpi_handle_by_name("top", 0)), x;
  while (it && (x = vpi_scan(it))) vpi_printf("int var %s\n", vpi_get_str(vpiName, x));
}
