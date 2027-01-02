# legacy-c-metrics (`lcm`)

[日本語](README.ja.md)

`lcm` tells you **what a change really touches** in C code full of `#if` and macros.
It reads the code as written and as each build configuration compiles it, and keeps the two apart.

https://github.com/user-attachments/assets/7454f413-e657-4427-b6b2-9f71c74dcb15

The film (32 s, no sound) shows lwIP 2.2.0. An AI agent drew the screens from `lcm`'s output; they are not screens of `lcm` itself. **[Open the screens in the gallery](https://tya5.github.io/legacy-c-metrics/gallery/)** to see the names and numbers behind them.

![lwIP: 39 lines contain the name ip_data, 235 lines use it. 12 of the 19 files never contain the name.](docs/images/ip_data.svg)

lwIP keeps the packet it is processing in a global variable, `ip_data`. Most of the code reaches it through macros such as `ip_current_netif()`, so searching for the name misses 12 of the 19 files. `lcm impact` follows the macros:

```sh
lcm impact --db lcm.sqlite --variable src/core/ip.c:ip_data --format html > impact.html
```

It lists each line with the function, whether it reads or writes, and the macro that is written there. Add `--callers` to also get the functions between the top of the call graph and those uses. Lines the compiler did not see, such as those in an inactive `#if`, are listed separately, without a guess about what they do.

## What you can ask

| Question | Command | Guide (Japanese) |
|---|---|---|
| The code is old and hard to change. Where do I start? | `lcm report`, `lcm variables` | [First look](docs/guides/first-look.md) |
| There are too many global variables. Which can go, and how? | `lcm variables` | [Global variables](docs/guides/global-variables.md) |
| What is affected if I change this variable or function? | `lcm impact` | [Change impact](docs/guides/change-impact.md) |
| Which functions behave differently in each configuration? | `lcm report` | [Conditional code](docs/guides/conditional-code.md) |
| How do I stop changes that make the code worse, in CI? | `lcm gate` | [CI gate](docs/guides/ci-gate.md) |
| Can the new version read the data the old one stored? | `lcm layout` | [Stored data](docs/guides/stored-data.md) |
| What is the biggest technical debt? | `lcm report` | [Debt ranking](docs/guides/debt-ranking.md) |
| How do I show the results to others? | | [Presenting results](docs/guides/presenting-results.md), [gallery](https://tya5.github.io/legacy-c-metrics/gallery/) |

The guides and the other documents are in Japanese for now. The commands, their `--help` and their output are in English.

## Get started

1. Download the executable for your system and `SHA256SUMS` from [GitHub Releases](https://github.com/tya5/legacy-c-metrics/releases): Linux x86_64 (glibc 2.28 or later), macOS arm64 and x86_64 (11.0 or later), or Windows x86_64. Nothing else needs to be installed. On a Mac with Apple silicon:

   ```sh
   shasum -a 256 -c SHA256SUMS --ignore-missing
   mv lcm-*-macos-arm64 lcm
   chmod +x lcm
   ```

   The executables are not signed. If your system refuses to start them, see the [user guide](docs/user-guide.md).

2. Analyze your code and store the result:

   ```sh
   ./lcm analyze --compile-commands build/compile_commands.json --db lcm.sqlite --summary
   ```

   CMake writes `compile_commands.json` with `-DCMAKE_EXPORT_COMPILE_COMMANDS=ON`. For other build systems, see [preparing the input](docs/guides/build-inputs.md).

   - If you see `missing_header`, add the place of the standard headers. On macOS this is almost always needed: `--system-include "$(xcrun --show-sdk-path)/usr/include"`
   - `lcm` keeps a cache under your home directory to make the next run faster. Use `--cache-dir DIR` to move it or `--no-cache` to turn it off.

3. Pick a question from the table above.

`lcm` is a technical preview, and its output may change between versions. See the [release notes](https://github.com/tya5/legacy-c-metrics/releases) for changes, and the [Betaflight case study](docs/case-study-betaflight.md) for a real firmware, including the results that do not favor `lcm`.

## Use it with an AI agent

Give your agent [`SKILL.md`](.github/skills/legacy-c-metrics/SKILL.md). If it supports skills, put the whole `legacy-c-metrics` directory where it reads them (for Claude Code, `.claude/skills/` in your project). If not, tell it to read the file first.

Tell the agent what you want to decide and who will read the result, which configurations matter (where `compile_commands.json` is), and what code it can leave out. `lcm` does the counting. The agent asks, explains and draws. What counts as debt is for you to decide with it.

## How it counts

1. A deterministic parser and the Clang AST produce every value. The same input always gives the same value, and no AI is involved.
2. Values before expansion, from the preprocessor and after expansion are kept apart.
3. Each build configuration has its own values.
4. Macro uses and their expansions are linked by source position.
5. A value that could not be determined is never shown as 0. It is missing, with the reason.

`lcm catalog` prints the definition of every metric.

## More

- [Compared with other tools](docs/competitive-analysis.md), [license audit](docs/license-audit.md)
- For programs that read the output: [output, exit codes and JSON](docs/agent-integration.md), [JSON schemas](schemas), [CI examples](examples/ci)
- To build or change `lcm`: [AGENTS.md](AGENTS.md)

Please report problems in [GitHub Issues](https://github.com/tya5/legacy-c-metrics/issues), in English or Japanese. They are public, so leave out your company's code and names.

## License

[MIT License](LICENSE)
