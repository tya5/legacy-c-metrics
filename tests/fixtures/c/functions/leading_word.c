#ifndef SKIP
WORD_A
#endif
int found(void) { return 0; }
#ifdef OTHER
static
#endif
int not_word(void) { return 0; }
#ifdef ARM
long
#else
int
#endif
type_arms(void) { return 0; }
#ifdef OTHER2
WORD_B
#endif
int common(int a) {
  return a;
}
#ifndef SKIP_PACK
struct packed { int a; };
PACK_END
#endif
#if CHECK
#error "bad"
#endif
void packed_after(void) { return; }
