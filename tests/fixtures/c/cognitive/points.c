int example(int a, int b)
{
  if (a && b || a) {
    for (;;) {
      if (b)
        break;
    }
  } else if (b) {
    return 1;
  } else {
    while (a)
      a--;
  }
  return a ? 1 : 0;
}

int chain(int a, int b, int c)
{
  if (a) {
    if (b) {
      return 1;
    } else if (c) {
      return 2;
    } else {
      return 3;
    }
  } else if (b) {
    while (c) {
      c--;
    }
  } else if (c) {
    return 4;
  } else {
    return 5;
  }
  return 0;
}

int all_and(int a, int b, int c)
{
  return a && b && c;
}

int mixed(int a, int b, int c)
{
  return a && (b || c);
}

int three(int a, int b, int c, int d)
{
  return a || b && c || d;
}

int negated(int a, int b, int c)
{
  return !(a && b) && !c;
}

int clauses(int n, int m)
{
  int s = 0;
  for (int i = n && m; i < n || i < m; i += n || m) {
    s++;
  }
  return s;
}

int exprs(int a, int b)
{
  int x = a && b;
  x = a || b;
  x += a && b || a;
  return x && a;
}

int headers(int a, int b)
{
  if (a && b) {
    while (a || b) {
      a--;
    }
  }
  return 0;
}

int others(int a, int b)
{
  switch (a && b) {
  case 1:
    do {
      a--;
    } while (a || b);
    break;
  default:
    break;
  }
  return a ? b && a : 0;
}

int free_of_points(int a)
{
  int i = 0;
loop:
  i = a ? i + 1 : i - 1;
  if (i < 0)
    goto loop;
  return i;
}

int labelled(int a)
{
  if (a > 1) {
    a--;
  } else
  again:
    if (a < 0) {
      a++;
      goto again;
    }
  return a;
}
