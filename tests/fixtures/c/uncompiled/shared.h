#ifndef SHARED_H
#define SHARED_H

extern int level;
int idle(void);
void mem_free_(void *p, int line);

struct box {
    int level;
};

#define TRACE(x)
#define BUMP() (level += 1)
#define RESET(level_, count) (level = level_, count)
#define CLEAR_COUNT() (count = 0)
#define mem_free(p) mem_free_(p, __LINE__)

#endif
