int f(void) { return 0; }
#include <h.h>
_Static_assert(__builtin_FILE_NAME()[0] == 'm'
               && __builtin_FILE_NAME()[1] == 'a'
               && __builtin_FILE_NAME()[2] == 'i'
               && __builtin_FILE_NAME()[3] == 'n'
               && __builtin_FILE_NAME()[4] == '.'
               && __builtin_FILE_NAME()[5] == 'c'
               && __builtin_FILE_NAME()[6] == 0, "physical main basename");
#line 71 "/a/b.c"
_Static_assert(__builtin_FILE()[0] == '/'
               && __builtin_FILE()[1] == 'a'
               && __builtin_FILE()[2] == '/'
               && __builtin_FILE()[3] == 'b'
               && __builtin_FILE()[4] == '.'
               && __builtin_FILE()[5] == 'c'
               && __builtin_FILE()[6] == 0, "presumed path");
_Static_assert(__builtin_FILE_NAME()[0] == 'b'
               && __builtin_FILE_NAME()[1] == '.'
               && __builtin_FILE_NAME()[2] == 'c'
               && __builtin_FILE_NAME()[3] == 0, "presumed basename");
#define JOIN(a, b) a ## b
const char *pasted = JOIN(__builtin_, FILE_NAME)();
_Static_assert(sizeof(__builtin_FILE()) == sizeof(const char *), "unevaluated");
_Static_assert(_Generic(0, int: 1, default: __builtin_FILE_NAME()), "unselected");
typedef int sized[sizeof(__builtin_FILE())];
const char *ignored_text = "__builtin_FILE_NAME()";
#define UNUSED __builtin_FILE()
#if 0
const char *skipped = __builtin_FILE();
#endif
static void folded(void) __attribute__((constructor(128 + sizeof(__builtin_FILE()))));
static void folded(void) {}
enum { line_only = __builtin_LINE(), col_only = __builtin_COLUMN() };
const char *function_only(void) { return __builtin_FUNCTION(); }
