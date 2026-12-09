/* C side of dpi_context.v */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "svdpi.h"

static int key;

/* a counter per instance, kept as the scope's user data */
int c_count(void) {
  svScope s = svGetScope();
  int *n = (int *)svGetUserData(s, &key);
  if (!n) {
    n = calloc(1, sizeof *n);
    svPutUserData(s, &key, n);
  }
  return ++*n;
}

void c_where(void) { printf("in %s\n", svGetNameFromScope(svGetScope())); }

/* the count of another instance, by name */
int c_peek(const char *name) {
  svScope s = svGetScopeFromName(name);
  if (!s) return -1;
  int *n = (int *)svGetUserData(s, &key);
  return n ? *n : 0;
}

/* svSetScope returns the scope it replaces */
int c_swap(const char *name) {
  svScope mine = svGetScope();
  svScope old = svSetScope(svGetScopeFromName(name));
  int ok = old == mine && svGetScope() == svGetScopeFromName(name);
  svSetScope(old);
  return ok && svGetScope() == mine;
}
