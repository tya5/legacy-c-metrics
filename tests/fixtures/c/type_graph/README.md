# ADR-062: type dependency graph

`project/` is the `--root`; `outside/` is outside it. Every unit is `clang -c -I../outside
<file>`. Two profiles: `p` builds `main.c`, `a.c`, `b.c`; `q` builds `main.c` and `a.c`.
Every value below is derived by hand from ADR-062 and its supplement, not taken from a run.

## Edges

An edge goes from a record to the definition a member's canonical type reaches through
arrays and pointers (a function type ends it), when that definition is a record entity.

| Record | Members → targets | Why |
|---|---|---|
| `node` | `next` → `node` | self-referencing list: an edge to itself |
| `left` | `peer` → `right` | mutual pointers |
| `right` | `peer` → `left`, `self[2]` → `right` | an array of pointers is looked through |
| `point` | none | |
| `rect` | both members → `point` | by value; one distinct target |
| `circle` | `center`, `outline[4]` → `point` | through the typedef `point_t` (canonical type) |
| `owner` | none | `struct handle` has no definition in the unit (opaque) |
| `wrap` | none | `struct vendor_box` is defined outside the root |
| `ops` | none | function pointer members: the parameter and return types are no edges |
| `outer` | `named` → anonymous struct (line 50), the anonymous member → anonymous struct (line 53) | the anonymous nested member is an implicit field; `struct tagged` has no declarator, so no field and no edge (on Windows see below) |
| `holder` | none | `struct pair` is defined in `DECLARE_PAIR`'s replacement list: no record entity |
| `detail` (`a.c`) | none | |
| `list` (`a.c`) | `head` → `item` | |
| `item` (`shared.h`) | unit `a.c`: `detail` → `detail` (`a.c`, defined before the include), `next` → `item`; unit `b.c`: `next` → `item` only (`detail` opaque) | the units see different targets |
| `queue` (`b.c`, `p` only) | `first` → `item` | |

## Values

`TYPE_FAN_OUT`: distinct targets (itself included). `TYPE_FAN_IN`: distinct other records
with an edge to it. `TYPE_CYCLE_COUNT`: strongly connected components of two or more
records holding a record of the file, plus the file's records with a self edge that are
in no such component.

- `p`: `item` is read by `a.c` and `b.c`, whose targets differ, so its `TYPE_FAN_OUT` is
  `translation_unit_dependent`; an edge may be missing, so every `TYPE_FAN_IN` and
  `TYPE_CYCLE_COUNT` of `p` is `incomplete_dependency_graph`. The other `TYPE_FAN_OUT`
  values are as in `q`; `queue` 1.
- `q` (`b.c` not built): `item` is read by `a.c` only: `TYPE_FAN_OUT` 2.

| Record | `TYPE_FAN_OUT` (`q`) | `TYPE_FAN_IN` (`q`) |
|---|---|---|
| `node` | 1 | 0 (its own edge is not counted) |
| `left` | 1 | 1 (`right`) |
| `right` | 2 | 1 (`left`) |
| `point` | 0 | 2 (`rect`, `circle`; not `ops`) |
| `rect`, `circle` | 1 | 0 |
| `owner`, `wrap`, `ops`, `holder`, `tagged` | 0 | 0 |
| `outer` | 2 | 0 |
| anonymous (lines 50, 53) | 0 | 1 (`outer`) |
| `detail` | 0 | 1 (`item`) |
| `list` | 1 | 0 |
| `item` | 2 | 1 (`list`) |
| `queue` | `missing_build_profile` | `missing_build_profile` |

`TYPE_CYCLE_COUNT` in `q`: `main.c` 2 (the component {`left`, `right`}; `node`'s self edge;
`right`'s self edge is inside the component, so not counted again), `a.c` 0, `shared.h` 1
(`item`'s self edge), `b.c` `missing_build_profile` (`RECORD_TYPE_COUNT` in E).

On Windows, Clang's Microsoft extensions (on by default for the Windows target) make
`struct tagged { … };` without a declarator an anonymous member of `outer`: a field, so
`outer` → `tagged` is an edge. There `outer` has `TYPE_FAN_OUT` 3 and `tagged`
`TYPE_FAN_IN` 1 in `q`; every other value is the same.

## `lcm report`

`TYPE_CYCLE_COUNT` `--group-by file` gives each file's value as its `sum`; a
`missing_build_profile` value gives a `not_applicable` row (ADR-021's set rule).
`--group-by directory`, and `TYPE_FAN_OUT`/`TYPE_FAN_IN` in any group (`file`, `record`),
are `unsupported_aggregation`.
