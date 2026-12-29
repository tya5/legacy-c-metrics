extern const int limit;
extern int two_writers;
extern int kept_two;
extern int table;
extern int owned;
extern int passed;
extern volatile int port;
extern volatile int reg;

void take(int *p);
void take_reg(volatile int *p);
