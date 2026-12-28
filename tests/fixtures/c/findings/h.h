// ADR-069 fixture header: read by a.c and b.c. See README.md.
char *gets(char *);
static inline void in_header(char *buf) {
  gets(buf);
}
