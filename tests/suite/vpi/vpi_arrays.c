/* C side of vpi_arrays.v: dimensions, subarrays and elements of unpacked arrays */
#include <stddef.h>
#include "vpi_user.h"

static vpiHandle h(const char *n) { return vpi_handle_by_name((PLI_BYTE8 *)n, NULL); }

static int bound(int rel, vpiHandle o) {
  s_vpi_value v = {vpiIntVal};
  vpi_get_value(vpi_handle(rel, o), &v);
  return v.value.integer;
}

static void show(vpiHandle o) {
  vpi_printf("%s: %s size %d [%d:%d] ranges", vpi_get_str(vpiFullName, o), vpi_get_str(vpiType, o), vpi_get(vpiSize, o),
             bound(vpiLeftRange, o), bound(vpiRightRange, o));
  vpiHandle it = vpi_iterate(vpiRange, o), r;
  while (it && (r = vpi_scan(it))) vpi_printf(" [%d:%d]", bound(vpiLeftRange, r), bound(vpiRightRange, r));
  vpi_printf("\n");
}

static void elems(vpiHandle o, int ty) {
  vpi_printf("  elements of %s:", vpi_get_str(vpiName, o));
  vpiHandle it = vpi_iterate(ty, o), x;
  while (it && (x = vpi_scan(it))) {
    s_vpi_value v = {vpiIntVal};
    vpi_printf(" %s", vpi_get_str(vpiName, x));
    if (vpi_get(vpiType, x) != vpiRegArray && vpi_get(vpiType, x) != vpiNetArray) {
      vpi_get_value(x, &v);
      vpi_printf("=%d", v.value.integer);
    }
  }
  vpi_printf("\n");
}

void probe(void) {
  show(h("top.down"));
  show(h("top.up"));
  show(h("top.two"));
  show(h("top.nets"));
  vpiHandle row = vpi_handle_by_index(h("top.two"), 1);
  show(row);
  elems(h("top.up"), vpiReg);
  elems(h("top.two"), vpiReg);
  elems(row, vpiReg);
  vpiHandle e = vpi_handle_by_index(row, 29);
  s_vpi_value v = {vpiIntVal};
  vpi_get_value(e, &v);
  vpi_printf("%s = %d, by name %s, parent %s, its parent %s\n", vpi_get_str(vpiFullName, e), v.value.integer,
             vpi_compare_objects(e, h("top.two[1][29]")) ? "same" : "differs", vpi_get_str(vpiFullName, vpi_handle(vpiParent, e)),
             vpi_get_str(vpiFullName, vpi_handle(vpiParent, row)));
  vpi_printf("out of range: %s %s %s\n", h("top.two[2]") ? "found" : "none", h("top.two[0][27]") ? "found" : "none",
             vpi_handle_by_index(h("top.down"), 3) ? "found" : "none");
  show(h("top.p3"));
  show(h("top.p3[1]"));
  show(h("top.pm[5]"));
  vpiHandle q = vpi_handle_by_index(vpi_handle_by_index(h("top.p3"), 1), 2);
  s_vpi_value b = {vpiBinStrVal};
  vpi_get_value(q, &b);
  vpi_printf("%s: %s size %d = %s; p3[0][0][3] %s %d\n", vpi_get_str(vpiFullName, q), vpi_get_str(vpiType, q), vpi_get(vpiSize, q),
             b.value.str, vpi_get_str(vpiType, h("top.p3[0][0][3]")), vpi_get(vpiSize, h("top.p3[0][0][3]")));
  show(h("top.ps"));
  vpiHandle st = vpi_handle_by_index(vpi_handle_by_index(h("top.ps"), 0), 1);
  s_vpi_value hx = {vpiHexStrVal};
  vpi_get_value(st, &hx);
  vpi_printf("%s: %s size %d packed %d = %s\n", vpi_get_str(vpiFullName, st), vpi_get_str(vpiType, st), vpi_get(vpiSize, st),
             vpi_get(vpiPacked, st), hx.value.str);
  b.value.str = "101";
  vpi_put_value(h("top.pm[4][1]"), &b, NULL, vpiNoDelay);
  v.value.integer = 99;
  vpi_put_value(e, &v, NULL, vpiNoDelay);
  v.value.integer = 55;
  vpi_put_value(vpi_handle_by_index(h("top.down"), 5), &v, NULL, vpiNoDelay);
}
