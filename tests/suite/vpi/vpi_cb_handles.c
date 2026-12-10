/* C side of vpi_cb_handles.v: 1000 chained cbAfterDelay callbacks */
#include <stddef.h>
#include "vpi_user.h"

static vpiHandle seen[1000];
static int nseen, fired;

static PLI_INT32 step(p_cb_data d);

static vpiHandle next(void) {
  s_vpi_time t = {vpiSimTime, 0, 1};
  s_cb_data c = {cbAfterDelay, step, NULL, &t, NULL};
  vpiHandle h = vpi_register_cb(&c);
  int i;
  for (i = 0; i < nseen && seen[i] != h; i++) {}
  if (i == nseen) seen[nseen++] = h;
  return h;
}

static PLI_INT32 step(p_cb_data d) {
  (void)d;
  if (++fired < 1000) next();
  else vpi_printf("%d callbacks ran on %d handles\n", fired, nseen);
  return 0;
}

void start(void) { vpi_release_handle(next()); }
