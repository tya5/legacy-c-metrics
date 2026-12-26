#define MAX(a, b) ({ int _a = (a), _b = (b); _a > _b ? _a : _b; })
#define CLAMP(v) ({ int _v = (v); if (_v < 0) _v = 0; _v; })

int inner(int a) { while (({ int c = 0; if (a > 1) c = 1; c; })) a--; return a; }

int biggest(int x, int y)
{
  return MAX(x, y);
}

int clamped(int x)
{
  return CLAMP(x);
}

int sequence(int a, int b, int c)
{
  return ({ int t = a && b; t; }) && c;
}

int deep(int a)
{
  if (a)
    a = ({ int r = 0; for (;;) { if (a > r) r++; else break; } r; });
  return a;
}

int plain(int a)
{
  return a;
}
