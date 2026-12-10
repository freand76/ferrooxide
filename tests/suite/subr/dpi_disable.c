/* C side of dpi_disable.v: imported tasks waiting in an exported task when their process
 * is disabled (IEEE 1800-2017 35.9) */
#include <stdio.h>
#include "svdpi.h"

extern int sv_wait(int n);
extern int sv_now(void);

/* waits in steps until disabled, then acknowledges as 35.9 asks */
int c_waiter(const char *who) {
  for (int i = 0;; i++) {
    int disabled = sv_wait(10);
    if (disabled) {
      /* (no exports in the disabled state) */
      printf("%s: disabled (state %d) after %d waits\n", who, svIsDisabledState(), i);
      svAckDisabledState();
      return 1;
    }
    printf("%s: waited, now %d (state %d)\n", who, sv_now(), svIsDisabledState());
  }
}

/* ignores the disabled state */
int c_rude(void) {
  while (!sv_wait(10)) {
  }
  return 0;
}
