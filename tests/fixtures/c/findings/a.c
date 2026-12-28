// ADR-069 fixture. Do not move lines: the README gives positions.
#include "h.h"
char *strcpy(char *, const char *);
int sprintf(char *, const char *, ...);
int logf_(const char *, ...) __attribute__((format(printf, 1, 2)));
void need(char *p) __attribute__((nonnull(1)));
#define READ(b) gets(b)
#define SHOW(x) logf_("%d", x)

void banned(char *buf, const char *src) {
  gets(buf);
  strcpy(buf, src);
  READ(buf);
  sprintf(buf, "x");
  in_header(buf);
}

char *via_pointer(char *buf) {
  char *(*fp)(char *) = gets;
  return fp(buf);
}

int uninit(int c) {
  int x;
  int y;
  if (c) y = 1;
  return x + y;
}

void formats(const char *text) {
  logf_("%d", "text");
  logf_(text);
  logf_("%d", 1, 2);
  logf_("%d %d", 1);
  SHOW("s");
}

int bounds(void) {
  int a[4];
  a[0] = 0;
  a[5] = 1;
  return a[0];
}

void nulls(void) {
  need(0);
}

#pragma GCC diagnostic error "-Wformat-security"
#pragma GCC diagnostic ignored "-Wformat"
void pragmas(const char *text) {
  logf_(text);
  logf_("%d", "text");
}
