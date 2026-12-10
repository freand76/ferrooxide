/* C side of vpi_coincident.v: re-registering in a callback */
#include <stddef.h>
#include "vpi_user.h"

static vpiHandle cb_a, cb_b;
static PLI_INT32 on_b(p_cb_data d);

static vpiHandle watch(const char *n, PLI_INT32 (*f)(p_cb_data)) {
  static s_vpi_time t = {vpiSimTime};
  static s_vpi_value v = {vpiIntVal};
  s_cb_data c = {cbValueChange, f, vpi_handle_by_name((PLI_BYTE8 *)n, NULL), &t, &v};
  return vpi_register_cb(&c);
}

static PLI_INT32 on_a(p_cb_data d) {
  vpi_printf("@%u a = %d: watching b anew\n", d->time->low, d->value->value.integer);
  vpi_remove_cb(cb_b);
  cb_b = watch("top.b", on_b);
  return 0;
}

static PLI_INT32 on_b(p_cb_data d) {
  vpi_printf("@%u b = %d\n", d->time->low, d->value->value.integer);
  return 0;
}

void start(void) {
  cb_a = watch("top.a", on_a);
  cb_b = watch("top.b", on_b);
}
