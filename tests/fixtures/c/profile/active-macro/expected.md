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

## Typed main-only observation (#50)

`IfLoc` on sibling/ending callbacks refers to the `if` on line 2, never the
independent `if` on line 22. Skip starts are physical `#` offsets; the stop
is the keyword reported by Clang, not the raw range end. On LLVM 18.1.8:

| MODE | observed arms of the first group | skip start → stop |
|---|---|---|
| 1 | `if` selected; `elif` not evaluated and not selected; `else` unreported | line 8 → 20 |
| 2 | `if` not selected; `elif` selected; `else` not selected | lines 2 → 8 and 14 → 20 |
| 3 | `if` and `elif` not selected; `else` selected | line 2 → 14 |

`AUX=0` adds a skip from line 22 to line 24 regardless of MODE. An observed
`Else` callback alone does not distinguish selection from rejection. A stop
at the reported `else` keyword and a skip beginning at that arm's `#` are
opposite cases. Unreported directives are not added from a raw skip range.
The additional native controls cover a header and a nested excluded group,
a clean skip stopping at an unsupported `#elifdef` callback,
and an unterminated false arm (recorded evaluation and raw EOF skip but unknown
selection because no group boundary was observed), a
Sema error, and a failed target initialization. The typed output is a
callback prefix after a frontend error and is not a full inventory even
when the frontend finishes cleanly. The existing normal JSON is compared
unchanged against a separate control invocation, not reparsed for evidence.
