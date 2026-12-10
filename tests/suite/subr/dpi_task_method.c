/* C side of dpi_task_method.v: imported tasks called in class methods, waiting in an
 * exported task */
#include <stdio.h>
#include "svdpi.h"

extern int sv_wait(int n);

/* waits `times` times `n` each; returns the sum of the waits it saw end */
int c_steps(int n, int times, int *sum) {
  *sum = 0;
  for (int k = 0; k < times; k++) {
    if (sv_wait(n)) {
      svAckDisabledState();
      return 1;
    }
    *sum += n;
  }
  return 0;
}
