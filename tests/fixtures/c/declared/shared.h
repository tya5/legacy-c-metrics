#ifndef SHARED_H
#define SHARED_H
extern int level;
#ifdef FEATURE_Q
extern int mode;
#endif
#ifdef NEVER
extern int lost;
#endif
#define DECLARE(name) extern int name
#endif
