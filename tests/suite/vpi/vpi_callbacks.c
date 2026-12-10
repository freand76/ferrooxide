/* C side of vpi_callbacks.v: VPI callbacks, registered by a startup routine */
#include <stdio.h>
#include "vpi_user.h"

static vpiHandle h(const char *n) { return vpi_handle_by_name((PLI_BYTE8 *)n, NULL); }

static int changes;
static vpiHandle count_cb;

static PLI_INT32 on_change(p_cb_data d) {
  vpi_printf("@%u change %s = %s (%s)\n", d->time->low, vpi_get_str(vpiFullName, d->obj), d->value->value.str, d->user_data);
  if (++changes == 3 && count_cb) {
    vpi_printf("removing the count callback: %d\n", vpi_remove_cb(count_cb));
    count_cb = NULL;
  }
  return 0;
}

static vpiHandle watch(const char *n, PLI_INT32 fmt, char *tag) {
  static s_vpi_time t = {vpiSimTime};
  static s_vpi_value v;
  v.format = fmt;
  s_cb_data d = {cbValueChange, on_change, h(n), &t, &v, 0, tag};
  return vpi_register_cb(&d);
}

static PLI_INT32 on_rw(p_cb_data d) {
  s_vpi_value v = {vpiIntVal};
  vpi_get_value(h("top.count"), &v);
  vpi_printf("@%u read-write: count %d; d := 100\n", d->time->low, v.value.integer);
  v.value.integer = 100;
  vpi_put_value(h("top.d"), &v, NULL, vpiNoDelay);
  return 0;
}

static PLI_INT32 on_ro(p_cb_data d) {
  s_vpi_value v = {vpiIntVal};
  vpi_get_value(h("top.d"), &v);
  s_vpi_value q = {vpiIntVal};
  vpi_get_value(h("top.q"), &q);
  vpi_printf("@%u read-only: d %d q %d (%s)\n", d->time->low, v.value.integer, q.value.integer, d->user_data);
  return 0;
}

static PLI_INT32 on_delay(p_cb_data d) {
  vpi_printf("@%u after delay (%s)\n", d->time->low, d->user_data);
  s_vpi_time z = {vpiSimTime, 0, 0};
  s_cb_data rw = {cbReadWriteSynch, on_rw, NULL, &z, NULL, 0, NULL};
  vpi_free_object(vpi_register_cb(&rw));
  s_cb_data ro = {cbReadOnlySynch, on_ro, NULL, &z, NULL, 0, "same step"};
  vpi_free_object(vpi_register_cb(&ro));
  return 0;
}

static PLI_INT32 on_next(p_cb_data d) {
  s_vpi_time t = {vpiSimTime};
  vpi_get_time(NULL, &t);
  vpi_printf("@%u next time\n", t.low);
  return 0;
}

static PLI_INT32 on_start_time(p_cb_data d) {
  s_vpi_value v = {vpiIntVal};
  vpi_get_value(h("top.count"), &v);
  vpi_printf("@%u start of time: count %d\n", d->time->low, v.value.integer);
  return 0;
}

static PLI_INT32 on_start(p_cb_data d) {
  vpi_printf("start of simulation\n");
  count_cb = watch("top.count", vpiDecStrVal, "count");
  watch("top.mem[2]", vpiHexStrVal, "element");
  watch("top.v[1]", vpiBinStrVal, "bit");
  vpiHandle l = vpi_handle(vpiLeftRange, h("top.v")), r = vpi_handle(vpiRightRange, h("top.v"));
  s_vpi_value a = {vpiIntVal}, b = {vpiIntVal};
  vpi_get_value(l, &a);
  vpi_get_value(r, &b);
  vpi_printf("v is [%d:%d]\n", a.value.integer, b.value.integer);
  vpi_release_handle(l);
  vpi_release_handle(r);
  s_vpi_time t = {vpiSimTime, 0, 25};
  s_cb_data d1 = {cbAfterDelay, on_delay, NULL, &t, NULL, 0, "25"};
  vpi_free_object(vpi_register_cb(&d1));
  s_vpi_time t2 = {vpiSimTime, 0, 32};
  s_cb_data d2 = {cbAtStartOfSimTime, on_start_time, NULL, &t2, NULL, 0, NULL};
  vpi_free_object(vpi_register_cb(&d2));
  s_vpi_time t3 = {vpiSimTime, 0, 40};
  s_cb_data d3 = {cbReadOnlySynch, on_ro, NULL, &t3, NULL, 0, "40"};
  vpi_free_object(vpi_register_cb(&d3));
  s_cb_data d4 = {cbNextSimTime, on_next, NULL, NULL, NULL, 0, NULL};
  vpi_free_object(vpi_register_cb(&d4));
  return 0;
}

static PLI_INT32 on_end(p_cb_data d) {
  s_vpi_value v = {vpiIntVal};
  vpi_get_value(h("top.count"), &v);
  vpi_printf("end of simulation: count %d, %d changes\n", v.value.integer, changes);
  return 0;
}

static void boot(void) {
  s_cb_data s = {cbStartOfSimulation, on_start};
  vpi_free_object(vpi_register_cb(&s));
  s_cb_data e = {cbEndOfSimulation, on_end};
  vpi_free_object(vpi_register_cb(&e));
}

void (*vlog_startup_routines[])(void) = {boot, 0};
