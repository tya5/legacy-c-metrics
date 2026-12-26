# COGNITIVE_COMPLEXITY fixtures (ADR-039, `LCM-COG-v1`)

Hand-derived values. A structure (`if`, `for`, `while`, `do`, `switch`) is
1 + its depth, the number of control bodies around it; an `else if` has the
depth of its chain's first `if` and the `else` of it is nothing; a plain `else`
is 1; in one complete expression (a header's condition, a `for` clause, an
expression statement, a `return`, a declaration up to its `;`) the `&&`/`||`
count 1 for the first and 1 for every change of operator, whatever parentheses,
`!` or other operators sit between. `case`, `default`, `?:`, `goto`, `break`,
`continue`, `return` and labels are nothing.

## `points.c`: no macro, no `#if`: S and E are the same

| function | derivation | value |
|---|---|---|
| `example` | the ADR-039 example: `if (a && b \|\| a)` 1 + `&&`, `\|\|` 2 = 3; `for` at depth 1 = 2; `if (b)` at depth 2 = 3; `else if (b)` 1 + 0 = 1; `else` 1; `while (a)` at depth 1 = 2; `?:` 0 | **12** |
| `chain` | `if (a)` 1; inside its body `if (b)` 2, `else if (c)` (depth of the chain's first `if`, 1) 2, its `else` 1; `else if (b)` 1 + 0 = 1 with `while (c)` in its body at depth 1 = 2; `else if (c)` 1; `else` 1 | 1+2+2+1+1+2+1+1 = **11** |
| `all_and` | `a && b && c`: one sequence | **1** |
| `mixed` | `a && (b \|\| c)`: `&&` then `\|\|`; the parentheses do not cut | **2** |
| `three` | `a \|\| b && c \|\| d`: `\|\|`, `&&`, `\|\|` | **3** |
| `negated` | `!(a && b) && !c`: `!` and the parentheses do not cut; both `&&` are one sequence | **1** |
| `clauses` | `for` 1; the three clauses are three complete expressions: `n && m` 1, `i < n \|\| i < m` 1, `n \|\| m` 1 | **4** |
| `exprs` | `int x = a && b;` 1; `x = a \|\| b;` 1; `x += a && b \|\| a;` 2; `return x && a;` 1 | **5** |
| `headers` | `if (a && b)` 1 + 1; `while (a \|\| b)` at depth 1 = 2 + 1 | **5** |
| `others` | `switch (a && b)` 1 + 1; `do` at depth 1 = 2; `while (a \|\| b)` of the `do` 1 (the `do` tail is no structure); `return a ? b && a : 0;` `&&` 1; `case`, `default`, `break`, `?:` 0 | 2+2+1+1 = **6** |
| `free_of_points` | `?:`, the label and `goto` are nothing; `if (i < 0)` 1 | **1** |
| `labelled` | a label sits between `else` and `if`, so this is no `else if`: `if` 1, `else` 1, the labelled `if` inside the `else` body at depth 1 = 2 | **4** |

## `arms.c`, `arms_depth.c`: `#if` arms (S counts every arm once, E per profile)

Profile `p` has no `A`; profile `q` is `-DA`.

| function | S | E `p` | E `q` |
|---|---|---|---|
| `structure_arm`: the `if` is in the arm | `if` 1 → **1** | 0 | 1 |
| `operator_arm`: `&& b` is in the arm | `if` 1, `&&` 1 → **2** | 1 | 2 |
| `disagree`: `a #if A && b #endif && c`: the second `&&` continues the sequence when the arm is taken (0) and starts it when not (1) | **unknown** (`unproven_source_structure`, warning `source_cognitive_varying_points` at the second `&&`; S_COMPLEXITY is still 3) | 1 | 1 |
| `both_arms`: `a #if A && b #else && c #endif`: each arm has its own first `&&` | `&&` 1 + `&&` 1 → **2** | 1 | 1 |
| `else_arm` (the shape in lwIP's `udp.c`): `else #if A if (x > y) #endif { y--; }`. Without `A` the `else` is plain (1); with `A` it is an `else if` (nothing). A remaining combination reads it as plain, so it counts 1: `if (x)` 1 + `else` 1 + `if (x > y)` (depth of the chain's first `if`) 1. S can exceed every E, as S reads both builds at once | **3** | 2: `if`, `else` | 2: `if`, `else if` |
| `depth_varies` (`arms_depth.c`): `if (b)` is at depth 1 when the arm opens `if (a) {`, at depth 0 when not; the deeper one counts (as `NESTING_DEPTH`): `if (a)` 1 + `if (b)` 2 | **3** (`NESTING_DEPTH` 2, `STATEMENT_COUNT` 4) | 1 | 3 |
| `dropped` (`dropped_depth.c`, Issue #74): `if (x) {` in the `#if A` arm, `if (y) {` in the `#if !A` arm, then `if (z) { return 1; }` `}`. The combination that takes both headers is still open at the last `}` and is dropped, so it must not count: depth 3 is in no combination that remains (`x` + `z` and `y` + `z` are) | `if (x)` 1 + `if (y)` 1 + `if (z)` 2 = **4** (`NESTING_DEPTH` 2, `STATEMENT_COUNT` 5: three `if`s and two returns) | 3 | 3 |

A statement count that only a dropped combination raises was not found: a `;`
that ends a statement in a dropped combination ends one in a remaining one
too, or its arm is read by no remaining combination and S is unknown.

## `macros.c`: macros hide structure from S

`EACH(v)` is `for (int k = 0; k < (v); k++)`; `CHECK(c)` is `if (c) { return 1; }`.

| function | S | E |
|---|---|---|
| `block`: `EACH(x) { … }` is a block that follows a macro call: no points, no depth (ADR-018); `if (x > 1)` 1; `if (x)` 1; `else` 1 | **3** | `for` 1; `if (x > 1)` at depth 1 = 2; `if (x)` 1; `else` 1 = **5** |
| `hidden`: `CHECK(x && y);`: the call is nothing, the `&&` in its argument is written in the source: 1 | **1** | `if (x && y)` 1 + `&&` 1 = **2** |
