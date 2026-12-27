typedef __SIZE_TYPE__ size_t;

void *malloc(size_t n);
void *calloc(size_t count, size_t n);
void *realloc(void *p, size_t n);
void free(void *p);
void *aligned_alloc(size_t alignment, size_t n);

void *pool_get(size_t n);
void pool_put(void *p);
int os_delay(int ticks);
int os_wait(int handle);
int other(int x);

#define xmalloc(n) malloc(n)
#define release free

void *pool_get(size_t n) { return malloc(n); }

void standard(size_t n) {
  void *a = malloc(n);
  void *b = calloc(1, n);
  b = realloc(b, n);
  void *c = aligned_alloc(8, n);
  free(a);
  free(b);
  (void)c;
}

void configured(size_t n) {
  void *a = pool_get(n);
  void *b = pool_get(n);
  pool_put(a);
  pool_put(b);
  free(malloc(n));
}

void *via_macro(size_t n) {
  void *p = xmalloc(n);
  release(p);
  return p;
}

void *via_pointer(void *(*f)(size_t), size_t n) {
  void *(*m)(size_t) = malloc;
  return f(n) ? m(n) : 0;
}

void *project_named(size_t n) { return pool_get(n); }

int waits(int h) {
  os_delay(10);
  os_delay(1);
  return os_wait(h) + other(h);
}
