#define CHECK_POSITIVE(x) \
    do {                  \
        if ((x) <= 0) {   \
            return -1;    \
        }                 \
    } while (0)

int clamp(int value, int low, int high);

/* Stored in flash as it is. */
typedef struct settings {
    int baud_rate;
    unsigned char address;
} settings_t;
