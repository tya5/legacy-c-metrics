/* ADR-064 fixture: BIT_FIELD_COUNT. Hand derivation: README.md.
   Profile p compiles the file as it is, profile q with -DQ. */
struct flags {
  unsigned a : 1;
  unsigned b : 3;
  unsigned : 2;
  unsigned c : 4;
  unsigned : 0;
  int plain;
};

struct none {
  int x;
  char y;
};

union packet {
  unsigned raw;
  struct {
    unsigned lo : 8;
    unsigned hi : 8;
  } half;
};

struct outer {
  int tag;
  struct inner {
    unsigned x : 2;
    unsigned y : 2;
  } in;
  unsigned z : 1;
};

struct holder {
  int v;
  struct {
    unsigned lo : 4;
    unsigned hi : 4;
  };
};

#ifdef Q
struct conf {
  unsigned f : 1;
  unsigned g : 1;
};
#else
struct conf {
  unsigned f : 1;
};
#endif

#define BITS(n) unsigned n : 1
struct from_macro {
  BITS(m1);
  BITS(m2);
  int other;
};
