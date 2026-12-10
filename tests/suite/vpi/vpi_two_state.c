/* C side of vpi_two_state.v: x and z written to 2-state variables */
#include <stddef.h>
#include "vpi_user.h"

static vpiHandle h(const char *n) { return vpi_handle_by_name((PLI_BYTE8 *)n, NULL); }

static void put(const char *n, char *bits, int delay) {
  s_vpi_value v = {vpiBinStrVal};
  s_vpi_time t = {vpiSimTime, 0, delay};
  v.value.str = bits;
  vpi_put_value(h(n), &v, &t, delay ? vpiInertialDelay : vpiNoDelay);
}

void probe(void) {
  put("top.b4", "x1z1", 0);
  put("top.l4", "x1z1", 0);
  put("top.i", "zzzz1x", 1);
  s_vpi_value v = {vpiBinStrVal};
  vpi_get_value(h("top.b4"), &v);
  vpi_printf("b4 = %s\n", v.value.str);
  const char *n[] = {"top.one", "top.sc", "top.l4"};
  for (int k = 0; k < 3; k++)
    vpi_printf("%s: size %d scalar %d vector %d\n", n[k], vpi_get(vpiSize, h(n[k])), vpi_get(vpiScalar, h(n[k])), vpi_get(vpiVector, h(n[k])));
}
