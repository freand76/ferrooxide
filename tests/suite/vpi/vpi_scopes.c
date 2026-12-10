/* C side of vpi_scopes.v: parameters, generate and named blocks, part selects */
#include <stddef.h>
#include "vpi_user.h"

static vpiHandle h(const char *n) { return vpi_handle_by_name((PLI_BYTE8 *)n, NULL); }

static void param(const char *n) {
  vpiHandle p = h(n);
  if (!p) { vpi_printf("%s: not found\n", n); return; }
  s_vpi_value v = {vpiObjTypeVal};
  vpi_get_value(p, &v);
  vpi_printf("%s: %s size %d local %d const type %d", vpi_get_str(vpiFullName, p), vpi_get_str(vpiType, p), vpi_get(vpiSize, p),
             vpi_get(vpiLocalParam, p), vpi_get(vpiConstType, p));
  if (v.format == vpiRealVal) vpi_printf(" = %g\n", v.value.real);
  else if (vpi_get(vpiConstType, p) == vpiStringConst) {
    s_vpi_value t = {vpiStringVal};
    vpi_get_value(p, &t);
    vpi_printf(" = \"%s\"\n", t.value.str);
  } else {
    s_vpi_value d = {vpiDecStrVal};
    vpi_get_value(p, &d);
    vpi_printf(" = %s\n", d.value.str);
  }
}

static void tree(vpiHandle s, int depth) {
  vpiHandle it = vpi_iterate(vpiInternalScope, s), x;
  while (it && (x = vpi_scan(it))) {
    vpi_printf("%*s%s %s", 2 * depth, "", vpi_get_str(vpiType, x), vpi_get_str(vpiName, x));
    vpiHandle n = vpi_iterate(vpiReg, x), y;
    while (n && (y = vpi_scan(n))) vpi_printf(" reg:%s", vpi_get_str(vpiName, y));
    vpi_printf(" (module %s)\n", vpi_get_str(vpiFullName, vpi_handle(vpiModule, x)));
    tree(x, depth + 1);
  }
}

void probe(void) {
  param("top.W");
  param("top.L");
  param("top.R");
  param("top.S");
  param("top.u.D");
  param("p::K");
  vpiHandle it = vpi_iterate(vpiParameter, h("top")), x;
  vpi_printf("parameters of top:");
  while (it && (x = vpi_scan(it))) vpi_printf(" %s", vpi_get_str(vpiName, x));
  vpi_printf("\n");
  s_vpi_value v = {vpiIntVal};
  v.value.integer = 3;
  vpi_put_value(h("top.W"), &v, NULL, vpiNoDelay);
  s_vpi_error_info e;
  if (vpi_chk_error(&e)) vpi_printf("error: %s\n", e.message);
  tree(h("top"), 0);
  it = vpi_iterate(vpiInstance, NULL);
  vpi_printf("instances:");
  while (it && (x = vpi_scan(it))) vpi_printf(" %s %s", vpi_get_str(vpiType, x), vpi_get_str(vpiName, x));
  vpi_printf("\n");
  vpi_printf("top.g[1].r: %s\n", vpi_get_str(vpiFullName, h("top.g[1].r")));

  vpiHandle ps = h("top.a[5:2]");
  s_vpi_value b = {vpiBinStrVal};
  vpi_get_value(ps, &b);
  vpi_printf("%s: %s size %d = %s\n", vpi_get_str(vpiFullName, ps), vpi_get_str(vpiType, ps), vpi_get(vpiSize, ps), b.value.str);
  vpi_get_value(h("top.m[1][7:4]"), &b);
  vpi_printf("top.m[1][7:4] = %s; top.a[9:0] %s\n", b.value.str, h("top.a[9:0]") ? "found" : "not found");
  b.value.str = "0z1x";
  vpi_put_value(ps, &b, NULL, vpiNoDelay);
  b.value.str = "0110";
  vpi_put_value(h("top.m[1][3:0]"), &b, NULL, vpiNoDelay);
  s_vpi_time t = {vpiSimTime, 0, 2};
  b.value.str = "11";
  vpi_put_value(h("top.a[1:0]"), &b, &t, vpiTransportDelay);
}
