# ADR-069: the findings of a file that several units observe

The directory is the `--root`; one profile `p` of `x1.c`, `y.c`, `x2.c`, `u.c`, `user.c` (in this
order). The banned list is `gets`. Values are derived by hand, not taken from a run.

- `h2.h` is read by `x1.c`, `y.c` and `x2.c`. Line 9 calls `TWO(b)`: `x1.c` and `x2.c` define `ONE`,
  so it expands to one call of `gets`; `y.c` does not, so it expands to two. The finding's position
  is the expansion's (9:3, macro `TWO`, function `both`) in every unit, so it is one finding that
  the units count as 1, 2 and 1 times. The file has the largest count (ADR-069, ADR-024): 2 findings,
  not 1 (the first or the last unit's) and not 4 (their sum).
- `u.c` is a unit and is also read by `user.c`, which defines `FROM_USER` first, so `user.c` sees
  one more banned call (line 4, function `g`). The file's own unit decides (ADR-024): `u.c` has
  its one finding, 6:19 in `f`. If the read view decided, 4:19 in `g` would be there too.
- `x1.c`, `y.c`, `x2.c` and `user.c` have no banned call of their own: no findings.
