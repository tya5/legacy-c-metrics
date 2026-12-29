#define SET(target, value) ((target) = (value))
#define BUMP(target) (++(target))

struct pair {
  int x;
  int a[2];
};

int v;
int t[4];
struct pair s;
struct pair *q;
const int k = 1;

void take(const int *p);
void poke(int *p);

int read_value(void) { return v; }
void read_discard(void) { (void)v; }
int read_member(void) { return s.a[1]; }
int read_element(int i) { return t[i]; }
int read_pointee(void) { return q->x; }
void write_plain(void) { v = 1; }
void write_member(void) { s.a[1] = 1; }
void write_element(void) { t[1] = 1; }
void write_offset(void) { *(t + 1) = 1; }
void write_again(void) { *&v = 1; }
void write_arrow(void) { (&s)->x = 1; }
void write_volatile(void) { *(volatile int *)&v = 1; }
void write_pointee(void) { q->x = 1; }
void write_macro(void) { SET(v, 1); }
void write_and_read(void) { v = v + 1; }
void update_compound(void) { v += 1; }
void update_element(void) { t[0]++; }
void update_macro(void) { BUMP(v); }
void const_argument(void) { take(t); }
void const_cast_argument(void) { take((const int *)t); }
const int *const_object(void) { return &k; }
void address_argument(void) { poke(&v); }
void address_offset(void) { poke(t + 1); }
void address_uncast(void) { poke((int *)(const int *)t); }
void address_changed(void) { *(char *)&v = 1; }
unsigned long address_integer(void) { return (unsigned long)&v; }
int address_static(void) {
  static int *base = &v;
  return *base;
}
void asm_output(void) { __asm__("" : "=r"(v)); }
void asm_both(void) { __asm__("" : "+r"(v)); }
void asm_memory(void) { __asm__("" : : "m"(v)); }
int local_extern(void) {
  extern int out;
  return out;
}
int none_unevaluated(void) { return sizeof v; }
int none_shadowed(void) {
  int v = 1;
  return v;
}
