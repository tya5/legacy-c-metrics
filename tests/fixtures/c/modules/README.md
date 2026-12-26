# ADR-040: `lcm report --group-by module`

Five files, analyzed source only from this directory
(`lcm analyze --root . src/hal/spi.c src/hal/uart.c src/boot/start.c src/misc/util.c
src/misc/zz.c`). `S_COMPLEXITY` is 1 plus one for each `if` (ADR-004); `S_TOTAL` of a
file is the sum of its functions. The values are derived by hand.

| File | Function: S | S_TOTAL |
|---|---|---|
| `src/hal/spi.c` | `spi_init` 2 (one `if`), `spi_xfer` 3 (two) | 5 |
| `src/hal/uart.c` | `uart_tx` 1 | 1 |
| `src/boot/start.c` | `start` 2 | 2 |
| `src/misc/util.c` | `util` 1 | 1 |
| `src/misc/zz.c` | `zz` 2 | 2 |

`lcm.toml` has the modules `hal` (`src/hal/**`) and `boot` (`src/boot/**`). The two
files of `src/misc/` are in no module: their values are in no module group, and the
warning `module_unassigned_files` names the count (2) and the first path in path order
(`src/misc/util.c`).

- `hal`: `S_COMPLEXITY` over [2, 3, 1]: sum 6, min 1, max 3, mean 2, and by
  nearest rank (n = 3) median rank 2 → 2, p90 rank 3 → 3, p95 rank 3 → 3; 3
  values. `S_TOTAL`: 5 + 1 = 6 over 2 files.
- `boot`: `S_COMPLEXITY` over [2]: every statistic 2; 1 value. `S_TOTAL` 2 over 1 file.
- Rows come in the order of the module ids (`boot`, `hal`); `group.path` is null.

`overlap.toml` puts `src/boot/start.c` in both `hal` and `boot`: `invalid_config`
(key `modules`), whatever the metric.

## `--format csv`

The module rows have `group_module` filled and `group_path` empty; the warning is
a line on stderr, not in the table.
