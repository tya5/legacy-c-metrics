// ADR-069 supplement fixture. Do not move lines: the README gives positions.
char *strcpy(char *, const char *);
char *gets(char *);
#define strcpy(d, s) __builtin___strcpy_chk(d, s, __builtin_object_size(d, 1))

void copies(char *buf, const char *src, __SIZE_TYPE__ n) {
  strcpy(buf, src);
  __builtin_memcpy(buf, src, n);
  gets(buf);
  __builtin_memset(buf, 0, n);
}

void heap(__SIZE_TYPE__ n) {
  void *p = __builtin_malloc(n);
  __builtin_free(p);
}
