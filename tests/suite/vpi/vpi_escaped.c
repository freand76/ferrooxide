/* C side of vpi_escaped.v: escaped identifiers */
#include <stddef.h>
#include "vpi_user.h"

void probe(void) {
  vpiHandle top = vpi_handle_by_name("top", NULL);
  vpiHandle it = vpi_iterate(vpiReg, top), x;
  while (it && (x = vpi_scan(it))) vpi_printf("'%s' '%s'\n", vpi_get_str(vpiName, x), vpi_get_str(vpiFullName, x));
  vpiHandle w = vpi_handle_by_name("\\weird.signal[1] ", top);
  vpiHandle b = vpi_handle_by_name("top.\\weird.signal[1] [3]", NULL);
  vpi_printf("in scope: %s; bit: '%s' %s\n", w ? vpi_get_str(vpiFullName, w) : "none", b ? vpi_get_str(vpiName, b) : "none",
             b ? vpi_get_str(vpiType, b) : "");
  s_vpi_value v = {vpiIntVal};
  v.value.integer = 1;
  vpi_put_value(b, &v, NULL, vpiNoDelay);
}
