#define EACH(v) for (int k = 0; k < (v); k++)
#define CHECK(c) if (c) { return 1; }

int block(int x)
{
  EACH(x) {
    if (x > 1) {
      return 1;
    }
  }
  if (x) {
    return 2;
  } else {
    return 3;
  }
}

int hidden(int x, int y)
{
  CHECK(x && y);
  return 0;
}
