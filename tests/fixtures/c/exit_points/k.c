/* ADR-061 fixture: EXIT_POINT_COUNT. Hand derivation: README.md. Profile p
   compiles the file as it is, profile q with -DQ. No system header: exit,
   abort and longjmp are declared plainly and are no-return for Clang as
   builtins. */
typedef struct jump_state { long registers[8]; } jmp_buf[1];

void exit(int);
void abort(void);
void longjmp(jmp_buf, int);

_Noreturn void fatal(void) { exit(1); }
void die(void) __attribute__((noreturn));
void die(void) { abort(); }
_Noreturn int never(void);

typedef __attribute__((noreturn)) void (*stop_fn)(void);
void ordinary(void);
int check(void);
void (*hook)(void);
stop_fn stop;

int multi(int a) {
  if (a < 0)
    return -1;
  if (a == 0)
    return 0;
  return 1;
}

void falls(int a) {
  if (a)
    ordinary();
}

void early(int a) {
  if (a)
    return;
  ordinary();
}

void halts(void) {
  ordinary();
  exit(1);
}

void aborts(int a) {
  if (a)
    abort();
  exit(0);
}

void jumps(jmp_buf env) { longjmp(env, 1); }

void own(int a) {
  if (a)
    fatal();
  die();
}

void through_pointer(int a) {
  if (a)
    hook();
  stop();
}

void forever(void) {
  while (1)
    ordinary();
}

void leaves_loop(void) {
  for (;;) {
    ordinary();
    if (check())
      break;
  }
}

int all_arms(int a) {
  switch (a) {
  case 0:
    return 10;
  case 1:
    return 11;
  default:
    return 12;
  }
}

int missing_default(int a) {
  switch (a) {
  case 0:
    return 10;
  case 1:
    return 11;
  }
}

#define CHECK(x)                                                              \
  do {                                                                        \
    if (!(x))                                                                 \
      return -1;                                                              \
  } while (0)
#define DIE() fatal()

int in_macro(int a) {
  CHECK(a);
  CHECK(a > 1);
  if (a > 100)
    DIE();
  return 0;
}

int in_sizeof(void) { return (int)sizeof(never()); }

int in_generic(int a) { return _Generic(a, int : 1, default : never()); }

void dead_calls(void) {
  ordinary();
  return;
  fatal();
}

void dead_flow(void) {
  return;
  ordinary();
}

int moves(int a) {
  int i = 0;
  for (;;) {
    if (++i > a)
      break;
    if (i == 3)
      continue;
    if (i == 5)
      goto out;
  }
out:
  return i;
}

void server(void) {
  for (;;) {
    if (check())
      return;
  }
}

void empty(void) {}

int shape(int a) {
#ifdef Q
  if (a)
    return 1;
  if (a > 5)
    abort();
  fatal();
#else
  if (a)
    return 1;
  return 2;
#endif
}

void tail(int a) {
  ordinary();
#ifdef Q
  if (a)
    exit(1);
#endif
}
