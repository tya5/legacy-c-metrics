# Active condition and macro evidence (#49)

FR-004 and ADR-002: a control point's spelling origin is independent of its
conditional activation. These are observations of a single explicit profile,
not a full list of active arms or a publication-eligibility check.

| `MODE` | `AUX` | line 2 `if` | line 8 `elif` | line 22 `if` | observed `choice` starts |
|---|---|---|---|---|---|
| 1 | 0 | true | not evaluated | false | 3 |
| 1 | 1 | true | not evaluated | true | 3 |
| 2 | 0 | false | true | false | 9 |
| 3 | 1 | false | false | true | 15 |

Each `choice` has a literal `if` (source spelling) and a `WRAP → INNER`
replacement `if`; both observed points are in the selected conditional group.
The `independent` function's literal `if` is conditional when present, while
its `WRAP → INNER` point is always outside the group. In both functions the
replacement `if` is spelled at `branch.h:1:18`; the immediate caller is
spelled at `branch.h:2:17` and the outer invocation at column 3 of the use in
`main.c`. The observed origin counts include the directly written function
base point (ADR-002). With `AUX=1`, both definitions have the same origin
counts `(2 source, 1 replacement, 0 generated, 0 unresolved)`. The test follows
each physical source row's existing reference and checks its destination using
the display name of the definition independently located by physical evidence
in that session. Swapping the two references must fail this check in both
`AUX=1` trials, even though the counts and distinct references still agree.

Unexpanded `LCM-BC-v1`: the four physical functions each have base 1 plus one
literal `if`, so S=2. `LCM-PC-v1`: base 1 + two `#if` + one `#elif` = 4,
maximum depth 1. The three physical `choice` rows start at lines 3, 9 and 15
and take their paths from lines 2, 8 and 14; `independent` has no enclosing
conditional path. This native golden checks the physical identity inputs,
not the Rust snapshot ID serializer. An unpaired row is not assigned D=0 or
interpreted as proof that its exact arm was inactive.
