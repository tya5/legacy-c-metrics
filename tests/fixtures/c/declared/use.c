#include "shared.h"
extern int level;
extern int hidden;
DECLARE(made);
int use(void) {
#ifndef FEATURE_Q
  extern int mode;
  return mode;
#else
  return level;
#endif
}
