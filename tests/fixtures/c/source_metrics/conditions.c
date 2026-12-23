int cond(int a, int b, int c) {
  if (a && b || c) {
    return a ? b : c;
  }
  while (a || b && c) {
    a--;
  }
  return (a && b) ? 1 : 0;
}

int sw(int k) {
  switch (k) {
    case 1:
    case 2: return 10;
    default: return 20;
  }
}
