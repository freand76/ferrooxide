/* A VPI bootstrap: its startup routine loads the library that does the work (named by
 * $FX_VPI_IMPL) and calls its entry, as test frameworks load their simulator interface. */
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>

static void boot(void) {
  void *h = dlopen(getenv("FX_VPI_IMPL"), RTLD_NOW | RTLD_GLOBAL);
  if (!h) { printf("FAILED: %s\n", dlerror()); return; }
  void (*entry)(void) = (void (*)(void))dlsym(h, "impl_entry");
  if (entry) entry();
}

void (*vlog_startup_routines[])(void) = {boot, 0};
