/* C side of vpi_strings.v: reading and writing string variables */
#include <stddef.h>
#include "vpi_user.h"

static vpiHandle h(const char *n) { return vpi_handle_by_name((PLI_BYTE8 *)n, NULL); }

static void put(const char *n, char *text, int delay) {
  s_vpi_value v = {vpiStringVal};
  s_vpi_time t = {vpiSimTime, 0, delay};
  v.value.str = text;
  vpi_put_value(h(n), &v, delay ? &t : NULL, delay ? vpiTransportDelay : vpiNoDelay);
  s_vpi_error_info e;
  if (vpi_chk_error(&e)) vpi_printf("error: %s\n", e.message);
}

void probe(void) {
  const char *names[] = {"top.sin", "top.sv", "top.sc"};
  for (int i = 0; i < 3; i++) {
    s_vpi_value v = {vpiStringVal};
    vpi_get_value(h(names[i]), &v);
    vpi_printf("%s: %s = '%s'\n", names[i], vpi_get_str(vpiType, h(names[i])), v.value.str);
  }
  put("top.sin", "bytes", 0);
  put("top.sv", "MODIFIED", 0);
  put("top.sc", "MODIFIED", 0);
  put("top.sv", "LATER", 2);
  s_vpi_value bad = {vpiIntVal};
  bad.value.integer = 3;
  vpi_put_value(h("top.sv"), &bad, NULL, vpiNoDelay);
  s_vpi_error_info e;
  if (vpi_chk_error(&e)) vpi_printf("error: %s\n", e.message);
}
