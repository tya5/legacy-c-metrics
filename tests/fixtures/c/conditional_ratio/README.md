# PP_CONDITIONAL_RATIO fixtures (ADR-047)

Every value is derived by hand and owned by `crates/lcm-cli/tests/conditional_ratio.rs`.
Numerator: the SLOC lines (lines with a code token, ADR-004) inside a conditional arm, each line
once. An arm's lines follow the last physical line of the directive that opens it and precede the
first physical line of the next directive of its group. Denominator: the file's SLOC. The include
guard (the group Clang records a controlling macro for) is not an arm. The Clang judgement of
each shape was checked with a Clang 18 program that preprocesses the lone file and reads the
file's `ControllingMacro`.

| file | SLOC | in an arm | ratio |
|---|---|---|---|
| arms.c | 12 | 5 | 5/12 |
| continued.c | 7 | 3 | 3/7 |
| guarded.h | 7 | 1 | 1/7 |
| guarded_if.h | 4 | 0 | 0/4 |
| guard_else.h | 5 | 2 | 2/5 |
| not_guard.h | 3 | 1 | 1/3 |
| tail_after_endif.h | 5 | 2 | 2/5 |
| if0.c | 5 | 2 | 2/5 |
| no_arms.c | 2 | 0 | 0/2 |
| unclosed.c | 3 | 1 | 1/3 |
| comment_only.c | 0 | 0 | not applicable |

## arms.c

```
 1 #define BASE 1       SLOC, outside
 2 int a;               SLOC, outside
 3 #if A                SLOC, opens arm 1
 4 int b;               SLOC, arm 1                         <- in
 5 #elif B              SLOC, closes arm 1, opens arm 2
 6                      blank
 7 /* comment */        comment only, not SLOC
 8 int c;               SLOC, arm 2                         <- in
 9 #else                SLOC, closes arm 2, opens arm 3
10 #ifdef C             SLOC, nested directive: a line of arm 3 <- in
11 int d;               SLOC, arm 3 and the nested arm; once <- in
12 #endif               SLOC, nested #endif: a line of arm 3 <- in
13 #endif               SLOC, closes arm 3
14 int e;               SLOC, outside
```

SLOC = 12 (all but lines 6 and 7); in an arm: lines 4, 8, 10, 11, 12 = 5. The directive lines of
the first-level group (3, 5, 9, 13) belong to no arm. Line 11 is in two arms and counts once.

## continued.c

```
 1 #if defined(A) && \     SLOC, the directive's physical lines 1-2 are not in the arm
 2     defined(B)          SLOC
 3 int x;                  SLOC, arm                    <- in
 4 #define INSIDE(a) \     SLOC, directive inside the arm   <- in
 5     ((a) + 1)           SLOC, its continuation line      <- in
 6 #endif                  SLOC
 7 int y;                  SLOC, outside
```

SLOC = 7; the arm is lines 3-5, so 3.

## guarded.h and guarded_if.h

`guarded.h` is `#ifndef G_H` / `#define G_H` ... `#endif` around the whole file with a nested
`#if A` group. Clang records G_H as the controlling macro, so the outer group is not an arm: SLOC
is 7 (all lines), and only line 5 (the nested arm) is in an arm: 1/7. Without the exception the
numerator would be 5. `guarded_if.h` is the `#if !defined(G2_H)` form after a comment: SLOC 4
(lines 2-5), no arm besides the guard: 0/4.

## Shapes that are not an include guard

Clang records no controlling macro, so the group is an arm:

* `guard_else.h`: `#ifndef G3_H` with an `#else`. Arms: line 2 and line 4 (SLOC 5): 2/5.
* `not_guard.h`: `#if FEATURE` around the file (a condition that is not `!defined X`): arm is line
  2 (SLOC 3): 1/3.
* `tail_after_endif.h`: a token after the guard's `#endif`. Arm: lines 2-3 (SLOC 5): 2/5.

## if0.c

`#if 0` arms count (the unused code is the point). Lines 3-6 are the arm: line 3 `int dead;` and
line 6 `int dead2;` are SLOC, 4 (comment) and 5 (blank) are not. SLOC = 5 (lines 1, 2, 3, 6, 7): 2/5.

## no_arms.c, unclosed.c, comment_only.c

* `no_arms.c`: no group, 0 of 2 SLOC lines: 0.
* `unclosed.c`: the arm of `#if A` runs to the end of the file (the scan reports the missing
  `#endif` as a diagnostic, and the value stays available like `PP_BRANCH_COUNT`): line 3 of 3
  SLOC lines: 1/3.
* `comment_only.c`: SLOC 0, so the ratio is `not_applicable` with `null`, numerator 0 and
  denominator 0 (the counts are still stored).
