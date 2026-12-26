# ADR-033 supplement: entities matched under another ID

`base/` and `head/` are analyzed one after the other into one database (snapshot 1
and 2), source only, and compared with `--metric S_COMPLEXITY,M_PARAMETER_COUNT`. The
values are derived by hand from ADR-004 (`S_COMPLEXITY` is 1 plus one for each
branch) and the ADR-033 supplement, not taken from a run.

A function ID is `["PATH",[line,column],"signature",[condition path],[[line,column] of
the {,[line,column] of the }]]` (ADR-025); the signature is its token sequence. A
function not matched by ID is matched by the ID without the braces, then by the
signature, each only when both sides have exactly one of it left. `moved` is only on
the rows whose head (or macro name) is at another position. A macro definition ID is `["PATH",[line,column of
the name]]`: only a position, so another definition on that position is a different
entity, matched by name instead.

| File | base | head | Rows |
|---|---|---|---|
| `unchanged.c` | `keep` at line 1, S = 2 | a comment line above: `keep` at line 2, S = 2 | none (matched by signature, nothing changed) |
| `changed.c` | `grow` at line 1: one `if`, S = 2 | a comment line above and a second `if`: S = 3 | one `modified` row (2 → 3, delta +1), `moved: true`, `entity_id` at line 2 (head), `base_entity_id` at line 1, `source_range` 2–6, `base_source_range` 1–4 |
| `defs.c` | `LIMIT` (line 1, object-like), `ADD(x)` (line 2, one parameter) | a new `EXTRA` at line 1, `LIMIT` at line 2, `ADD(x, y)` at line 3 (two parameters) | the IDs `[1,9]` and `[2,9]` now name other definitions, so they are not matched by ID; by name: `LIMIT` unchanged (`not_applicable` both, no row), `ADD` `modified` 1 → 2 with `moved: true` (head ID `[3,9]`, base ID `[2,9]`), `EXTRA` `added` (no base side, `not_applicable` head value) |
| `arms.c` | two `pick(int x)` in the `#if A` and `#else` arms, S = 1 each | a comment line above: both one line down | the signature is twice on each side, so nothing is matched: `removed` for each base arm and `added` for each head arm (S = 1), all four `ambiguous`; the candidates of each are both IDs of the other side |

Compared each on its own:

| File | base | head | Rows |
|---|---|---|---|
| `edited.c` (`FUNCTION_LOC,S_COMPLEXITY`) | two `pick(int x)` in the arms of an `#if`, 2–5 and 7–10, LOC 4 and S 2 each | a line added in the first body: 2–6 and 8–11 | the first is matched by its ID without the braces: LOC 4 → 5, `base_entity_id` with the `}` of line 5, no `moved`; the second is then the only one left with its signature: matched, unchanged, no row. S is 2 on both sides, so `lcm gate --base` with a maximum of 1 has two `existing` violations and exits 0 |
| `two_ends.c` (`FUNCTION_LOC`) | `pick` 1–6 and `pick` 1–11 share one `{`, `tail` 8–11 (`../functions/README.md`) | a line added before the last `return`: 1–6, 1–12, 8–12 | the shorter `pick` has the same ID, no row; the longer one is then the only one left with its ID without the braces: LOC 11 → 12; `tail` 4 → 5; both with `base_entity_id`, no `moved` |
| `generated.c` (`E_COMPLEXITY`, one profile) | `DEFINE(one)` generates `one` | `DEFINE(two)` generates `two` at the same place | `one` `removed`, `two` `added`: an `effective_only` function has no signature and is matched by its ID only |

The rows come in the order of the paths (`arms.c`, `changed.c`, `defs.c`), and in a
file by ID: in `arms.c` the base arm at line 2, the head arm at line 3, the base arm
at line 6, the head arm at line 7.
