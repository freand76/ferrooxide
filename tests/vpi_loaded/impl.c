/* The library boot.c loads: at time 1 it forces top.r, which the design drives. */
#include <stddef.h>
#include "vpi_user.h"

static PLI_INT32 force(p_cb_data d) {
  (void)d;
  s_vpi_value v = {vpiIntVal};
  v.value.integer = 5;
  vpi_put_value(vpi_handle_by_name("top.r", NULL), &v, NULL, vpiForceFlag);
  return 0;
}

void impl_entry(void) {
  s_vpi_time t = {vpiSimTime, 0, 1};
  s_cb_data c = {cbAfterDelay, force, NULL, &t, NULL};
  vpi_register_cb(&c);
}
