# ADR-076: findings from external tools' SARIF logs

Every value below is derived by hand from ADR-076, not taken from a run. The logs are written by
hand in the shape the tools write them (SARIF 2.1.0: Cppcheck's and GCC's `-fdiagnostics-format=sarif`
use `ruleId`, `level`, `message.text`, `locations[0].physicalLocation`); no third-party source is
in them. The test (`crates/lcm-cli/tests/sarif_import.rs`) copies this directory to a temporary
root, replaces `@ROOT_URI@` in the logs with the root's `file:` URI (with a final `/`), and runs
two build profiles over it:

- `debug`: the compiler ran in the root; `main.c util.c utf.c t1.c t2.c gen/skipped.c`; the
  configuration excludes `gen/**` and has one exclusion, `cppcheck:constParameter` in `main.c`
  (reason `vendor style`). Its logs: `--sarif debug=cppcheck=sarif/cppcheck` and
  `--sarif debug=gcc=sarif/gcc`.
- `bare`: `main.c` only, with no `sarif`.

The sources (line: text):

| File | Lines |
|---|---|
| `main.c` | 1 `#include "h.h"`, 2 `int run(int *p) {`, 3 `    int x = *p;`, 4 `    return x + helper(x);`, 5 `}`, 7 `int other(void) {`, 8 `    return 0;`, 9 `}` |
| `h.h` | 1 `static inline int helper(int v) {`, 2 `    return v * 2;`, 3 `}` |
| `util.c` | 1 `int util(int argc) {`, 2 `    return 0;`, 3 `}` |
| `utf.c` | 1 `int jp(void) {`, 2 `    /* 😀 */ int v = 1;`, 3 `    return v;`, 4 `}` |

## The inputs (`result.evidence_inputs`)

The ids follow the profile's order, then the recorded path, then the run. `debug` has no `.su`, so
they start at 0; `bare` has none.

| id | file, run | `standard` | `tool` / `tool_version` | `other_kinds` | `unmatched` |
|---|---|---|---|---|---|
| 0 | `sarif/cppcheck/main.sarif`, 0 | `cppcheck` | `Cppcheck` / `2.13.0` | 2 | 4 |
| 1 | `sarif/cppcheck/main.sarif`, 1 | `cppcheck` | `Cppcheck` / `2.13.0` | 0 | 0 |
| 2 | `sarif/cppcheck/t1.sarif`, 0 | `cppcheck` | `Cppcheck` / `2.13.0` | 0 | 0 |
| 3 | `sarif/cppcheck/t2.sarif`, 0 | `cppcheck` | `Cppcheck` / `2.13.0` | 0 | 0 |
| 4 | `sarif/gcc/gcc.sarif`, 0 | `gcc` | `GNU C17` / `13.2.0` | 0 | 1 |

Input 0 has ten results: a `pass` and a `review` result are not failures (`other_kinds` 2); one
failure has no `locations` (`unmatched`); one is in `gen/skipped.c`, which the configuration excludes,
one in `/usr/include/stdio.h`, outside the root, and one at `main.c` line 99, which has 9 lines (each
`unmatched`: 4 in all). The other four make findings. Input 4's third result is at `main.c` line 3
column 999; the line has 15 bytes, so it is `unmatched` too.

## The findings of `debug` (in the order of the snapshot: path, line, column)

| Path, position | Rule | Severity | Function | Suppression | Input | Why |
|---|---|---|---|---|---|---|
| `h.h` 2:12 (twice) | `cppcheck:integerOverflow` | warning | `helper` | none | 2 | `t1.sarif` has the result once, `t2.sarif` twice (a per-unit log repeats a header's result): the count is the largest, 2, and the input is the smallest, 2. |
| `main.c` 3:13 | `cppcheck:nullPointer` | error | `run` (2 to 5) | none | 0 | Written by input 0 and input 1 (the same result): one finding, as the counts are 1 and 1. The URI is relative, `uriBaseId` `SRCROOT`, which `originalUriBaseIds` gives as the root. |
| `main.c` 4:5 | `cppcheck:constParameter` | warning | `run` | reason `vendor style`, exclusion 0 | 0 | The exclusion applies first; the result's own `inSource` suppression (`ignored in source`) is not used. |
| `main.c` 8:5 | `cppcheck:unreachableCode` | note | `other` (7 to 9) | reason `checked by review`, exclusion null | 0 | The rule comes from `ruleIndex` 0; the level is that rule's `defaultConfiguration`; of the two suppressions only the `accepted` one counts (the `underReview` one does not). |
| `util.c` 1:14 | `gcc:-Wunused-parameter` | warning | `util` | none | 4 | The message is `messageStrings.unusedParam` with `{0}` = `argc`. The URI's `uriBaseId` is `%SRCROOT%`, which the log does not define (the reader gives it), so it is a relative URI with no base: from the compile's directory (the root) it names the one file `util.c`. Edition `13.2.0`. |
| `util.c` 2:5 | `gcc:-Wunused-value` | warning | `util` | none | 4 | The message is a `text`, `value of '{0}' is unused`, with `arguments` `["argc"]`: the placeholder is replaced in a `text` too (SARIF 2.1.0 §3.11.5). |
| `utf.c` 2:20 (`cppcheck`) | `cppcheck:unusedVariable` | warning | `jp` (1 to 4) | none | 0 | Column 18 in UTF-16 code units (the default `columnKind`): before `v` there are 4 spaces, `/*`, a space, the emoji (2 units; 4 bytes), a space, `*/`, a space, `int`, a space = 17 units and 19 bytes: byte column 20. |
| `utf.c` 2:20 (`gcc`) | `gcc:-Wunused-variable` | warning | `jp` | none | 4 | Column 17 in Unicode code points (`columnKind` `unicodeCodePoints`): 16 code points before `v`, the same 19 bytes: byte column 20. A different standard is a different finding. |

That is 9 findings in `debug` (`h.h` twice). `macro` is null for all of them; every `rule.edition` is the
log's `tool.driver.version` (`2.13.0`, `13.2.0`). `bare` has none of them: its `findings` have no imported
finding, and `findings_availability` of every file in both profiles is what the units give, as without any
log.

## `lcm findings`

`counts` of `debug`: `cppcheck` `integerOverflow` warning 2; `nullPointer` error 1; `constParameter`
warning 1 (suppressed 1); `unreachableCode` note 1 (suppressed 1); `unusedVariable` warning 1; `gcc`
`-Wunused-parameter` 1, `-Wunused-value` 1, `-Wunused-variable` 1. With `fail_on = ["cppcheck:nullPointer"]` the `main.c` 3:13
finding is failing; `fail_on = ["misra:1.1"]` is `invalid_config` at `rules.fail_on[0]` (no input of the
snapshot has the standard `misra`), and `["cppcheck:neverSeen"]` is accepted (the rule list of an imported
standard is not checked).
