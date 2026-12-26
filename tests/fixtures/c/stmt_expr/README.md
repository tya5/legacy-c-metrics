# GNU statement expressions in E (ADR-019 supplement, Issue #76)

One profile, `p`: `clang -c exprs.c`. The values are derived by hand from the
ADR-019 supplement, ADR-030, ADR-039 and ADR-041, not taken from a run.

Rules: the compound statement inside `({ … })` is evaluated like any
statement, the expression itself is no point. Its control structures, `?:`,
`&&` and `||` are points of the function, with the origin of their own token;
every statement inside counts for `STATEMENT_COUNT`, the last expression
statement too. For `COGNITIVE_COMPLEXITY` its structures are one level deeper
than the statement that holds the expression (a `while` condition: the depth
of the `while`'s body), and the inside is its own complete expression for the
`&&`/`||` sequences, so the sequence around it resumes after it.

`NESTING_DEPTH` (ADR-041) uses the same depths: a control structure that
`COGNITIVE_COMPLEXITY` scores 1 + depth is at nesting depth 1 + depth, so the
function's value is the greatest such increment, 0 without a control structure.

| function | `NESTING_DEPTH` E |
|---|---|
| `inner` | `while` 1; the `if` in its condition is as deep as its body: **2** |
| `biggest` | no control structure (`?:` is none): **0** |
| `clamped` | the `if` is one deeper than the `return` that holds the expression: **2** |
| `sequence` | **0** |
| `deep` | `if (a)` 1; the expression statement in its body holds the statement expression, so its `for` is 3 and the `if` in the `for`'s body 4: **4** |
| `plain` | **0** |

| function | `E_COMPLEXITY` | `STATEMENT_COUNT` | `COGNITIVE_COMPLEXITY` |
|---|---|---|---|
| `inner` (the Issue's example) | base 1 + `while` 1 + `if` 1 = **3** | `while` 1; `int c = 0;` 1, `if` 1, `c = 1;` 1, `c;` 1; `a--;` 1; `return` 1 = **7** | `while` 1 + 0; the `if` is in the `while`'s body depth 1: 1 + 1 → **3** |
| `biggest` | base 1 + `?:` from `MAX` 1 = **2**; the `?:` is a macro body point (`E_MACRO_BODY` 1, `E_SOURCE` 1 for the base) | `return` 1, `int _a…;` 1, `_a > _b ? …;` 1 = **3** | `?:` is nothing: **0** |
| `clamped` | base 1 + `if` from `CLAMP` 1 = **2** (`E_MACRO_BODY` 1) | `return` 1, `int _v…;` 1, `if` 1, `_v = 0;` 1, `_v;` 1 = **5** | the `if` is inside the `return` at depth 0, so one deeper: 1 + 1 = **2** |
| `sequence` | base 1 + inner `&&` 1 + outer `&&` 1 = **3** | `return` 1, `int t…;` 1, `t;` 1 = **3** | the declaration is a complete expression: `a && b` 1; the outer `… && c` is another: 1; they do not join: **2** |
| `deep` | base 1 + `if` + `for` + inner `if` = **4** (the `else` is no point) | `if` 1, `a = …;` 1, `int r = 0;` 1, `for` 1, `if` 1, `r++;` 1, `break;` 1, `r;` 1, `return` 1 = **9** | `if (a)` 1; the expression is in its body (depth 1), so the statement expression's structures start at depth 2: `for` 1 + 2 = 3, inner `if` (body of the `for`, depth 3) 1 + 3 = 4, its `else` 1 → 1 + 3 + 4 + 1 = **9** |
| `plain` (no statement expression) | base 1 = **1** | `return` 1 = **1** | **0** |

`plain` has no statement expression: its values are the same before and after.
