# Clang's identity macros in a GCC command (ADR-111)

Test: `crates/lcm-cli/tests/clang_identity.rs`. Every profile compiles
`which.c`; the values are hand-derived.

Each function has a Clang arm with an `if` (E_COMPLEXITY 2: base, `if`) and a
GCC arm without one (E_COMPLEXITY 1). `which` chooses by `defined(__clang__)`,
`major` by `#ifdef __clang_major__`. A bare `gcc` names its target, because
without one the host's target decides (ADR-111 supplement).

| profile | command | `which` | `major` | why |
|---|---|---|---|---|
| `gcc` | `arm-none-eabi-gcc` | 1 | 1 | a GCC command: the `__clang` macros are undefined |
| `linux_gcc` | `gcc --target=x86_64-linux-gnu` | 1 | 1 | a GCC command without a target prefix |
| `apple_gcc` | `/usr/bin/gcc -target arm64-apple-macosx14.0` | 2 | 2 | a bare `gcc` for an Apple OS is Apple's Clang |
| `apple_gcc_14` | `gcc-14 -target arm64-apple-macosx14.0` | 1 | 1 | with a version it is GCC (Homebrew) |
| `clang` | `arm-none-eabi-clang` | 2 | 2 | a Clang command is read as it is |
| `gcc_defined` | `arm-none-eabi-gcc -D__clang__` | 2 | 1 | the command's own `-D` wins; it defines `__clang__` only |
