/* C side of vpi_ports.v: the ports of instances */
#include <stddef.h>
#include "vpi_user.h"

static void ports(const char *inst) {
  vpiHandle m = vpi_handle_by_name((PLI_BYTE8 *)inst, NULL);
  vpiHandle it = vpi_iterate(vpiPort, m), p;
  vpi_printf("%s (%s):\n", inst, vpi_get_str(vpiDefName, m));
  while (it && (p = vpi_scan(it))) {
    s_vpi_value v = {vpiHexStrVal};
    vpi_get_value(p, &v);
    vpiHandle low = vpi_handle(vpiLowConn, p);
    vpi_printf("  %d %s %s dir %d size %d = %s; inside %s (%s); in %s\n", vpi_get(vpiPortIndex, p), vpi_get_str(vpiType, p),
               vpi_get_str(vpiName, p), vpi_get(vpiDirection, p), vpi_get(vpiSize, p), v.value.str,
               vpi_get_str(vpiFullName, low), vpi_get_str(vpiType, low), vpi_get_str(vpiFullName, vpi_handle(vpiModule, p)));
  }
}

void probe(void) {
  ports("top.a");
  ports("top.b");
  ports("top.a.inner");
}
