int different_roles(void) {
#if FLAG
  {
#else
  int a[] = {
#endif
  };
  return 0;
}
int pending_roles(void) {
#if FLAG
  ;
#else
  int a[] =
#endif
  {
  };
  return 0;
}
typedef int T;
void use(T);
int opaque_brace(void) {
  use((T){0});
  return 0;
}
