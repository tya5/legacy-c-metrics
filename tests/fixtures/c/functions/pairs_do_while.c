int guarded(int n) {
  int i = 0;
#ifdef LOOP
  do {
#endif
    i += n;
#ifdef LOOP
  } while (i < 10);
#endif
  return i;
}
int after(void) { return 1; }
