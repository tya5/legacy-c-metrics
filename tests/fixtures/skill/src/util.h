#define CHECK_POSITIVE(x) \
    do {                  \
        if ((x) <= 0) {   \
            return -1;    \
        }                 \
    } while (0)

int clamp(int value, int low, int high);
