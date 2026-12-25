#define CHECK(x) if (x) return 1;
#define TWICE(v) ((v) * 2)
#define INC(v) v++
#define PICK(b, i) (int)sizeof((b)->items[i]) + helper((b)->count)
#define COUNT(s) (s).count
#define UNUSED (1 + 2)

struct box {
  int count;
  int items[4];
};

int helper(int v);

static inline int scaled(int v) { return SCALE(v); }

static inline int stepped(int v) {
  STEP(v);
  return v;
}
