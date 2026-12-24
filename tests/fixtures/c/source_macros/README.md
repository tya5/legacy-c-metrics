# Macro count fixtures

Hand-derived expectations for M_DEFINITION_COUNT and PP_DEPENDENCY_COUNT
(`docs/metric-catalog.md` §6, ADR-004/006). Both are lexical: they come from the
directive scan over unexpanded tokens, every `#if` arm included. The table is
`crates/lcm-cli/tests/macro_counts.rs`; nothing here is tool output.

- **M_DEFINITION_COUNT** (scope M): one per logical `#define` (a line
  continuation does not add one), in every arm, a redefinition counted again;
  `#undef` is not counted. It does not depend on the conditional structure, so
  it is always available.
- **PP_DEPENDENCY_COUNT** (scope P): distinct identifiers in `#if`/`#elif`
  expressions and the operand of `#ifdef`/`#ifndef`. `defined` and the
  `__has_*` operator names are not counted; the operand of `__has_include` is a
  header name (`<a.h>`, `"b.h"`), not an identifier. Names in `#define` and
  `#undef` are not counted. When a conditional expression or macro name is
  missing, the value is unknown with the same reason as P_COMPLEXITY
  (`ambiguous_source_range`).

## macros.c

`#define` lines: 1 `VERSION`, 2 `SQUARE`, 3 `VERSION` (redefinition), 6
`IN_IF_ARM`, 8 `IN_ELIF_ARM`, 10 `SQUARE` (redefinition, in the `#else` arm),
13–14 `CONTINUED` (one logical directive), 17 `LEVEL`. The `#undef` on line 4 is
not counted. M_DEFINITION_COUNT = 8.

Names by directive: line 5 `FEATURE_A`, `FEATURE_B` (`defined` is not a
name); line 7 `FEATURE_A` (again), `LEVEL`; line 12 `FEATURE_A` (again); line
16 `LEVEL` (again); line 19 `NO_A` (`__has_include(<a.h>)` contributes nothing);
line 21 `VERSION` (`__has_include("b.h")` contributes nothing); line 24 `X`, `Y`
(`X` twice). Distinct: `FEATURE_A`, `FEATURE_B`, `LEVEL`, `NO_A`, `VERSION`, `X`,
`Y`. PP_DEPENDENCY_COUNT = 7.

## malformed.c

One `#define`, so M_DEFINITION_COUNT = 1. The `#if` has no expression, so the
dependency set cannot be proven: PP_DEPENDENCY_COUNT is unknown with
`ambiguous_source_range`, exactly like P_COMPLEXITY of the same file.

## none.c

No directives: both are 0.
