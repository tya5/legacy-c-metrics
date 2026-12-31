# Skill fixture

The project that `tests/ci/check-skill.py` runs the examples of
`.github/skills/legacy-c-metrics/SKILL.md` in (ADR-050, FR-037). The examples use the
fixed names `build/compile_commands.json`, `lcm.sqlite` and `lcm.toml`; the checker
copies this directory to a temporary one, so `lcm.sqlite` never appears here.

- `src/parser.c`: `classify` is `S_COMPLEXITY` 1 + 3 `if` + 1 `if` in the `#ifdef LEGACY`
  arm = 5, above the rule of `lcm.toml` (max 3), so `lcm gate` fails (exit 30) for
  `classify`; `CHECK_POSITIVE` (`src/util.h`) is a macro that moves control out of its caller
  and is the one macro candidate of the advice rules.
- `src/util.c`: `clamp` is `S_COMPLEXITY` 3, within the rule.
- `src/util.h`: `settings_t` is the stored type of `[persistent]` in `lcm.toml`. Its layout does
  not change between the snapshots, so `lcm layout --config` passes.
- `out/su`, `out/coverage`, `out/cppcheck`: the stack usage, the LCOV tracefile and
  the SARIF log of the examples that pass inputs.
- `build/compile_commands.json`, `build/firmware.elf`: written by the checker, because a
  compilation database spells the absolute directory of the host and the ELF file is
  binary (neither is committed).
