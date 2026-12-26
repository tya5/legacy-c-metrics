int each(int x)
{
  EACH(x) {
    if (x > 1) {
      return 1;
    }
  }
  if (x) {
    return 2;
  }
  return 0;
}

int other(int x)
{
  CHECKED(x) {
    x = 1;
  } else {
    x = 2;
  }
  return x;
}

int nested(int x)
{
  if (x) {
    EACH(x) {
      if (x > 1) {
        return 1;
      }
    }
  }
  return 0;
}
