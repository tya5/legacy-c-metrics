#define SET(p, v) ((p)->value = (v))
#define BUMP(x) (x)++
#define ZERO(a) (*(a) = 0)
#define TAKE(p) ({ int _t = *(p); _t; })

struct node {
  int value;
  struct node *next;
  void (*cb)(int);
};

int counter;
static int hidden;
extern int shared;
enum { LIMIT = 3 };

int assigns(int a) {
  int b = a;
  int c;
  c = b;
  c += 2;
  a++;
  --b;
  return c;
}

int pointers(int *p, int arr[4], struct node *n) {
  int local[4] = {0};
  int(*grid)[4] = 0;
  int v = *p;
  v += p[1];
  v += local[2];
  v += arr[0];
  v += n->value;
  v += grid[0][1];
  v += "abc"[1];
  return v;
}

int calls(void (*fp)(int), struct node *n) {
  fp(1);
  (*fp)(2);
  n->cb(3);
  return 0;
}

int globals(void) {
  static int seen;
  extern int outside;
  seen++;
  counter = hidden + shared;
  return outside + LIMIT + (int)sizeof(counter);
}

int unevaluated(int *p) {
  return (int)sizeof(*p) + (int)sizeof(counter++) + (int)sizeof(p[0]);
}

int macros(struct node *n, int *q) {
  SET(n, 1);
  BUMP(counter);
  ZERO(q);
  int t = TAKE(q);
  return t;
}
