#define HIDE
#include "shared.h"
#include "varying.h"
#include "vars.h"

#define PRIVATE static

int plain(void) { return 1; }
static int hidden(void) { return 2; }
static inline int sinline(void) { return 3; }
inline int c99inline(void) { return 4; }
extern inline int extinline(void) { return 5; }
PRIVATE int macro_static(void) { return 6; }
#ifdef WITH_EXTRA
int extra(void) { return 7; }
#endif

int tentative;
int tentative;
int defined = 1;
int later;
int later = 2;
extern int declared;
extern int ext_init = 3;
static int internal_var;
PRIVATE int macro_var;
const int table[2] = {1, 2};
