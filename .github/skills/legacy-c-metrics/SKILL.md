---
name: legacy-c-metrics
description: Measure legacy C code with the `lcm` command (complexity before and after preprocessing, preprocessor and macro metrics, include dependencies, stack, coverage, ELF sizes, interrupts, rule findings), store snapshots, compare them (also the layouts of stored data types), gate them in CI, and explain the results without recomputing them.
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
lcm analyze --db lcm.sqlite --compile-commands build/compile_commands.json --summary
```

`--summary` (with `--db` only) prints counts instead of every value: the numbers of files
and values, the unavailable values per profile and reason, and the numbers of
diagnostics. `missing_headers` names each header that was not found, with the number of
translation units it stopped, and `incomplete` says by reason what made `status`
`partial`. `incomplete_translation_units` gives per profile the number of translation
units that are not complete and the first of them; the `files` of an unavailable reason
is not the number of failed units. Each entry of `diagnostics` has the `first` diagnostic of its kind, with its
`path` and `message`. Use it when your shell cuts long output, and read the values from the
database with `lcm report`. The stored snapshot, `status` and the exit code are the same
without it.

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

## 3. What to pass

`lcm` only reads inputs that already exist: it does not look for them, run the build or
run the tests. `inputs` of a metric in `lcm catalog` names what to pass: without a
`required` input no value of the metric is available, and an `optional` input changes or
adds values. The names are `compile_commands`, `stack_usage`, `coverage`, `artifacts`,
`modules` (`[[modules]]`) and the `[embedded]` keys `isr_names`, `heap_apis`,
`blocking_apis`, `register_types` and `register_variables` (`lcm.toml`).

| You want to know | Inputs | How to make them | Command |
|---|---|---|---|
| Stack of each function and of its deepest call path | `compile_commands`, `stack_usage` | Compile with `-fstack-usage` (GCC or Clang); a `.su` file is written beside each object file | `lcm analyze --stack-usage NAME=DIR`, then `lcm report --metric STACK_ALLOCATION_ESTIMATE,STACK_PATH_ESTIMATE` |
| Line and branch coverage | `compile_commands`, `coverage` | LCOV tracefiles (`*.info`), see below | `lcm analyze --coverage NAME=DIR`, then `lcm report --metric COVERAGE_LINES,COVERAGE_BRANCHES` |
| Size of the linked image | `compile_commands`, `artifacts` | Link the build; pass the ELF file that is written to the device, not a `.bin` or `.hex` | `lcm analyze --artifact NAME=FILE`; the values are in `result.artifacts` |
| Interrupt handlers and their depth | `compile_commands`, optional `isr_names` | Handler attributes of the target are found by themselves; name the others in `[embedded] isr_names` | `lcm report --metric ISR_COUNT,ISR_COMPLEXITY,REALTIME_PATH_DEPTH` |
| Findings of the rules (banned calls, Clang warnings) | `compile_commands`, `[rules]` | `banned_apis` and `fail_on` in `lcm.toml` | `lcm analyze`, then `lcm findings` |
| Findings of other tools | `compile_commands`, SARIF logs | A SARIF 2.1.0 log with `tool.driver.version`; GCC 13 or later writes one with `-fdiagnostics-format=sarif-file` | `lcm analyze --sarif NAME=STANDARD=DIR`, then `lcm findings` |
| Whether a new version still reads the data an old one stored (flash, EEPROM, files) | `compile_commands` of both versions, with the same profile NAME | Analyze the version in the products and the new one into one database | `lcm layout --base ID --head ID --type NAME` |
| Dependencies between modules | `compile_commands`, `modules` | One `[[modules]]` table per module in `lcm.toml` | `lcm report --group-by module --config lcm.toml` |

When `ISR_COUNT` or `ISR_COMPLEXITY` is `unknown` with `unsupported_language_extension`, read
the `message` of the `ignored_attribute` warnings: each names an attribute and where it is.

The compilation database (`compile_commands.json`) comes from the build:
`cmake -DCMAKE_EXPORT_COMPILE_COMMANDS=ON`, or `bear -- make`. NAME is the name of the
build profile: of `--compile-commands NAME=PATH`, or else the directory of the database
(`build` here). `lcm.toml` can name the same inputs per profile in `[[profiles]]`.

Coverage tracefiles, after running the tests on the build of the profile:

- GCC: build with `--coverage`, run the tests, then
  `lcov --capture --directory build --rc branch_coverage=1 --output-file out/coverage/tests.info`
  (lcov 1.x spells it `--rc lcov_branch_coverage=1`).
- Clang: build with `-fprofile-instr-generate -fcoverage-mapping`, run the tests with
  `LLVM_PROFILE_FILE=tests.profraw`, then `llvm-profdata merge -sparse tests.profraw -o tests.profdata`
  and `llvm-cov export -format=lcov ./tests -instr-profile=tests.profdata > out/coverage/tests.info`.

```sh
lcm analyze --db evidence.sqlite --compile-commands build/compile_commands.json --stack-usage build=out/su --coverage build=out/coverage --artifact build=build/firmware.elf --sarif build=cppcheck=out/cppcheck
lcm report --db evidence.sqlite --snapshot 1 --group-by function --metric STACK_ALLOCATION_ESTIMATE,STACK_PATH_ESTIMATE
lcm report --db evidence.sqlite --snapshot 1 --group-by file --metric COVERAGE_LINES,COVERAGE_BRANCHES,ISR_COUNT
lcm report --db evidence.sqlite --snapshot 1 --group-by module --config lcm.toml --metric CIRCULAR_DEPENDENCY_COUNT
```

When a value is not available, `unavailable_reason` tells what to pass next:

| `unavailable_reason` | Pass next |
|---|---|
| `missing_build_profile` | A compilation database that has an entry for the file (`--compile-commands`) |
| `missing_header` | The include path in the compile command, or `--system-include NAME=DIR` for system headers |
| `unsupported_compiler_flag`, `frontend_error` | Read `diagnostics`; correct the compile command or the code, then analyze again |
| `incomplete_translation_unit` | Nothing for this file: another translation unit is not complete (`incomplete_translation_units` of `--summary`). Fix that unit and analyze again |
| `internal_error` | Nothing: it is a defect of `lcm`, and no further input helps. Report the `message` of its entry in `diagnostics` at <https://github.com/tya5/legacy-c-metrics/issues>. The issues are public: first remove private names (paths, files, functions, code) from the message |
| `missing_evidence` | The evidence of the metric: `--stack-usage` for stack, `--coverage` for coverage (for branches, a tracefile with `BRDA` lines) |
| `missing_api_list` | `[embedded] blocking_apis` in `lcm.toml` (an empty array counts 0) |
| `external_call_path` | The sources of the called library with their `.su` files; without them there is nothing to pass |
| `incomplete_call_graph`, `incomplete_symbol_references`, `incomplete_dependency_graph`, `incomplete_stack_evidence` | Resolve the reason of the translation unit or callee that is unavailable |
| `not_applicable` | Nothing: the value does not exist for this entity |

A diagnostic with the code `source_path_invalid` in an analysis that succeeded is an
entry of a compilation database whose file cannot be analyzed: `path` is its `file`,
and `message` starts with the reason (`missing`, `not_a_file`, `outside_root`,
`not_utf8` or `io`). The other entries are analyzed and `status` is `partial`; the
values that need every translation unit of the profile are unavailable, and
`lcm impact` lists the entry in `limits` as an `incomplete_translation_unit`. Generate the
database again, widen `--root`, or add the file to `exclude` if it is out of scope.

When a unit of a profile may not have recorded every file it read (a missing header, a
preprocessor error, a unit that could not start), the macro values and
`M_UNUSED_COUNT` of the headers are unavailable in that profile, as are `FAN_IN` of
their `static` functions and the values of their `static` variables: do not remove
anything from a header as unused until that unit is analyzed.

For the other reasons (for example `recursive_call_path`, `indirect_call_path`,
`ambiguous_call_target`, `ambiguous_definition`, `unbounded_dynamic_stack`,
`translation_unit_dependent` or `inclusion_dependent`) no further input helps: the code decides them. Report them.

## 4. Read

The catalog is the definition of every metric (ID, scope, unit, entity kinds, inputs,
formula version, whether it is implemented):

```sh
lcm catalog
```

`lcm report` aggregates a stored snapshot (it does not analyze again). `--group-by` is one
of `function`, `macro`, `record`, `variable`, `file`, `directory`, `module`, `repository` or
`translation-unit` (one group per translation unit and build profile: the E and D values
of the functions it compiled, a header's function as that unit sees it; only with a
snapshot analyzed with `--compile-commands`); `--metric` names the metric IDs:

```sh
lcm report --db lcm.sqlite --snapshot 2 --group-by file --metric S_COMPLEXITY,S_TOTAL
```

`--format csv` prints only the table for a spreadsheet: one row for a group and a build
profile, the columns of each metric side by side (`<METRIC_ID>_availability`, `_sum`, ...; a
metric of two scopes such as `COGNITIVE_COMPLEXITY` has them per scope:
`COGNITIVE_COMPLEXITY_S_sum`, `COGNITIVE_COMPLEXITY_E_sum`). The JSON has one row per group,
metric, scope and profile. `--format html` prints the same table as one self-contained HTML
page:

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

`lcm impact` lists what a change of one function or one file-scope variable may reach: the
functions that call the function, and the other functions that read the variables it
writes, each with the variable that connects them. Through variables it goes one step; run it
again on a function of the result for the next one. `--callers` also follows the callers of
the function (with `--variable`, of every function in the rows) to the top, per build profile,
in `result.callers` (`step`, the direct `callers`, `uncompiled_files`). An empty `callers` is
not proof of an entry point: read `limits` (a call through a pointer, an ambiguous name,
an incomplete translation unit) and `uncompiled_files`. Not with `--format csv`:

```sh
lcm impact --db lcm.sqlite --snapshot 2 --function clamp --callers
```

`--variable NAME` lists the functions that use a variable and how. Write `FILE:NAME` when
several files define the name (`ambiguous_entity` lists the candidates). `uses` of a row are
the places in that function: `path`, `line`, `usage` and `macro`, the macro to look for on
that line when the variable's name is not written there (null: the name is). Name these lines
when you report, so that the user can open them. Always report
`result.limits` with the rows: it says why the list may miss something (an address taken,
a unit analyzed only in part, a call through a pointer). Where the `counts` of a profile
have `incomplete_translation_units` other than 0, its numbers are what was found: do not
read 0 functions as "nothing uses it".

`result.uncompiled` lists where the name, or a macro whose replacement list leads to it, is
written and no profile compiles it (`path`, `line`, the function, and `macro`, the macro to
look for on that line; null: the name itself is there): a disabled `#if` arm, an argument that an empty macro drops (an
assert that is off), a file outside the databases. The compiler never saw these, so each is
a matching name, not a proven use: open every one and read it, report them apart from
`rows`, and add a profile that compiles the ones that matter. Files that were not analyzed
are not searched. Before you answer what a change may reach, give `lcm analyze` every C
file, not only those of the databases: write the list with `git ls-files '*.c' >
sources.txt` and add `--source-list sources.txt` to the command with `--compile-commands`.
Assembly and linker scripts are never read: search them with
`git grep -n -w NAME -- '*.s' '*.S' '*.ld'`.

To review a change (a pull request, a branch), analyze the code before and after it into the
same database and give the earlier snapshot as `--base`. There is no input for a diff file:

```sh
lcm impact --db lcm.sqlite --snapshot 3 --base 2
```

`result.changes` lists the functions and variables that changed (`how`: `added`, `removed`,
`written`, `compiled`; a renamed function, or one whose parameters or return type changed, is
`removed` and `added`); moved lines, comments and whitespace are not changes. `compiled`
without `written` comes from a macro, a compiler option or an enclosing `#if`: point it out,
the diff of the function does not show it. An empty `build_profile_ids` means that no given
profile compiles what changed. `rows` has the impact of each (`changed`); `sides` of only
`base` is a connection that the change removed, such as a write that a reader relied on.
Always report `result.unfollowed` too: changed text outside functions and variables (struct,
enum and macro definitions, typedefs, declarations) for which no impact was looked up. It
does not mean "no impact": search for the users of a changed struct yourself. `limits` and
`uncompiled` have the `side` they are about. The exit code is 0 whatever the impact; to fail
a build use `lcm gate`.

`lcm variables` sorts every file-scope variable by the work it takes to have fewer of
them. Start here when a project has too many global variables to look at one by one:

```sh
lcm variables --db lcm.sqlite --snapshot 2
lcm variables --db lcm.sqlite --snapshot 3 --base 2 --kind single_function --format csv
```

Each variable has one `kind`, the first that applies:

| `kind` | Work |
|---|---|
| `constant` | None: it cannot change |
| `multiple_writer_files` | Decide which file owns it |
| `undetermined` | Remove the `reasons` and analyze again, or check by hand |
| `unreferenced` | Candidate to remove |
| `never_written` | Candidate for `const` |
| `never_read` | Candidate to remove with its writes |
| `single_function` | Candidate to move into the function |
| `file_private` | None: already `static` |
| `single_file` | Candidate to move to that file as `static` |
| `single_writer_file` | Candidate to read through a function of the writer |
| `writer_unknown` | Find who writes it: its address is taken, or it is `volatile` and no code writes it |

- Report the `counts` first, then the `groups` (variables used by the same files, to change
  together), then single variables. A group has its variables in `members` (`path`,
  `symbol`, `kind`): go from the first group to those names, and look one up with
  `lcm impact --variable PATH:NAME`. `constant` and `file_private` variables need no change
  and are in no group (`group` is null). `lcm` gives no score. When the user wants an order,
  agree on the criteria first and let a script apply them to the CSV (section 9).
- `never_read` and `unreferenced` mean that no analyzed code reads or uses it. A library may
  export the variable for its users: when `declared_files` has a header, find out whether it
  is a public one before proposing the removal (`lcm` does not know which headers are).
- `declared_files` lists the files with an `extern` declaration of the variable, headers and
  `.c` files. Remove those declarations when making it `static`. Null is not "none": another
  file has a declaration, and which of the variables of that name it means is not known.
  Search for the name. In CSV and HTML null is a blank and "none" is `[]`.
- A kind is a candidate, never proof that the change is safe: uses from assembly, linker
  scripts and build profiles that were not analyzed do not count. Say so, and check the
  variable with `lcm impact --variable` and in the code before changing it.
  `uncompiled_files` names the files where the variable's name, or a macro that leads to it,
  is written and no profile compiles it (as `uncompiled` of `lcm impact`): when it is not
  empty, read those places first, also for `unreferenced` and `never_read`.
- `macro` names the macro that makes the variable's name (null: none does). Such a variable
  cannot be made `static`, moved or removed by itself, whatever its `kind`: the place to
  change is the macro and its uses.
- `isr_shared` true means that uses from an interrupt handler's side and from other
  functions were found; a function counted as another one may still run only in an
  interrupt, through a call that is not seen. Null means it cannot be told;
  `isr_limits` says why, once per build profile, not on each row:
  `no_interrupt_handler` (look at the other items of that profile first: with
  `undecided_handler` or `incomplete_translation_unit` the handler may be there, undecided
  or unread; without them, pass `[embedded] isr_names` to `lcm analyze`), `indirect_call`
  or `ambiguous_call` (the named function of the interrupt side calls something that is
  not known), `undecided_handler` (a function of the file may be a handler) and
  `incomplete_translation_unit` (fix that unit and analyze again). While a profile has
  such a limit, do not tell the user that a variable is not shared.
- `external_names` counts the names whose definition was not found in some profile; those
  uses are in no row.
- With `--base ID`, `status` is `new`, `changed` (with `base_kind`) or `existing`, and
  `removed` lists the variables that are gone.

`lcm layout` compares the memory layout of `struct` and `union` types between two snapshots:
use it when firmware writes a structure as it is to flash, EEPROM or a file, and the next
version has to read it. `--type` names a tag or a `typedef`; without it every named type is
compared and the unchanged ones are only counted in `same`:

```sh
lcm layout --db lcm.sqlite --base 2 --head 3
lcm layout --db lcm.sqlite --base 2 --head 3 --type settings_t --format csv
```

- `--base` is the version that is in the products (a release), not the last commit: against
  the last commit, a change is seen once and never again.
- Ask the user which types are stored. `lcm` does not know, and neither do you: code that
  writes a structure is a hint to ask about, not the answer.
- `status` is `same`, `renamed`, `extended` (all of the old data is where it was, and
  something was added or the type grew), `changed`, `added`, `removed` or `undecided` (see
  `reason`). `differences` has the member paths with both sides. Never call a type
  compatible: `same` does not see a changed unit or meaning, and what an old version left in
  the place of a member added to an `extended` type is not known.
- Only the build profiles of both snapshots are compared. The warning
  `build_profile_not_compared` names the others: analyze again with the same
  `--compile-commands NAME=PATH` names, and do not report their types as removed.
- The layout is the one Clang computes from the product's own compile commands. Pass them
  unchanged: for a bare-metal ARM GCC command `lcm` already sizes enums as GCC does, so do
  not add `-fshort-enums` or rewrite the commands for Clang.
- Not seen: an array count fixed outside the type (a registration macro), and the product's
  own data version number. When a type is `changed`, tell the user to check that number.
- One member added in the middle makes every later member `moved`; the first `added` or
  `resized` difference is the cause.
- To stop CI, write the types in `[persistent]` of `lcm.toml` and pass `--config`: an
  `extended`, `changed`, `removed` or `undecided` type without a dated
  `[[persistent.exceptions]]` entry exits 30. The reason of an exception is the user's.

```sh
lcm layout --db lcm.sqlite --base 2 --head 3 --config lcm.toml
```

## 5. Gate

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

## 6. Findings

`lcm findings` lists what the rules found in a stored snapshot (it does not analyze
again): the banned calls of `[rules] banned_apis`, the Clang warnings for uninitialized
variables, format strings, NULL and array bounds, and the imported SARIF results. It
takes the last snapshot, or `--snapshot ID`. With `--config`, a finding of a rule in
`fail_on` that is not suppressed makes it exit 30:

```sh
lcm findings --db evidence.sqlite
lcm findings --db evidence.sqlite --config lcm.toml # exit 30
lcm findings --db evidence.sqlite --format sarif
```

`counts` counts the findings per profile, standard, rule and severity. `unexamined`
counts the files that were not checked: do not report them as having no findings. With
`--base ID` each finding is `new` or `existing`, and only new ones fail.

## 7. Rules for reading results

- Never treat `not_available`, `unknown` or null as 0.
- Never call a `partial` result complete. Report how many values are unavailable, and
  why (`unavailable_reason`).
- Values belong to one build profile each. Never add them across profiles; `lcm report`
  does the aggregation.
- Read the meaning of a metric from the catalog definition (`lcm catalog`). Do not guess.
- Never recompute a value yourself. The AI only summarizes, explains and proposes
  thresholds.

## 8. Rules for reading advice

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

## 9. Ranking technical debt

`lcm` has no debt score and no weights: what counts as debt depends on the project. Agree on
criteria with the user, then let a script rank. Do not sort by eye.

When the user asks you to "analyze" without a goal, or cannot say what hurts, do not hand
over a ranking. Give a first look, one kind of debt at a time, and let the user choose
(`docs/guides/first-look.md` is the same for people):

- First what could not be seen: `status`, `incomplete` and `missing_headers` of
  `lcm analyze --summary`. Fix what can be fixed before reading the rest.
- Then each kind in plain words, with what it costs the team, its values and the first few
  examples (file, line, name) that you opened and read:

| Kind | What it costs | Values |
|---|---|---|
| Long, tangled functions | Misread, hard to test, break when changed | `COGNITIVE_COMPLEXITY`, `NESTING_DEPTH`, `FUNCTION_LOC` |
| Logic hidden in macros | The code that runs is not the code that is written | `D_COMPLEXITY`; macros: `M_CONTINUATION_CONTRIBUTION`, `M_SIDE_EFFECT_COUNT` |
| Code that differs per configuration | Every `#if` combination is other code to test | `P_COMPLEXITY`, `PP_DEPTH` (files) |
| Global variables | Who changes a value cannot be followed | `counts` of `lcm variables` |
| Files tangled together | One header reaches many files; cycles cannot be split | `INCLUDE_FAN_IN`, `CIRCULAR_INCLUDE_COUNT` (files) |

```sh
lcm report --db lcm.sqlite --group-by file --metric P_COMPLEXITY,PP_DEPTH,INCLUDE_FAN_IN,CIRCULAR_INCLUDE_COUNT --format csv
```

- Say which files changed most in the last year (`git log --name-only`) and where they meet
  the examples: that is where work pays first. Recommend one or two kinds with that reason;
  the user decides.
- Never add kinds into one score, call the project good or bad, or call a value bad without
  reading the code: a macro that shares error handling may make the code easier to read.

Once the user has chosen, rank within that kind:

1. Ask the user what hurts, which code they change often (`git log` shows it) and which code
   is out of scope (third-party, generated, tests).
2. Pick the metrics of that one complaint. Make a separate list per complaint: do not add or
   mix metrics of different complaints into one score.

| Complaint | Metrics (scope) |
|---|---|
| Hard to read | `COGNITIVE_COMPLEXITY` (S), `NESTING_DEPTH` (S), `FUNCTION_LOC` (S): nesting-weighted control flow, deepest nesting, physical lines |
| Logic hidden in macros | `D_COMPLEXITY` (D): `E_COMPLEXITY` minus `S_COMPLEXITY`; `E_MACRO_BODY` (E): decision points that come from macro bodies |
| A change breaks something elsewhere | `FAN_IN` (I): direct call sites of the function; `GLOBAL_ACCESS_COUNT` (E): references to file-scope variables; `STATE_MUTATION_COUNT` (E): assignments, `++`, `--` |
| Behaves differently per configuration | `E_RANGE` (D): `E_MAX` minus `E_MIN` across profiles; `E_CONFIG_COUNT` (D): distinct `E_COMPLEXITY` values across profiles (both need `lcm analyze --profile-stats`); `P_COMPLEXITY` (P): conditional directives and their operators |
| Interrupt time and stack | `ISR_COMPLEXITY` (E), `REALTIME_PATH_DEPTH` (EMB): complexity and call depth of interrupt handlers; `STACK_PATH_ESTIMATE` (EXT): stack along the deepest call path (needs `stack_usage`) |

`lcm catalog` has the full definition of each metric. For too many global variables, sort
them by the work with `lcm variables` (section 4) before you rank any.

3. Keep the criteria in a file in the project, so that the same snapshot and criteria give
   the same order. The script below is that file: edit its first lines, save it as
   `lcm-debt-ranking.py` and run `python3 lcm-debt-ranking.py`. It reads `lcm report`, ranks by
   the first metric (larger first), breaks ties with the next ones, then by path. A function
   that lacks one of the values is not ranked and is counted with the reason; never put 0.
   E values belong to one build profile: set `PROFILE`.

```python
import collections
import csv
import io
import subprocess
import sys

DB, SNAPSHOT = "lcm.sqlite", "2"
PROFILE = "build"  # used by the metrics that have a value per build profile
METRICS = [("COGNITIVE_COMPLEXITY", "S"), ("NESTING_DEPTH", "S"), ("FUNCTION_LOC", "S")]
EXCLUDE = ("third_party/", "tests/")  # starts of the paths as `lcm` prints them
TOP = 10

lcm = sys.argv[1] if len(sys.argv) > 1 else "lcm"
report = subprocess.run(
    [lcm, "report", "--db", DB, "--snapshot", SNAPSHOT, "--group-by", "function",
     "--metric", ",".join(name for name, _ in METRICS), "--format", "csv"],
    stdout=subprocess.PIPE, check=True,
).stdout.decode("utf-8")

reader = csv.DictReader(io.StringIO(report))
# A row is a function and a build profile; the columns of a metric start with its name, and
# with its scope too when it has two (COGNITIVE_COMPLEXITY_S_sum).
PREFIXES = [f"{name}_{scope}" if f"{name}_{scope}_availability" in reader.fieldnames else name
            for name, scope in METRICS]

functions, values = {}, {}
for row in reader:
    key = row["group_function_id"]
    functions[key] = (row["group_path"], row["group_function_name"] or key)
    if row["build_profile_id"] in ("", PROFILE):
        values[key] = row

ranked, missing, excluded = [], collections.Counter(), 0
for key, (path, name) in functions.items():
    if path.startswith(EXCLUDE):
        excluded += 1
        continue
    row = values.get(key)
    lacking = [p for p in PREFIXES if row is None or row[f"{p}_availability"] != "available"]
    if lacking:
        reason = row and row[f"{lacking[0]}_unavailable_reason"]
        missing[lacking[0], reason or "no value"] += 1
        continue
    # A group of one function: its sum, or its max for a metric that has no sum, is its value.
    numbers = [int(row.get(f"{p}_sum") or row[f"{p}_max"]) for p in PREFIXES]
    ranked.append((numbers, path, name, key))
ranked.sort(key=lambda r: ([-n for n in r[0]], r[1], r[3]))

print(f"functions {len(functions)}, excluded {excluded}, ranked {len(ranked)}")
for (metric, reason), count in sorted(missing.items()):
    print(f"not ranked: {count} without {metric} ({reason})")
print("rank", *(name for name, _ in METRICS), "path", "function", sep="\t")
for rank, (numbers, path, name, _) in enumerate(ranked[:TOP], start=1):
    print(rank, *numbers, path, name, sep="\t")
```

4. Read the source of the first few with the user. If they are not what hurts, change the
   criteria and run the script again; do not move entries by hand.
5. Present the list as the result of the project's criteria, not as an `lcm` metric: name the
   snapshot and the criteria, and say how many functions were not ranked and why.

## 10. Showing results to the user

The `--format html` pages are tables for checking. People who do not know `lcm` need a view
made for their decision. The form is yours to choose: text, table, chart, diagram,
interactive page or slides, with any tool the user's environment has.

First ask who will read it and what they decide with it. Then, whatever the form:

- Show a missing value as missing, with its reason; never as 0 or a blank that looks like 0.
- Name the build profile of the values, and never add or silently mix profiles.
- Keep what a metric counts recognizable when you give it a friendlier name.
- Separate the facts from `lcm` from judgments (order, thresholds, "risky"), and say who
  judged and by which criteria.
- Say what was not seen: the analyzed profiles, the files left out, `limits`.
- Give the file and line or the name, so that a reader can go to the source.
- Record the `lcm` version, the commit and the commands, so that the view can be made again.

The data is in `lcm report`, `lcm variables`, `lcm impact` and `lcm compare` (JSON or CSV). The
results hold file and function names: ask before publishing or sending them anywhere.
