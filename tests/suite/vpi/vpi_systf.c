/* C side of vpi_systf.v: system tasks and functions defined with vpi_register_systf */
#include <stdio.h>
#include <string.h>
#include "vpi_user.h"

static int sites;

/* $show(args...): each argument's type, size and value */
static PLI_INT32 show_compile(PLI_BYTE8 *ud) {
  vpiHandle call = vpi_handle(vpiSysTfCall, NULL);
  static int n;
  ++sites;
  vpi_put_userdata(call, (void *)(long)++n);
  return 0;
}

static PLI_INT32 show_call(PLI_BYTE8 *ud) {
  vpiHandle call = vpi_handle(vpiSysTfCall, NULL);
  vpi_printf("%s #%ld (%s) in %s line %d:", vpi_get_str(vpiName, call), (long)vpi_get_userdata(call), ud,
             vpi_get_str(vpiFullName, vpi_handle(vpiScope, call)), vpi_get(vpiLineNo, call));
  vpiHandle it = vpi_iterate(vpiArgument, call), a;
  while (it && (a = vpi_scan(it))) {
    PLI_INT32 t = vpi_get(vpiType, a);
    s_vpi_value v = {t == vpiConstant && vpi_get(vpiConstType, a) == vpiStringConst ? vpiStringVal : vpiObjTypeVal};
    vpi_get_value(a, &v);
    switch (v.format) {
    case vpiStringVal: vpi_printf(" [%d] \"%s\"", t, v.value.str); break;
    case vpiRealVal: vpi_printf(" [%d] %g", t, v.value.real); break;
    case vpiIntVal: vpi_printf(" [%d/%d] %d", t, vpi_get(vpiSize, a), v.value.integer); break;
    case vpiScalarVal: vpi_printf(" [%d] %d", t, v.value.scalar); break;
    default: {
      s_vpi_value h = {vpiHexStrVal};
      vpi_get_value(a, &h);
      vpi_printf(" [%d/%d] h%s", t, vpi_get(vpiSize, a), h.value.str);
    }
    }
  }
  vpi_printf("\n");
  return 0;
}

/* $incr(sig): adds one to its argument, a variable */
static PLI_INT32 incr_call(PLI_BYTE8 *ud) {
  vpiHandle it = vpi_iterate(vpiArgument, vpi_handle(vpiSysTfCall, NULL));
  vpiHandle a = vpi_scan(it);
  vpi_free_object(it);
  s_vpi_value v = {vpiIntVal};
  vpi_get_value(a, &v);
  v.value.integer++;
  vpi_put_value(a, &v, NULL, vpiNoDelay);
  return 0;
}

static int arg_int(vpiHandle it) {
  s_vpi_value v = {vpiIntVal};
  vpi_get_value(vpi_scan(it), &v);
  return v.value.integer;
}

/* $add(a, b): an int function */
static PLI_INT32 add_call(PLI_BYTE8 *ud) {
  vpiHandle call = vpi_handle(vpiSysTfCall, NULL);
  vpiHandle it = vpi_iterate(vpiArgument, call);
  int a = arg_int(it), b = arg_int(it);
  s_vpi_value v = {vpiIntVal};
  v.value.integer = a + b;
  vpi_put_value(call, &v, NULL, vpiNoDelay);
  return 0;
}

/* $half(x): a real function */
static PLI_INT32 half_call(PLI_BYTE8 *ud) {
  vpiHandle call = vpi_handle(vpiSysTfCall, NULL);
  vpiHandle it = vpi_iterate(vpiArgument, call);
  s_vpi_value v = {vpiRealVal};
  vpi_get_value(vpi_scan(it), &v);
  vpi_free_object(it);
  v.value.real /= 2;
  vpi_put_value(call, &v, NULL, vpiNoDelay);
  return 0;
}

/* $ones: a 40-bit function, all ones but an x in bit 0 */
static PLI_INT32 ones_size(PLI_BYTE8 *ud) { return 40; }
static PLI_INT32 ones_call(PLI_BYTE8 *ud) {
  s_vpi_value v = {vpiBinStrVal};
  char s[41];
  memset(s, '1', 40);
  s[39] = 'x';
  s[40] = 0;
  v.value.str = s;
  vpi_put_value(vpi_handle(vpiSysTfCall, NULL), &v, NULL, vpiNoDelay);
  return 0;
}

/* $now: a time function */
static PLI_INT32 now_call(PLI_BYTE8 *ud) {
  s_vpi_time t = {vpiSimTime};
  vpi_get_time(NULL, &t);
  s_vpi_value v = {vpiIntVal};
  v.value.integer = t.low * 1000;
  vpi_put_value(vpi_handle(vpiSysTfCall, NULL), &v, NULL, vpiNoDelay);
  return 0;
}

/* $watch(sig): reports its changes from then on */
static PLI_INT32 on_change(p_cb_data d) {
  vpi_printf("@%u %s -> %d\n", d->time->low, vpi_get_str(vpiName, d->obj), d->value->value.integer);
  return 0;
}
static PLI_INT32 watch_call(PLI_BYTE8 *ud) {
  vpiHandle it = vpi_iterate(vpiArgument, vpi_handle(vpiSysTfCall, NULL));
  static s_vpi_time t = {vpiSimTime};
  static s_vpi_value v = {vpiIntVal};
  s_cb_data d = {cbValueChange, on_change, vpi_scan(it), &t, &v, 0, NULL};
  vpi_free_object(it);
  vpi_free_object(vpi_register_cb(&d));
  return 0;
}

static PLI_INT32 at_start(p_cb_data d) {
  vpi_printf("%d calls of $show\n", sites);
  return 0;
}

static void reg(PLI_INT32 type, PLI_INT32 ft, const char *name, PLI_INT32 (*call)(PLI_BYTE8 *), PLI_INT32 (*comp)(PLI_BYTE8 *),
                PLI_INT32 (*size)(PLI_BYTE8 *), char *ud) {
  s_vpi_systf_data d = {type, ft, (PLI_BYTE8 *)name, call, comp, size, ud};
  vpi_register_systf(&d);
}

static void boot(void) {
  reg(vpiSysTask, 0, "$show", show_call, show_compile, NULL, "user data");
  reg(vpiSysTask, 0, "$incr", incr_call, NULL, NULL, NULL);
  reg(vpiSysTask, 0, "$watch", watch_call, NULL, NULL, NULL);
  reg(vpiSysFunc, vpiIntFunc, "$add", add_call, NULL, NULL, NULL);
  reg(vpiSysFunc, vpiRealFunc, "$half", half_call, NULL, NULL, NULL);
  reg(vpiSysFunc, vpiSizedFunc, "$ones", ones_call, NULL, ones_size, NULL);
  reg(vpiSysFunc, vpiTimeFunc, "$now", now_call, NULL, NULL, NULL);
  s_cb_data s = {cbStartOfSimulation, at_start};
  vpi_free_object(vpi_register_cb(&s));
}

void (*vlog_startup_routines[])(void) = {boot, 0};
