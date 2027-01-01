struct state { int level; };
extern struct state data;
extern int other;
void reset_at(int to, int line);

#define cur_level() (data.level)
#define show_level() cur_level()
#define PING (PONG + other)
#define PONG (PING)
#define SET(data, v) ((data) = (v))
#define COUNT count
#define reset(to) reset_at(to, __LINE__)
#if FEATURE_X
#define PICK data
#else
#define PICK other
#endif
