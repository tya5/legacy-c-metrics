/* ADR-064 fixture: FIXED_WIDTH_TYPE_RATIO. Hand derivation: README.md.
   Profile p compiles the file as it is, profile q with -DQ. No system
   header: the fixed-width names are typedefs of this file. */
typedef signed char int8_t;
typedef unsigned char uint8_t;
typedef short int16_t;
typedef unsigned short uint16_t;
typedef int int32_t;
typedef unsigned int uint32_t;
typedef long long int64_t;
typedef unsigned long long uint64_t;
#ifdef Q
typedef unsigned int u32;
#else
typedef uint32_t u32;
#endif
typedef unsigned int plain_u32;
typedef _Bool bool_t;
enum color { RED, GREEN };
typedef enum color color_t;

#define DECLARE(type, name) type name

uint8_t a;
u32 b;
plain_u32 c;
unsigned int d;
char e;
int8_t f[4];
int *g;
enum color h;
color_t i;
_Bool j;
bool_t k;
extern int16_t l;
DECLARE(uint32_t, mm);

struct s {
  uint16_t m1;
  int m2;
  unsigned m3 : 3;
  uint8_t m4 : 2;
  unsigned : 0;
};

void proto(uint32_t x, int y);

int64_t fn(u32 p1, int p2, char *p3, uint8_t p4[2]) {
  int local1 = 0;
  static uint64_t local2;
  int8_t local3[2][3];
  return local2 + local1 + local3[0][0] + p1 + p2 + p4[0] + *p3;
}

#ifdef Q
uint8_t q1;
int q2;
int q3;
#endif
