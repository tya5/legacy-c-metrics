# ADR-036 supplement (Issue #71): gate exceptions for a function whose arms name it differently

`arms.c` is analyzed source only. `lcm.toml` has the rules `S_COMPLEXITY` of a function above 3 and
`COGNITIVE_COMPLEXITY` of a function above 2, and three exceptions in `arms.c`.

The first function (lines 1-13) is one function whose heads name it `first_name` (`#if FIRST`) or
`second_name`: `name` is null and `arm_names` is `["first_name", "second_name"]` (ADR-025 R3; the same
heads as `functions/heads.c`). Its body has three `if`s: `S_COMPLEXITY` 1 + 3 = 4 and
`COGNITIVE_COMPLEXITY` 3 (each `if` at nesting 0 adds 1, ADR-039), both above their maximum.
`plain` (lines 15-21) has the same body, so the same values, and is named: its `symbol` is `plain`.

| Violation | `symbol` | `arm_names` | Excused by |
|---|---|---|---|
| `S_COMPLEXITY` 4 of the arms function | null | `first_name`, `second_name` | `first_name` |
| `COGNITIVE_COMPLEXITY` 3 of the arms function | null | `first_name`, `second_name` | `second_name` |
| `S_COMPLEXITY` 4 of `plain` | `plain` | null | nothing: it fails (exit 30) |
| `COGNITIVE_COMPLEXITY` 3 of `plain` | `plain` | null | nothing |

The exception for `other_name` excuses nothing: warning `gate_exception_unused`.
With a build profile the same function has E values, excused by the same names.
