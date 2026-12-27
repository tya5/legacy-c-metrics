---
name: legacy-c-metrics
description: Measure legacy C code with the `lcm` command (complexity before and after preprocessing, preprocessor and macro metrics, include dependencies), store snapshots, compare them, gate them in CI, and explain the results without recomputing them.
---

# legacy-c-metrics (`lcm`)

`lcm` is a deterministic command line tool. You run it from a shell, read its JSON, and
explain it. You do not compute metric values yourself and you do not guess what a metric
means.

Every command is non-interactive. stdout holds one JSON document (the envelope) and
nothing else; logs and progress go to stderr. The envelope has `lcm_output_version`,
`command`, `status` (`complete`, `partial` or `error`), `result`, `diagnostics` and
`error`. On `status` `error`, `result` is null and `error` has `code`, `message` and
`details`. Exit codes: 0 success (`complete` or `partial`), 10 input, configuration or
usage error, 20 analysis error, 30 quality gate violation (including an incomplete result
with `--require-complete`), 31 fast/verified mismatch, 32 base snapshot mismatch, 40
storage or output error. Check `status` as well as the exit code.

The examples below use fixed names: `build/compile_commands.json` (the compilation
database of the project build), `lcm.sqlite` (the snapshot database) and `lcm.toml` (the
configuration). Run them from the project root. A trailing `# exit N` comment is the
expected exit code of that line when it is not 0.

## 1. What `lcm` measures

Metrics come in surfaces (the scope of a value). Never mix them up:

- **S**: the source as written, before preprocessing, with every conditional arm counted.
  It needs no build configuration.
- **P**: preprocessor directives (conditional branches, includes, defines).
- **E**: the code after preprocessing for one specific build profile. It needs a
  compilation database (`--compile-commands`).
- **D**: the difference between the two (expanded minus written), per function and build
  profile.
- **M**: macro definitions and their expansions.
- **I**: include and symbol dependencies.

Every value has an `availability`: `available`, `not_available`, `unknown` or
`not_applicable`. A value that is not `available` has no number (the value is null) and
an `unavailable_reason` that says why. A build profile is one compilation database,
named by `NAME=PATH` or by the name of its parent directory.

## 2. Analyze

Source-only analysis needs no build. It gives the S and P values:

```sh
lcm analyze --db lcm.sqlite src/parser.c src/util.c
```

With a compilation database it also gives the E, D and M values, once per build profile
(`--compile-commands` can be repeated, one per profile). When no file is named, the files
to analyze are the files of the database:

```sh
lcm analyze --db lcm.sqlite --compile-commands build/compile_commands.json
```

`--db` appends a snapshot to the SQLite file (creating it) and `result.snapshot_id` in
the envelope is its integer ID; later commands take that ID. Without `--db` nothing is
stored and `snapshot_id` is null.

`--require-complete` refuses an analysis in which any value is `not_available` or
`unknown`: nothing is stored or printed as a result, the envelope is an error
(`incomplete_result`, with the counts and the files) and the exit code is 30:

```sh
lcm analyze --db lcm.sqlite --compile-commands build/compile_commands.json --require-complete
```

Without it, a result with such values is `partial` and still exits 0.

## 3. Read

The catalog is the definition of every metric (ID, scope, unit, entity kinds, whether a
build profile is required, formula version, whether it is implemented):

```sh
lcm catalog
```

`lcm report` aggregates a stored snapshot (it does not analyze again). `--group-by` is one
of `function`, `macro`, `record`, `file`, `directory`, `module`, `repository` or
`translation-unit` (one group per translation unit and build profile: the E and D values
of the functions it compiled, a header's function as that unit sees it; only with a
snapshot analyzed with `--compile-commands`); `--metric` names the metric IDs:

```sh
lcm report --db lcm.sqlite --snapshot 2 --group-by file --metric S_COMPLEXITY,S_TOTAL
```

`--format csv` prints only the table, with the same columns and rows as the JSON, for a
spreadsheet; `--format html` prints one self-contained HTML page:

```sh
lcm report --db lcm.sqlite --snapshot 2 --group-by directory --metric S_COMPLEXITY --format csv
```

Macro definitions are a group of their own (`--group-by macro`); the values of a macro
exist for each build profile, so use a snapshot analyzed with `--compile-commands`:

```sh
lcm report --db lcm.sqlite --snapshot 2 --group-by macro --metric M_CONTINUATION_CONTRIBUTION,M_CONTROL_CONTRIBUTION,M_STATEMENT_CONTRIBUTION,M_SIDE_EFFECT_COUNT,M_MULTIPLE_EVALUATION_COUNT,M_EXPANSION_DEPTH
```

`lcm compare` lists the values that changed, and the entities added or removed, between
two snapshots of the same database:

```sh
lcm compare --db lcm.sqlite --base 1 --head 2
```

## 4. Gate

`lcm gate` checks a stored snapshot against the `[[gate.rules]]` (and the dated
`[[gate.exceptions]]`) of `lcm.toml`. It exits 30 when a violation counts as failing:

```sh
lcm gate --db lcm.sqlite --config lcm.toml --snapshot 2 # exit 30
```

With `--base`, only the violations that are new or worse than in the base snapshot fail;
a violation that the base already had is reported as existing and does not fail:

```sh
lcm gate --db lcm.sqlite --config lcm.toml --snapshot 3 --base 2
```

`--format sarif` prints a SARIF log for code scanning. A complete pull request flow
(analyze the base and the head into one database, gate the head against the base) is in
`examples/ci/`; the script is `examples/ci/lcm-pr-gate.sh`.

## 5. Rules for reading results

- Never treat `not_available`, `unknown` or null as 0.
- Never call a `partial` result complete. Report how many values are unavailable, and
  why (`unavailable_reason`).
- Values belong to one build profile each. Never add them across profiles; `lcm report`
  does the aggregation.
- Read the meaning of a metric from the catalog definition (`lcm catalog`). Do not guess.
- Never recompute a value yourself. The AI only summarizes, explains and proposes
  thresholds.

## 6. Rules for reading advice

- A large D (the expanded code is more complex than the code as written) is not bad in
  itself. A good abstraction in a macro makes the code easier to read before expansion.
- Advice about macro use has two steps. First narrow down the candidates by structure:
  `M_CONTINUATION_CONTRIBUTION` of 1 or more (the macro moves the control of the caller
  out, or acts on a loop or `switch` of the caller); a large `M_CONTROL_CONTRIBUTION` or
  `M_STATEMENT_CONTRIBUTION` together with many functions that use the macro;
  `M_SIDE_EFFECT_COUNT` or `M_MULTIPLE_EVALUATION_COUNT` of 1 or more; a deep
  `M_EXPANSION_DEPTH`. Then, for each candidate, read the name, the parameters, the body
  of the definition and the places that use it, and judge whether the intent is clear
  from the name (a name such as `CHECK_` or `RETURN_IF_` shows that control moves) and
  whether it is a sound way to share error handling. Never decide good or bad from the
  values alone.
- Write advice as three separate parts: the candidate, the evidence (the metric values,
  where the definition is, examples of the functions that use it) and the judgment (the
  result of reading the name and the intent), and show that the judgment is the agent's.
