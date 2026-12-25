#ifdef __cplusplus
extern "C" {
#endif
int ok(void) { return 0; }
#ifdef __cplusplus
}
#endif
int broken(void) {
  return 1;
}
}
int after(void) { return 2; }
