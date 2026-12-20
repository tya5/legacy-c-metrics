#define BRANCH_IF(v) \
  if ((v) && 1) (v)--

int all(int x, int y, int z) {
  if (x && y || z) {} else { BRANCH_IF(x); }
  for (;;) { break; }
  while (x) { continue; }
  do { x--; } while (x);
  switch (x) { case 1: break; default: break; }
  goto *&&done;
  done: (void)_Generic(x, int: 1, default: 0);
  // if while ? && ||
  (void)"switch case default";
  return x ? 1 : 0;
}

int contexts(int x, int label) {
  do again: if (x) while (x) --x; else do ; while (0); while (0);
  switch (x) case 1 ? 2 : 3: break;
  switch (x) { default: switch (x) { case 1: break; } }
  void *p = (void *)&&label;
  (void)(x && label);
  (void)(x && &&label);
  (void)_Generic(x, int: x || label, default: x ?: label);
  label: return (x + 0) && label;
}

int declarations(int x, int y, int z) {
  int n = x && y, m = z ?: x, b = { (x || z) };
  for (int i = 0; i < n && m; ++i) b += i;
  return b;
}
