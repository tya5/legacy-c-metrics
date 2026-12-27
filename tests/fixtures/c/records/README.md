# struct/union definitions (ADR-054)

Hand-derived. A record is a `struct`/`union` definition with a body in the file, all
conditional arms read once, nested ones and those inside function bodies included. Its
ID is (path, the keyword's [line, column]). A member is one declarator; `*` and `[`
count in the declarator outside parameter lists; an unnamed bit-field is not a member; an
anonymous nested `struct`/`union` without a declarator is one member (a tagged one
without a declarator is not: C11 6.7.2.1, it declares only the tag).

## shapes.c (RECORD_TYPE_COUNT = 12)

| line | record | members | `*` max | `[` max | why |
|---|---|---|---|---|---|
| 1 | `struct plain` | 7 | 2 | 2 | `a`, `b`, `name`, `names`, `flags`, `grid`, `open` = 7 (`int : 5;` and `unsigned : 0;` are unnamed bit-fields); `char **names` has 2 `*`; `grid[2][3]` 2 `[`, `open[]` 1 |
| 12 | `struct handler` | 6 | 2 | 3 | `on_event`, `table`, `lookup`, `counter` (arm A), `counter` (arm B), `extra` = 6 (both arms are read); `on_event`: the `*` of `(*on_event)` only, those of `int *code, char **text` are in the parameter list: 1; `table[4]` in `(*table[4])`: 1 `*`, 1 `[`; `char *(*lookup)(...)`: the `*` after `char` and the one in `(*lookup)` = 2, the `*` of `const char *key` is not counted; `extra[8][8][2]` 3 `[` |
| 24 | `struct outer` | 6 | 1 | 0 | `id`; the anonymous `struct {...};` (one member); `value` (the anonymous union with a declarator); `first`, `second` (`struct inner {...} first, second;` is two declarators); `link` = 6. `struct tagged_only {...};` has no declarator and a tag: no member. `struct inner *link` is a use, not a definition; its `*` makes 1 |
| 26 | anonymous `struct` in `outer` | 2 | 0 | 0 | `x`, `y` |
| 30 | anonymous `union` in `outer` | 2 | 0 | 0 | `i`, `f` |
| 34 | `struct inner` | 1 | 0 | 0 | `c` |
| 38 | `struct tagged_only` | 1 | 0 | 0 | `q` |
| 43 | anonymous `struct` of `typedef struct { int v; } anon_t;` | 1 | 0 | 0 | `v`; the typedef name is not a record |
| 45 | `struct empty` | 0 | 0 | 0 | no member: 0, not unknown |
| 47 | `struct packed_t` | 2 | 0 | 0 | `c`, `i`; the attribute between the keyword and the tag is skipped |
| 49 | `struct wire` | 2 | 0 | 0 | `PACK_FIELD(unsigned char, ver);` is one declaration (its comma is inside parentheses) = 1; `_Static_assert(...);` declares nothing; `len` = 1 |
| 62 | `struct local` (in `use`) | 1 | 0 | 1 | `k[3]` |

Not records: `struct fwd;`, `struct fwd *pf;`, `enum color {...};`, the return type of
`struct plain make(void);`.

Members of the file's records: 7+6+6+2+2+1+1+1+0+2+2+1 = 31 over 12 definitions; in order
0,1,1,1,1,2,2,2,2,6,6,7: mean 31/12, nearest-rank median (rank 6) 2, p90 (rank 11) 6,
p95 (rank 12) 7.

## heads.c (RECORD_TYPE_COUNT = 9)

What stands between the keyword and the `{` (ADR-054 supplement): identifiers, and
parenthesised groups after an identifier. A bare identifier is one without a group after it;
exactly one is the tag, none is anonymous, two or more leave `name` null. The words are
not expanded, so `PACKED` is never known to be a macro.

| line | record | name | members | why |
|---|---|---|---|---|
| 4 | `struct PACKED tag1 {` | null | 1 | two bare identifiers: which is the tag is not known |
| 6 | `struct ALIGN(4) tag2 {` | `tag2` | 2 | `ALIGN(4)` is a group; `tag2` is the one bare identifier |
| 8 | `typedef struct PACKED {` | `PACKED` | 1 | one bare identifier is taken as the tag |
| 10 | `struct A B {` | null | 1 | two bare identifiers |
| 12 | `struct holder` | `holder` | 2 | `first`; the anonymous `struct { int g; };` (no bare identifier) is 1; `struct T { int h; };` has one (a tag) and no declarator: 0 |
| 14 | anonymous `struct` | null | 1 | `g` |
| 15 | `struct T` | `T` | 1 | `h` |
| 18 | `struct unsure` | `unsure` | unknown | the nested `struct A B { ... };` has two bare identifiers and no declarator: anonymous or not is not known, so the three values are `unknown/unproven_source_structure` |
| 20 | `struct A B` (nested) | null | 1 | `l`; it is an entity in any case |

`struct ordinary make(int a)` (line 23) is a function returning a struct: its `{` is the
function's body, not a record. `struct ordinary o = {` is an initialiser, not a definition.

## ambiguous.c

`struct a_or_b {` and `struct a_or_b2 {` share one `}`: which `{` the `}` closes depends
on the arm. Neither is a record, and the file's `RECORD_TYPE_COUNT` is
`unknown/unproven_source_structure`. `struct fine { int y; };` (line 8) is a record: 1
member, 0, 0.

## unproven.c

`int a` / `#if A ; int b` / `#endif ;`: the arm of the group inside the declaration has a
`;` that the other path does not, so the declarators of `struct split` (line 1) cannot be
told: its three values are `unknown/unproven_source_structure`. `struct ok` (line 9): 1,
0, 0. The file's `RECORD_TYPE_COUNT` is 2 (both bodies are known).

## Aggregation (`lcm report`, ADR-054)

Over the three files (15 definitions; `split` unknown):

- `TYPE_MEMBER_COUNT` file groups: shapes.c sum 31, min 0, max 7, entity_count 12;
  ambiguous.c sum 1 (one definition); unproven.c: one measured (`ok`), one unknown
  (`split`), so the group is `unknown/unproven_source_structure`.
- repository: 15 values, 14 measured and 1 unknown: `unknown`.
- Without unproven.c, the repository group is sum 32, min 0, max 7, 13 values.
- `TYPE_POINTER_INDIRECTION_MAX` over shapes.c: max 2.
- `RECORD_TYPE_COUNT`: shapes.c 12; ambiguous.c unknown, so the repository sum with it is unknown.
