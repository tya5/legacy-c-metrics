#ifndef SV_H
#define SV_H
extern int shared;
static inline int get(void) { return shared; }
#endif
