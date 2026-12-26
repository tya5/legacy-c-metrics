# Source complexity fixtures

ADR-001 inventories physically written points, ADR-004 defines LCM-BC-v1,
ADR-006 preserves independent partial results (issue #15). These expectations
are for unexpanded GNU C17 tokens, not compiled configurations.

- `formula.c`: `all` = **10** (base 1 + if 1 + three loops + two switch
  labels + ternary 1 + two logical operators). `else`, jumps, `switch`, the
  do-tail, a GNU label address, generic `default`, comments, literals and a
  continued macro replacement supply no other points. `contexts` = **14**
  (base 1 + if 1 + three loops + three switch labels + two ternaries + four
  logical operators). `declarations` = **6** (base 1 + three initializer
  operators + for 1 + its test's && 1).
- `choices.c`: ADR-002 `update`, S = **4** (base + common `if` + both arms),
  P = **2** (base + one `#if`).
- `physical.c`: `inventory` = **6** (base + `if`/`for` in `#if 0` + `while`
  in `#elif` + optional `if` + shared `if`); `shared` = **4** (base + both
  physical `if` tokens + one common `if`); `shared_label` = **2** (base + one
  common `case` whose switch is spelled at a different location in each arm).
  The two `same` records have distinct ranges and condition paths and values
  **1**, **2** respectively.
- `unknown.c`: the shared `while` is either a standalone loop or the do tail;
  the shared `&&` is binary or a GNU label address. Both are unknown even
  though #12 establishes each function's range. `varying_case` (lines 9–19)
  is **3** (ADR-018): the `case` of line 16 is in a `switch` only when `A` is
  taken at line 10. The combination (not `A` at line 10, `A` at line 15) has a
  `case` in the body of the `if`, outside any `switch`; no translation unit
  reads it, so it is not a state of the range and is dropped. The three that
  remain (`switch` with the `case`, `switch` without it, `if`) enter every
  arm, so every arm is counted once: `if` (line 13) and `case` (line 16) → S
  **3**, one return, nesting 1, three statements (`switch`, `if`, `return;`).
  The shared `while` of `varying_while` stays unknown: with and without the
  `do` both are combinations that exist. Typedef-name declarations
  and complex declarators are opaque runs (ADR-018) and give **2**
  (`typedef_decl`, `complex_declarator`); typedef casts, statement
  expressions and an incomplete `do` are still unknown; `kept` remains **1**. The first function spans
  lines 1–7, the second 9–19, the third 21–29. No new public diagnostics.
- `operand_context.c` (issue #15 review, ADR-018): the declaration
  `void *p = __extension__ &&done;` is an opaque run, so `__extension__` is
  not rejected, but whether the `&&` at 2:29 is binary or a GNU label address
  is not proved; this function is unknown at that `&&`.
  Ordinary binary `&&` gives **2**, and direct GNU `&&label` gives **1**.
  `sizeof` affects the child group: without it, `(x) && x` needs type-name
  evidence to distinguish a cast and a binary expression; this S is unknown.
