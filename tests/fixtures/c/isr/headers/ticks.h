/* E differs between the units that read it, the judgement does not. */
static inline __attribute__((interrupt("IRQ"))) void tick(void) {
#ifdef FAST
  static int n;
  if (n)
    n = 0;
#endif
}
