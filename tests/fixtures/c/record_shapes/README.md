# struct/union definitions in E (ADR-059)

Hand-derived. The E values of a record are read from the definition Clang reads in a
profile, matched to the record entity (ADR-054) by where its `struct`/`union` keyword is
spelled. Each row is `members / pointers / array dimensions / nesting depth`.

- members: the FieldDecls; an anonymous nested record without a declarator is one, an unnamed
  bit-field none.
- pointers: from the outside of a member's canonical type, the pointers met, through arrays,
  ending at a function type (`int **(*q)[2]` is 3).
- array dimensions: the arrays met from the outside, ending at a pointer (`int a[2][3]` is 2,
  `int (*p)[3]` is 0).
- nesting depth: 1 + the deepest by-value member record (an array's element counts), pointers
  are not followed.

## shapes.c (RECORD_TYPE_COUNT in E = 11; 12 entities)

| line | record | p | q (`-DWIDE=1`) | why |
|---|---|---|---|---|
| 4 | `struct hidden` | 2/1/1/1 | same | `int_ptr p` is `int *` (S counts 0 `*`), `row_t r` is `int[3]` (S counts 0 `[`) |
| 9 | `struct ptrs` | 1/1/0/1 | same | `int (*p)[3]`: one pointer, the array is behind it (S counts the `[3]`: 1) |
| 13 | `struct deep` | 2/3/2/1 | same | `q` is pointer, array, pointer, pointer: 3, array dimensions 0; `grid[2][3]`: 2 |
| 18 | `struct leaf` | 1/0/0/1 | same | |
| 19 | `struct mid` | 2/0/1/2 | same | `l` and `ls[2]` hold `leaf` by value (an array's element too): 1 + 1 |
| 20 | `struct top` | 2/1/0/3 | same | `m` is `mid` (2): 1 + 2; `next` is a pointer to `top`, not followed |
| 22 | `struct anon` | 3/0/0/2 | same | `x`, the implicit field of the anonymous `struct { y; z; }` (one member), `u`; both nested records are 1: 1 + 1 |
| 24 | anonymous `struct` in `anon` | 2/0/0/1 | same | `y`, `z` |
| 25 | `union` in `anon` | 2/0/0/1 | same | `i`, `f` |
| 28 | `struct armed` | 2/0/0/1 | 3/0/0/1 | p reads `narrow` and `always`; q reads `wide`, `wider` and `always` (S counts all 4) |
| 39 | `struct gone` | not_applicable | not_applicable | its arm (`NEVER`) is skipped in both profiles |
| 46 | `struct local` (in `use`) | 1/0/1/1 | same | `c[4]` |

`MAKE(made);` defines `struct made` from a macro's replacement list (line 42): the keyword is
spelled in the `#define`, which has no entity, so it has no value and is not in the count.
The count is the 11 entities p and q read (`gone` is not read).

## Headers (profile p: shapes.c, tu_a.c with `-DEXTRA=1`, tu_b.c)

| file | record | p | why |
|---|---|---|---|
| shared.h | `struct shared` (1,1) | translation_unit_dependent | tu_a.c has `extra` and `base` (2), tu_b.c only `base` (1); the file's count is unknown too, with one warning naming the units |
| plain.h | `struct plain_h` (1,1) | 2/1/0/1 | both units give the same shape; count 1 |
| only_a.h | `struct only_a` (2,1) | 1/0/0/1 | only tu_a.c defines `A_ONLY`; the other unit's skipped arm is no vote; count 1 |

tu_a.c and tu_b.c define nothing: their count is 0. Profile q has no unit that is or reads
these files: every value is `missing_build_profile`.
