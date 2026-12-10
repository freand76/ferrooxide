/* C side of vpi_delay.v: delayed vpi_put_value */
#include <stddef.h>
#include "vpi_user.h"

static void put(const char *n, int val, int delay, PLI_INT32 flag) {
  s_vpi_value v = {vpiIntVal};
  v.value.integer = val;
  s_vpi_time t = {vpiSimTime, 0, delay};
  vpi_put_value(vpi_handle_by_name((PLI_BYTE8 *)n, NULL), &v, &t, flag);
}

void schedule(void) {
  put("top.a", 1, 5, vpiTransportDelay);
  put("top.a", 2, 10, vpiTransportDelay);
  /* inertial: the second write cancels the first */
  put("top.b", 3, 5, vpiInertialDelay);
  put("top.b", 4, 8, vpiInertialDelay);
  put("top.m[1]", 0x55, 3, vpiInertialDelay);
  put("top.c[2]", 1, 4, vpiTransportDelay);
  put("top.d", 9, 0, vpiInertialDelay);
}
