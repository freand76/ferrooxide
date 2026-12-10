/* C side of vpi_values.v: VPI calls made inside DPI-C calls */
#include <stdio.h>
#include <string.h>
#include "vpi_user.h"
#include "svdpi.h"

static vpiHandle h(const char *n) {
  vpiHandle x = vpi_handle_by_name((PLI_BYTE8 *)n, NULL);
  if (!x) vpi_printf("%s: not found\n", n);
  return x;
}

static void show(const char *n) {
  vpiHandle x = vpi_handle_by_name((PLI_BYTE8 *)n, NULL);
  if (!x) { vpi_printf("%s: not found\n", n); return; }
  s_vpi_value v = {vpiBinStrVal};
  vpi_get_value(x, &v);
  const char *b = v.value.str;
  s_vpi_value hx = {vpiHexStrVal}, d = {vpiDecStrVal}, i = {vpiIntVal};
  vpi_get_value(x, &hx);
  vpi_get_value(x, &d);
  vpi_get_value(x, &i);
  vpi_printf("%s (%s, %s, size %d, signed %d): b%s h%s d%s i%d\n", vpi_get_str(vpiFullName, x), vpi_get_str(vpiName, x),
             vpi_get_str(vpiType, x), vpi_get(vpiSize, x), vpi_get(vpiSigned, x), b, hx.value.str, d.value.str, i.value.integer);
  vpi_release_handle(x);
}

void probe(void) {
  show("top.a");
  show("top.s");
  show("top.u.q");
  show("top.w");
  show("top.mem[2]");
  show("top.a[3]");
  show("top.mem[1][0]");
  show("top.nope");
  show("top.mem[9]");
  vpiHandle top = h("top"), u = vpi_handle_by_name("u", top);
  vpi_printf("module %s of %s, top %d; q in %s\n", vpi_get_str(vpiFullName, u), vpi_get_str(vpiDefName, u), vpi_get(vpiTopModule, top),
             vpi_get_str(vpiFullName, vpi_handle(vpiScope, vpi_handle_by_name("q", u))));
  vpi_printf("array: type %s size %d; element 3 via index: %s\n", vpi_get_str(vpiType, h("top.mem")), vpi_get(vpiSize, h("top.mem")),
             vpi_get_str(vpiFullName, vpi_handle_by_index(h("top.mem"), 3)));
  PLI_INT32 types[] = {vpiNet, vpiReg, vpiIntegerVar, vpiRealVar, vpiStringVar, vpiRegArray};
  for (int k = 0; k < 6; k++) {
    vpiHandle it = vpi_iterate(types[k], top), x;
    vpi_printf("type %d:", types[k]);
    while (it && (x = vpi_scan(it))) vpi_printf(" %s", vpi_get_str(vpiName, x));
    vpi_printf("\n");
  }
  vpiHandle it = vpi_iterate(vpiModule, NULL), x;
  while ((x = vpi_scan(it))) vpi_printf("top module %s\n", vpi_get_str(vpiName, x));
  s_vpi_value v = {vpiVectorVal};
  vpi_get_value(h("top.big"), &v);
  vpi_printf("big: %08x/%08x %08x/%08x %08x/%08x\n", v.value.vector[2].aval, v.value.vector[2].bval, v.value.vector[1].aval,
             v.value.vector[1].bval, v.value.vector[0].aval, v.value.vector[0].bval);
  v.format = vpiStringVal;
  vpi_get_value(h("top.txt"), &v);
  vpi_printf("txt as string: %s\n", v.value.str);
  vpi_get_value(h("top.str"), &v);
  vpi_printf("str: %s\n", v.value.str);
  v.format = vpiRealVal;
  vpi_get_value(h("top.r"), &v);
  vpi_printf("r: %g\n", v.value.real);
  v.format = vpiObjTypeVal;
  vpi_get_value(h("top.r"), &v);
  vpi_printf("r as its own type: format %d\n", v.format);
  s_vpi_time t = {vpiSimTime};
  vpi_get_time(NULL, &t);
  vpi_printf("time %u, precision %d\n", t.low, vpi_get(vpiTimePrecision, NULL));
}

void poke(void) {
  s_vpi_value v = {vpiIntVal};
  v.value.integer = 0x5a;
  vpi_put_value(h("top.a"), &v, NULL, vpiNoDelay);
  v.format = vpiHexStrVal;
  v.value.str = "1x";
  vpi_put_value(h("top.mem[1]"), &v, NULL, vpiNoDelay);
  v.format = vpiScalarVal;
  v.value.scalar = vpi1;
  vpi_put_value(h("top.a[0]"), &v, NULL, vpiNoDelay);
  v.format = vpiBinStrVal;
  v.value.str = "z1z0";
  vpi_put_value(h("top.mem[3][3:0]"), &v, NULL, vpiNoDelay);
  vpi_put_value(h("top.mem[3]"), &v, NULL, vpiNoDelay);
  s_vpi_vecval vec[3] = {{0x11111111, 0}, {0x22222222, 0xffff0000}, {0x3, 0}};
  v.format = vpiVectorVal;
  v.value.vector = vec;
  vpi_put_value(h("top.big"), &v, NULL, vpiNoDelay);
  v.format = vpiRealVal;
  v.value.real = -0.125;
  vpi_put_value(h("top.r"), &v, NULL, vpiNoDelay);
  v.format = vpiDecStrVal;
  v.value.str = "-3";
  vpi_put_value(h("top.s"), &v, NULL, vpiNoDelay);
  v.format = vpiStringVal;
  v.value.str = "Hi";
  vpi_put_value(h("top.txt"), &v, NULL, vpiNoDelay);
  /* errors */
  s_vpi_error_info e;
  v.format = vpiIntVal;
  v.value.integer = 1;
  vpi_put_value(h("top.mem"), &v, NULL, vpiNoDelay);
  if (vpi_chk_error(&e)) vpi_printf("error level %d: %s\n", e.level, e.message);
  s_vpi_time t = {vpiSimTime, 0, 5};
  vpi_put_value(h("top.a"), &v, &t, vpiInertialDelay);
  if (vpi_chk_error(&e)) vpi_printf("error level %d: %s\n", e.level, e.message);
  vpi_get(vpiSize, h("top.a"));
  vpi_printf("then: %d\n", vpi_chk_error(NULL));
}

void force_w(int on) {
  s_vpi_value v = {vpiIntVal};
  v.value.integer = 7;
  vpi_put_value(h("top.w"), &v, NULL, on ? vpiForceFlag : vpiReleaseFlag);
}

/* an imported task: its foreign code runs on a thread of its own; it waits */
extern int sv_wait(int n);
int watch(int n) {
  for (int k = 0; k < n; k++) {
    sv_wait(1);
    s_vpi_value v = {vpiDecStrVal};
    vpi_get_value(h("top.count"), &v);
    s_vpi_time t = {vpiSimTime};
    vpi_get_time(NULL, &t);
    vpi_printf("watch at %u: count %s\n", t.low, v.value.str);
  }
  return 0;
}
