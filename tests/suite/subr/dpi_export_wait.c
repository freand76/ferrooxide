/* C side of dpi_export_wait.v: a C test driving the design through exported tasks */
#include <stdio.h>
#include "svdpi.h"

extern int sv_cycles(int n);
extern int sv_write(int addr, int data);
extern int sv_read(int addr, int *data);
extern int sv_now(void);

int c_test(int base) {
  int d = 0, errors = 0;
  printf("C starts at %d\n", sv_now());
  sv_cycles(3);
  printf("C after 3 cycles at %d\n", sv_now());
  for (int i = 0; i < 4; i++) sv_write(base + i, (base + i) * 3);
  for (int i = 0; i < 4; i++) {
    sv_read(base + i, &d);
    if (d != (base + i) * 3) errors++;
  }
  printf("C done at %d, %d errors\n", sv_now(), errors);
  return 0;
}

/* two C tasks waiting at once, each in its own process */
int c_ticker(const char *who, int n) {
  for (int i = 0; i < n; i++) {
    sv_cycles(2);
    printf("%s tick %d at %d\n", who, i, sv_now());
  }
  return 0;
}
