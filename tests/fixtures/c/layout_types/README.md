# Member types, byte order and enums (ADR-107)

Hand-derived from the C rules, the targets' ABIs and Clang's rules for the type of an `enum`, not
taken from a run. The analysis root is `src/`; `sdk/` is outside it (`-I../sdk`), and the test
excludes `src/excluded.h` with a configuration file. Every profile names its `--target`.

- `p64`: `--target=x86_64-unknown-linux-gnu`; `types.c`, `other.c`. `long` and pointers have 64
  bits, `char` is signed.
- `short`: `--target=arm-none-eabi -fshort-enums`; `types.c`. `long` and pointers have 32 bits,
  `char` is unsigned, an `enum` has the smallest type that holds its values.
- `big`: `--target=armeb-none-eabi`; `types.c`. As `short`, but big-endian and an `enum` has at least
  32 bits.

A type is written `kind/element_bits[dimensions] spelling -> file:line:column`; `?` is an array
without a length, and nothing after the spelling a null `target`.

## Members of `types.c`

`p64`; then what the other two profiles have instead.

| member | type in `p64` | `short` | `big` | why |
|---|---|---|---|---|
| `scalars.plain` | signed_integer/8 `char` | unsigned_integer/8 | unsigned_integer/8 | the target's `char` |
| `narrow` | signed_integer/8 `signed char` | | | |
| `byte` | unsigned_integer/8 `unsigned char` | | | |
| `flag` | boolean/8 `_Bool` | | | |
| `real` | floating/32 `float` | | | |
| `half` | unsigned_integer/16 `unsigned short` | | | no typedef, no qualifier |
| `wide` | signed_integer/64 `long` | /32 | /32 | |
| `text` | pointer/64 `const char *` | /32 | /32 | the pointer's own `const` is removed, the pointee's is not |
| `callback` | pointer/64 `int (*)(void)` | /32 | /32 | |
| `pair` | other/64 `_Complex float` | | | |
| `bits` | unsigned_integer/32 `unsigned int` | | | the declared type; the width 3 is `size_bits` |
| `access` | enum/32 `enum mode` -> types.c:8:1 | /8 | | |
| `nested.at` | struct/32 `struct point` -> types.h:1:1 | | | |
| `word` | union/32 `union word` -> types.h:3:1 | | | |
| `state` | enum/32 `state_t` -> types.h:4:9 | /8 | | without a tag Clang spells the typedef that names it |
| `color` | struct/32 `_Atomic(struct rgb)` -> types.h:2:1 | | | 24 bits, 32 as an atomic type; the kind and the target are those of `struct rgb` |
| `out` | struct/32 `struct outside` | | | defined outside the root |
| `out_mode` | enum/32 `enum outside_mode` | /8 | | the same |
| `left_out` | struct/32 `struct excluded` | | | defined in an excluded file |
| `made` | struct/32 `struct made` | | | its keyword is in a macro's replacement list |
| `hidden` | enum/32 `enum hidden` | /8 | | the same |
| `unnamed` | struct/32 `struct (unnamed)` -> types.c:38:5 | | | the spelling has no path and no line |
| (anonymous) | union/32 `union (anonymous)` -> types.c:39:5 | | | the same |
| `arrays.grid` | unsigned_integer/16[2,3] `unsigned short` | | | the outermost length first |
| `corners` | struct/32[4] `struct point` -> types.h:1:1 | | | |
| `names` | pointer/64[2] `char *` | /32 | /32 | |
| `none` | signed_integer/32[0] `int` | | | a length of 0 is a length |
| `tail` | signed_integer/8[?,4] `char` | unsigned_integer/8 | unsigned_integer/8 | only the array without a length has none |

`byte_order` is `little` in `p64` and `short`, `big` in `big`.

## Enums

`size_bits`, sign and constants. Clang gives an `enum` without a negative value an unsigned type.

| enum | `p64` | `short` | `big` | why |
|---|---|---|---|---|
| `types.c` `mode` 8:1 | 32 unsigned READ=0 WRITE=1 | 8 | 32 | |
| `big` 50:1 | 64 signed NEGATIVE=-1 BEYOND=4294967296 | same | same | 34 bits are needed |
| `top` 51:1 | 64 unsigned TOP=18446744073709551615 | same | same | more than a signed 64-bit integer holds |
| `color` 54:1 | 32 unsigned RED=0 GREEN=1 | 8 | 32 | the constants come from a macro, the keyword does not |
| `arm_only` 61:1 | `not_applicable` | 8 unsigned ARM=3 | 32 | its arm is skipped in `p64` |
| `types.h` `state_t` 4:9 | 32 unsigned OFF=0 ON=5 LAST=6 | 8 | 32 | the first typedef name |
| `shared.h` `differs` 1:1 | `translation_unit_dependent` | 8 unsigned FIRST=0 SECOND=1 | 32 | `other.c` defines `EXTRA`, `types.c` does not |
| `other.c` without a name 4:1 | 32 unsigned UNNAMED=7 | `missing_build_profile` | the same | |

Not in `enums`: `hidden` (its keyword is in a replacement list) and `gone` (no profile takes its arm).

`retyped` in `shared.h` has the same size and offsets in both units of `p64`, but `value` is `int` in
`types.c` and `unsigned int` in `other.c`: `translation_unit_dependent`.
