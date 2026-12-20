#define OPERAND <same.h>
#define NEXT(x) __has_include_next(x)
#if !__has_include(<same.h>) || !__has_include_next(OPERAND)
#error expected both probes to find a header
#endif
#if !__has_include(<first_only.h>) || __has_include_next(<first_only.h>)
#error only ordinary search can find the first-only header
#endif
#if 0
#include_next <inactive.h>
#if __has_include_next(<inactive.h>)
#endif
#endif
#if NEXT(OPERAND)
#endif
#ifdef MALFORMED_NEXT
#if NEXT(1)
#endif
#endif
#ifdef MISSING_NEXT
#include_next <first_only.h>
#endif
#include_next OPERAND

#undef __has_include_next
#define __has_include_next(x) 0
#if __has_include_next(<not_a_builtin.h>)
#error the user macro returns false
#endif
