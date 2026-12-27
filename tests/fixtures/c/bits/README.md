# BITWISE_EXPRESSION_COUNT, BIT_FIELD_COUNT, FIXED_WIDTH_TYPE_RATIO fixture (ADR-064)

Hand derivation of `tests/fixtures/c/bits/`, owned by `crates/lcm-cli/tests/bit_metrics.rs`. All three
metrics exist only in E (per build profile). Profile `p` compiles a file as it is, profile `q` with
`-DQ`.

## `ops.c`: BITWISE_EXPRESSION_COUNT

Binary `&` `|` `^` `<<` `>>`, the compound assignments `&=` `|=` `^=` `<<=` `>>=` and unary `~`, in the
evaluated expressions of the function (the walk of STATE_MUTATION_COUNT; macro-expanded ones count).
`&&` `||` `!`, the address-of `&`, `-` and `?:` do not; nothing inside `sizeof`.

| function | p | q | derivation |
|---|---|---|---|
| ops | 10 | 10 | `a & b` 1; `r \|= …` and `a \| b` 2; `r ^= …` and `a ^ b` 2; `r <<= 1` 1; `r << 2 >> 1` 2; `r >>= 1` 1; `~r` 1. |
| logical | 0 | 0 | `&&`, `\|\|`, `!` are logical. |
| address | 0 | 0 | `&x` and `&p[0]` take addresses; `-x`, `?:`. |
| mixed | 2 | 2 | `a && b & 1`: the `&` binds tighter, `&&` is not counted: 1; `return a & b` 1. |
| in_sizeof | 0 | 0 | both operands are unevaluated. |
| in_macro | 3 | 3 | `SET` expands `\|=`; `MASK` expands `&`; the `^`. |
| assign | 5 | 5 | the five compound assignments. |
| shifts | 2 | 2 | `<<` and `>>`. |
| tilde | 1 | 1 | `~a`. |
| arm | 2 | 1 | `p`: `a \| 1 \| 2`. `q`: `a & 1`. |

## `records.c`: BIT_FIELD_COUNT

The bit-field `FieldDecl`s of each definition, unnamed ones (`unsigned : 2;`, `unsigned : 0;`) included;
a bit-field of an anonymous nested record belongs to that record. Records in the order of their keywords.

| record | p | q | derivation |
|---|---|---|---|
| `flags` | 5 | 5 | `a`, `b`, the unnamed `: 2`, `c`, the unnamed `: 0`; `plain` is not one. |
| `none` | 0 | 0 | |
| `packet` (union) | 0 | 0 | its member `half` is a struct, not a bit-field. |
| the tagless struct of `half` | 2 | 2 | `lo`, `hi`. |
| `outer` | 1 | 1 | `z`; the fields of `inner` are not its own. |
| `inner` | 2 | 2 | `x`, `y`. |
| `holder` | 0 | 0 | |
| the anonymous struct of `holder` | 2 | 2 | `lo`, `hi`. |
| `conf` (the `#ifdef Q` definition) | not_applicable | 2 | the arm is skipped in `p`; `q`: `f`, `g`. |
| `conf` (the `#else` definition) | 1 | not_applicable | `p`: `f`; the arm is skipped in `q`. |
| `from_macro` | 2 | 2 | `BITS(m1)` and `BITS(m2)` expand to bit-fields; `other` is not one. |

## `types.c`: FIXED_WIDTH_TYPE_RATIO

Counted: variables (file scope, block scope, `static`, `extern`), the parameters of function
declarations and definitions (an array parameter by its element type as written), and the named
members; an array by its element type. Integer: the canonical type is a built-in integer type that is
not `_Bool` (`char` is one; pointers and enums are not). Fixed width: a typedef of the written type's
chain is `int8_t` … `uint64_t`. Typedefs and return types are not declarations here.
`typedef uint32_t u32;` (`p`) makes `u32` fixed; `typedef unsigned int u32;` (`q`) does not.

| declaration | integer | fixed in p | fixed in q |
|---|---|---|---|
| `uint8_t a` | yes | yes | yes |
| `u32 b` | yes | yes | no |
| `plain_u32 c`, `unsigned int d`, `char e` | yes (3) | no | no |
| `int8_t f[4]`, `extern int16_t l` | yes (2) | yes | yes |
| `int *g`, `enum color h`, `color_t i`, `_Bool j`, `bool_t k` | no | | |
| `DECLARE(uint32_t, mm)` (one name from a macro) | yes | yes | yes |
| `struct s`: `m1` (uint16_t), `m2` (int), `m3 : 3` (unsigned), `m4 : 2` (uint8_t); the unnamed `: 0` is no member | yes (4) | 2 | 2 |
| `proto(uint32_t x, int y)` | yes (2) | 1 | 1 |
| `fn(u32 p1, int p2, char *p3, uint8_t p4[2])`: `p1`, `p2`, `p4` | yes (3) | 2 (`p1`, `p4`) | 1 (`p4`) |
| `fn` locals `int local1`, `static uint64_t local2`, `int8_t local3[2][3]` | yes (3) | 2 | 2 |
| `q`: `uint8_t q1`, `int q2`, `int q3` | yes (3) | | 1 |

`p`: integers 8 + 4 + 2 + 3 + 3 = 20, fixed 5 + 2 + 1 + 2 + 2 = 12: 12/20.
`q`: integers 20 + 3 = 23, fixed 4 + 1 + 2 + 1 + 1 + 2 = 11: 11/23.

`empty.c` writes only a pointer, a `_Bool`, an enum object, a typedef and a function without parameters:
no integer declaration, `not_applicable` in both profiles.

## `headers/` (profile `p`: `tu_a.c` with `-DKIND=uint32_t -DWIDE`, `tu_b.c` with `-DKIND=unsigned`)

| value | result | derivation |
|---|---|---|
| `shared.h` FIXED_WIDTH_TYPE_RATIO | `translation_unit_dependent` | `KIND field_value`, `int other_value` and the parameter `v` of `clamp`: 1 fixed of 3 in `tu_a.c`, 0 of 3 in `tu_b.c`. |
| `shared.h` `hdr` BIT_FIELD_COUNT | `translation_unit_dependent` | `a` (and `b` with `WIDE`): 2 in `tu_a.c`, 1 in `tu_b.c`. |
| `shared.h` `clamp` | `translation_unit_dependent` | `v & 1 \| 2`: 2 in `tu_a.c`; `v & 1`: 1 in `tu_b.c`. |
| `plain.h` FIXED_WIDTH_TYPE_RATIO | 1/5 | `small` (int8_t), `wide`, the members `lo`, `hi` of `pair` and the parameter `v` of `swap`: 1 fixed of 5 in both. |
| `plain.h` `pair` BIT_FIELD_COUNT | 2 | both units. |
| `plain.h` `swap` | 3 | `<<`, `>>` and `\|`, both units. |
