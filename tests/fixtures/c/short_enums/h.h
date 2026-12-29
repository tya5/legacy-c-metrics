typedef enum { OFF, ON } state_e;
typedef state_e state_fn(void);

static inline int twice(int x) {
    if (x > 0) {
        return x * 2;
    }
    return 0;
}
