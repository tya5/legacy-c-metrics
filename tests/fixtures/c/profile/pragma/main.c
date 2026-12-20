int f(void) { return 0; }
#define RUN(s) _Pragma(s)
#define OUTER(s) RUN(s)
#define UNUSED _Pragma("GCC dependency \"absent.h\"")
#define DROP(x)
DROP(_Pragma("GCC dependency \"absent.h\""))
#if 0
#pragma GCC dependency "absent.h"
RUN("GCC dependency \"absent.h\"")
#endif
const char *text = "#pragma once and _Pragma";
#include <h.h>
#include <h.h>
#pragma GCC dependency "dep.h"
_Pragma("GCC diagnostic push")
OUTER("GCC dependency \"dep.h\"")
#define JOIN(a,b) a ## b
JOIN(_Pr, agma)("GCC diagnostic pop")
