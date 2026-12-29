# The enum size of a bare-metal ARM GCC command (ADR-084)

Test: `crates/lcm-cli/tests/short_enums.rs`. Every profile compiles `handler.c`
and `use.c`; the values are hand-derived.

`state_e` has the values 0 and 1.

| | one-byte enum (GCC's AAPCS default) | int enum (Clang's default) |
|---|---|---|
| `struct slot` (`use.c`) size/alignment, member@offset:bits | `2/1 state@0:8 tag@8:8` | `8/4 state@0:32 tag@32:8` |
| `init` E_COMPLEXITY (`handler.c`) | 1 | `frontend_error`: the pointer types differ |
| `twice` E_COMPLEXITY (`h.h`, ADR-024) | 2 (base, `if`) | `frontend_error`: one unit that reads it failed |
