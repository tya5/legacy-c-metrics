# STATEMENT_COUNT, S side (ADR-030, Issue #64)

`statements.c` is read without a build profile: unexpanded tokens, every
conditional arm written. The values are counted by hand from the ADR-030 rule:
a declaration (one per declaration), an expression statement, `if`, `switch`,
`while`, `do`, `for`, `goto`, `continue`, `break`, `return` and `asm` are one
each. A compound statement, a null statement `;`, a label, `case`/`default`
and `else` are zero. A `for` header's first clause is one when it is a
declaration and zero when it is an expression; its condition and increment
are zero. Braces of `struct`/`union`/`enum` bodies and of initializers are
not statements. Where the code has no macros, E gives the same value: the
test `source_and_effective_statement_counts_agree_without_macros` checks it for
`declarations`, `control`, `loops`, `blocks`, `empty` and `machine`. The E side's
own fixture is `../statements/`.

| function | value | derivation |
|---|---|---|
| `declarations` | **8** | `int a, b;` 1, `int c = n;` 1, `struct pt {..} p;` 1, `table` 1, the anonymous struct `v` with nested initializer braces 1, `enum {..} level;` 1, `a = b = c;` 1, `return` 1 |
| `control` | **15** | `int r` 1, `if` 1, `r = 1;` 1, `else if` 1 (the `else` is 0), `r = 2;` 1, `r += 1;` 1, the null statement after the last `else` 0, `switch` 1, `r = 0;` 1, `break` 1, `case 1:` and `default:` 0, `r = 3;` 1, `while` 1, `r--;` 1, `do` 1, `r++;` 1, the `while (...)` tail of the `do` 0, `return` 1 |
| `loops` | **24** | `int i, s` 1; `for (i = 0; ..)` 1 (expression init 0) + `s += i;` 1; `for (int j ..)` 1 + its declaration 1, `if` 1, `continue` 1, `if` 1, `break` 1, `s += j;` 1; `for (unsigned long k = 0, m = 4; ..)` 1 + declaration 1 + null body 0; `for (uint u ..)` 1 + declaration 1 (a name followed by a name) + `s += u;` 1; `for (struct node *p ..)` 1 + 1 + `s++;` 1; `for (node_t *q ..)` 1 + 1 (a name, `*`, a name) + `s++;` 1; `for (;;)` 1 + `goto` 1; the label `out:` 0; `return` 1 |
| `blocks` | **2** | the two nested compound statements 0, `n++;` 1, the null statement 0, `return` 1 |
| `empty` | **0** | |
| `machine` | **2** | the `asm` statement 1, `*p = 0;` 1 |
| `macros` | **4** | the macro calls are read as function calls without expansion: `CHECK(n);` 1, `TRACE(n);` 1 (E: it expands to nothing, so E counts 0 here), `if` 1, `CHECK(n + 1);` 1; `GUARD(n)` has no `;` and is not a statement (E counts the expanded `if` and its call) |
| `arms` | **5** | every arm is written: `if` 1, `n = 1;` 1 in the `#if` arm, `n = 2;` 1, `n = 3;` 1 in the `#else` arm, `return` 1 |
| `partial` | **3** | `if` 1 (written in the `#ifdef` arm), `n = 0;` 1 (the body of that `if` in one arm and a plain statement in the other: one textual statement), `return` 1 |
| `roles` | **2** | the `;` after the `}` is the end of a declaration `int a[] = {..};` in the `#else` arm and a null statement in the `#if` arm: a token that ends a statement in some arm is one statement (1), `return` 1 (E: 2 with `FLAG` undefined, 1 defined) |
| `unknown` | unknown / `unproven_source_structure` | a GNU statement expression `({ .. })` holds statements that this scan does not follow (ADR-018) |
| `kept` | **1** | `return` 1; the function after the unknown one keeps its value |

A statement is counted where it is recognised: at the `;` of a declaration or
an expression statement, and at the keyword of `if`, `switch`, `while`, `do`,
`for`.
A macro call at the end of a block without a `;` is not a statement. A call
without a `;` followed by more statements cannot be told from the first part
of the next statement, so the two are one statement.
