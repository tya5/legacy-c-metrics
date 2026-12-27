# LOCAL_VARIABLE_COUNT fixture (ADR-049)

Hand derivation of `tests/fixtures/c/locals/k.c`, owned by
`crates/lcm-cli/tests/local_variable_count.rs`. Profile `p` compiles the file as it is, profile
`q` with `-DA`. The metric is measured only in E: a function has no value of it without a profile.
Each variable defined by a declaration statement of the function body (the walk of
`STATEMENT_COUNT` in E: statement expressions and `for` initializers included) counts once per
declarator; parameters, `extern` declarations, function declarations, typedefs, tags and
enumerators do not.

| function | p | q | derivation |
|---|---|---|---|
| plain | 5 | 5 | `x`; `y`, `z`; `p`, `q`. The parameters `a`, `b` do not count. |
| statics | 5 | 5 | `static int calls` counts; `extern int ext`, `int helper(int)` and `typedef int T` do not; `t`, `s`, `e` (the variable of an enum type; `K1`, `K2` do not), `r` count: `calls`, `t`, `s`, `e`, `r`. |
| loops | 6 | 6 | `sum`; `i` (for initializer); `sq`; `a`, `b` (for initializer, two declarators); `w`. |
| stmtexpr | 4 | 4 | `v`, and `t` inside the statement expression of its initializer; `u` and the `static int s2` inside the one of the `return`. |
| vla | 2 | 2 | the variable length array `a` and the pointer `pf`. |
| hidden | 4 | 4 | `DECL2(int, m, k)` defines `m` and `k` (a declaration from a macro, two declarators); `BLOCK(m)` defines `m_t`; `plainv`. |
| arm | 2 | 3 | `p`: `b1`, `common`. `q` (`-DA`): `a1`, `a2` (one declaration statement, two declarators), `common`. |
| declonly | 0 | 0 | a function declaration `f`, `extern int g`, a typedef, a struct tag and an enum with its enumerator: no variable is defined. |
