/* C side of vpi_func_result.v: the variables of a module */
#include <stddef.h>
#include "vpi_user.h"

void probe(void) {
  vpiHandle it = vpi_iterate(vpiReg, vpi_handle_by_name("top", NULL)), x;
  while (it && (x = vpi_scan(it))) vpi_printf("%s\n", vpi_get_str(vpiFullName, x));
}
