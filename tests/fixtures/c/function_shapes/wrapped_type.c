#define EXPORT(type) type
#define POOL(name)
typedef int T;
EXPORT(T) declared(T *a);
EXPORT(int) plain(void) { return 1; }
static EXPORT(const char *) text(int a)
{
  if (a)
    return "a";
  return 0;
}
EXPORT(void) empty() { }
extern __attribute__((cold)) EXPORT(T) marked(T a, T b) __attribute__((used)) { return a && b; }
POOL(a) static EXPORT(int) pooled(void) { return 2; }
