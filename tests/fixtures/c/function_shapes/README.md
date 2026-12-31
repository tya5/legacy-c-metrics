# Function head shapes (ADR-001, ADR-018)

Hand-derived expectations for which file-scope headers the boundary scan
accepts as a function definition. A definition is identified by its physical
text only (ADR-001): `words... NAME ( parameters )` followed by `{`, where the
words are specifiers, `struct X` tags, `*`, `__attribute__`/`__declspec`
groups, or identifiers that cannot be classified (macros and typedef names
alike). Nothing is expanded and no typedef is looked up. The table is
`crates/lcm-cli/tests/source_metrics.rs`; columns are LOC (inclusive lines,
counted from the first token of the head), S, B, L, C, N, R, P (parameters).

- `attributes.c`: a leading `__attribute__((weak))`, `__declspec(dllexport)`,
  `static inline` and `__inline` do not change the name. `weak_fn` 1/S1/R1/P1,
  `exported` 1/S1/P0, `helper` S2 (`a && b`) P2, `plain_inline` S1 R1 P0.
- `macro_words.c`: an unknown identifier before the return type or between it
  and the name (`secureportNON_SECURE_CALLABLE`, `PRIVILEGED_FUNCTION`,
  `portDONT_DISCARD`, `WINAPI`) is a word. `priv`: S2 (`if`), N1, R2, P1.
  `portTASK_FUNCTION(task_body, params) { for (;;) { } }` is `IDENT ( params )
  {` with no return type: the function is named `portTASK_FUNCTION` (the macro
  is not expanded), P = 2 identifiers, S2 (`for`), L1, N1.
- `knr.c`: a K&R definition `f(a, b) int a; int b; { ... }`; P counts the
  identifiers in the list. `old_add` spans lines 1–4 (P2), `old_ptr` lines 5–10
  (S2, B1, N1, R2, P1), `old_bare(a) { ... }` has no declaration list (P1),
  `old_t(x) T x;` has a typedef-name declaration (P1).
- `proto_macros.c`: `NAME(a, b) MACRO;` prototypes are not K&R headers (their
  tail has one token and names no listed identifier). Eight `#if`-guarded
  copies used to be kept as eight forking headers (2^8 > 64 states); the
  scanner now resets at each `;` and `after_protos` (line 26) is found. 16
  directives over 26 SLOC.
- `pack_struct.c`: `PACK_STRUCT_BEGIN struct hdr { ... } PACK_STRUCT_STRUCT;`
  is an aggregate definition, not a function candidate. The trailing
  `PACK_STRUCT_END` on line 5 is a word of the next head, so `after_pack` is
  found with LOC 2 (lines 5–6): the physical head starts at the first token
  after the previous `;`.
- `check_framework.c`: `START_TEST(name)` newline `{` is `IDENT ( params ) {`;
  P1. `END_TEST` after the previous `}` is a word of the next head, so the first test
  spans lines 1–4 (LOC 4, S1) and the second test lines 5–9 (LOC 5, S2, B1, N1).

- `wrapped_type.c` (ADR-101): `EXPORT(int) plain(void) {` has no type before
  `EXPORT(...)`, the parameters of a prototype after the second name and the
  body behind them, so the second name is the function's and `EXPORT(int)` is
  in front of the head, as `static`, an attribute or the call `POOL(a)` (ADR-025
  R4) before it is. The function starts at the first of these tokens. `declared`
  (line 4) is a declaration that ends at its `;`: `plain` is line 5 alone, not
  lines 4–5. `plain` LOC 1/S1/R1/P0, `text` lines 6–11 (LOC 6, S2, B1, N1, R2,
  P1), `empty` S1 R0 P0, `marked` S2 (`a && b`) C1 R1 P2, with an attribute on
  both sides, `pooled` S1 R1 P0. Five functions, S 7 (total), maximum 2, mean
  1.4; maximum LOC 6, mean 10 / 5. Directives: 2 over 14 SLOC.
- `not_wrapped_type.c` (ADR-101, ADR-108): what does not meet the three
  conditions of a wrapped return type. Lines 1–5 are
  `unsupported_source_function_declarator`: a type before the first name (1), a
  list of only identifiers after the second (2), a word (3) or a tag (4) that
  may be the type before the first, something other than an attribute between
  the second list and the body (5). Lines 7–10 are K&R definitions behind two
  calls (ADR-108), with the same diagnostic. Where no parameter is declared that
  the first call lists (7, `int`; 10, `p`), the head ends at the first `;` and
  the body has none. Where one is (8, `T`; 9, `a`, which has the tokens of 8),
  the head is kept and neither call is named. The others are functions: `listed`
  (6) a K&R definition, `listed_after` (11) with a type before the first name,
  `plain_old` (12) without a macro, `after` (13, the form of ADR-101). Each is
  S1 R1, and P1 for the three with a parameter. The first loss makes the file's
  aggregates
  `unproven_source_structure`. A type that may be before the first call does not
  matter where the head is lost (14). 14 SLOC.
- `guarded_head.c` (ADR-108): the `{` of line 4 has a head where `GUARDED` is
  defined and none where it is not. The head is read, so there is no
  `unsupported_source_function_declarator`, and `guarded` is the function.
- `macro_pair.c` (the second limit of ADR-101): `ISR(vector) OPTION() {`, a macro
  that makes the head and one behind it, has the same tokens as `EXPORT(void)
  empty() {`, so the function is named `OPTION`. LOC 1, S1, R0, P0.

Not accepted (still `unsupported_source_function_declarator`, see
`../functions/unsupported.c`): a function returning a function pointer and a
parenthesized direct declarator.
