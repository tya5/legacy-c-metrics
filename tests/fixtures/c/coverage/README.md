# LCOV tracefiles (ADR-077)

Two runs of the `debug` build. The `release` build has no tracefile. `@ROOT@` in
`a.info` is replaced with the project's absolute path by the test.

## Inputs (`debug`, in path order)

| id | path | records on no line of an analyzed file |
|---|---|---|
| 0 | `cov/debug/a.info` | 1: `DA:99` of `main.c` (the file has 24 lines) |
| 1 | `cov/debug/sub/b.info` | 2: the `DA` and the `BRDA` of `gone.c` |

## Values in `debug` (covered/total)

A line or a branch ran if any record of either input says so. A branch with `U` is
not counted.

| entity | lines | branches | why |
|---|---|---|---|
| `used` (`main.c` 3-8) | 4/4 | 2/2 | line 7 ran only in b; each branch of line 4 in one of the runs; the `eU1` branch is excluded |
| `never` (10-12) | 0/2 | 0/2 | `-` is not taken |
| `untouched` (14-16) | missing_evidence | missing_evidence | no `DA` |
| `straight` (18-20) | 2/2 | not_applicable | no branch, in a file with `BRDA` |
| `excluded` (22-24) | 2/2 | not_applicable | every branch has `U` |
| `main.c` | 8/10 | 2/4 | of lines 3,4,5,7,10,11,18,19,22,23, only 10 and 11 did not run; line 23 has no counted branch |
| `twice` and `h.h` | 2/2 | 2/2 | |
| `plain` and `nobranch.c` | 3/4 | missing_evidence | no `BRDA` anywhere in the file |

Inputs of a value: the ones with a record it counts (`used` 0 and 1, `never` 0,
`plain` 1).

## `lcm report --group-by directory` (`debug`)

The root directory sums the files' values, not the functions': lines
(8+2+3)/(10+2+4) = 13/16, branches (2+2)/(4+2) = 4/6.
