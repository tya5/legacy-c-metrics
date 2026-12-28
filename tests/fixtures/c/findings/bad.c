// ADR-069 fixture: a translation unit that fails to compile.
char *gets(char *);
void broken(char *buf) {
  gets(buf)
}
