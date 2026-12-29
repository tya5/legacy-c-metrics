/* ADR-095: names that come from macros, and one whose macro gives only the storage class. */
#include "made.h"

#define STATIC static
#define NAME_OF(name) name
#define DEFINE(name) int name
#define STATE(name) int g_##name
#define BOTH(name) DEFINE(name); STATE(name)
#define FIXED fixed

STATIC int specifier;
DEFINE(passed);
STATE(pasted);
BOTH(nested);
DEFINE(NAME_OF(argument));
int FIXED;
int NAME_OF(declarator)[2];
