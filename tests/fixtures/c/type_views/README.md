# ADR-062: the records of a file that is a unit and is read by another unit

The directory is the `--root`; one profile `p` of `inc.c` and `user.c` (in this order). Values are
derived by hand, not taken from a run.

`inc.c` is a unit and is also read by `user.c`, which defines `FROM_USER` first, so `user.c` sees
`holder`'s member `p` as a pointer to `other`, where `inc.c`'s own unit sees a pointer to
`target`. The file's own unit decides (ADR-024):

| Record | `TYPE_FAN_OUT` | `TYPE_FAN_IN` |
|---|---|---|
| `target` | 0 | 1 (`holder`) |
| `other` | 0 | 0 |
| `holder` | 1 (`target`, by `p` and `q`) | 0 |

If the read view decided, `holder` would have 2 targets and `other` 1 reference. No member is
resolved to different entities by the deciding units, so the graph is complete, and
`TYPE_CYCLE_COUNT` is 0 for `inc.c` and `user.c`.
