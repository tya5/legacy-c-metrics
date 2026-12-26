int defines(int x)
{
#define STEP 2
  x += STEP;
#ifdef EXTRA
#define STEP2 3
  x += STEP2;
#endif
  return x;
}
