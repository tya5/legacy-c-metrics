int before(void) { return 0; }
#ifdef __cplusplus
extern "C" {
#endif
int inside(int a) {
  if (a) { return 1; }
  return 0;
}
static int helper(void) { return 2; }
#ifdef __cplusplus
}
#endif
int after(void) { return 3; }
extern "C" { int plain(void) { return 4; } }
int last(void) { return 5; }
