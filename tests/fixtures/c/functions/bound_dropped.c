int f(int x)
{
#if X
#if A
    if (x) {
#endif
#else
#if A
    x++;
#endif
    if (x) {
#endif
#define A 1
#if A
    }
#endif
#if B
int g(int x)
{
#endif
    return x;
}
