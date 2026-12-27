#include <vendor.h>

struct node {
  int value;
  struct node *next;
};

struct left {
  struct right *peer;
};

struct right {
  struct left *peer;
  struct right *self[2];
};

struct point {
  int x;
  int y;
};

struct rect {
  struct point top_left;
  struct point bottom_right;
};

typedef struct point point_t;

struct circle {
  point_t center;
  point_t *outline[4];
};

struct handle;

struct owner {
  struct handle *handle;
};

struct wrap {
  struct vendor_box box;
};

struct ops {
  int (*apply)(struct point *at);
  struct rect (*make)(void);
};

struct outer {
  struct {
    int a;
  } named;
  struct {
    int b;
  };
  struct tagged {
    int c;
  };
};

#define DECLARE_PAIR struct pair { int a; struct node *n; }
DECLARE_PAIR;

struct holder {
  struct pair pair;
};
