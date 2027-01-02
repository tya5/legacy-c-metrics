mod analyze;
mod artifact;
mod call_graph;
mod compare;
mod compile_commands;
mod completeness;
mod config;
mod coverage;
mod csv;
mod date;
mod engine_process;
mod exceptions;
mod failure;
mod findings;
mod findings_command;
mod findings_sarif;
mod fingerprints;
mod gate;
mod gate_config;
mod gate_sarif;
mod headers;
mod html;
mod impact;
mod includes;
mod isr;
mod layout_command;
mod layout_policy;
mod layouts;
mod macros;
mod ordered_output;
mod parallel;
mod pending;
mod persistent_config;
mod probes;
mod profile_stats;
mod report;
mod rows;
mod sarif_import;
mod scc;
mod source_list;
mod source_metrics;
mod stack_usage;
mod summary;
mod symbol_deps;
mod type_graph;
mod uncompiled;
mod unit_cache;
mod unseen;
mod variables;
mod variables_command;

#[cfg(test)]
mod help_tests;
#[cfg(test)]
mod output_tests;

#[cfg(test)]
#[path = "../tests/support/capture_fixture.rs"]
mod capture_fixture;

use std::io::{BufWriter, Write};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{CommandFactory, Parser, Subcommand};
use serde::Serialize;
use serde_json::json;

use unit_cache::CacheSettings;

use failure::{EXIT_OUTPUT, Failure};

const STDOUT_BUFFER_BYTES: usize = 64 * 1024;

/// How many jobs `lcm analyze` runs at once without `--jobs`.
///
/// ADR-028's rule: the fastest number whose peak memory, `lcm` and its engine
/// processes together (ADR-097), stays within the 256 MiB threshold on the 1M
/// LOC two-profile benchmark, judged by the largest of five runs: 2 jobs
/// 246 MiB, 3 jobs 283 MiB (docs/testing.md section 8).
const DEFAULT_JOBS: NonZeroUsize = NonZeroUsize::new(2).unwrap();

#[derive(Parser)]
#[command(name = "lcm", version, about = "legacy-c-metrics")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

/// Where the translation-unit cache is and how large it may grow (ADR-009).
#[derive(clap::Args)]
struct CacheArgs {
    /// Cache directory (default: `lcm` in the user cache directory of the OS: macOS
    /// `~/Library/Caches/lcm`, Linux `$XDG_CACHE_HOME/lcm`, Windows `%LOCALAPPDATA%\lcm\cache`).
    /// `lcm analyze` does not create a cache with `--no-cache`.
    #[arg(long, value_name = "DIR")]
    cache_dir: Option<PathBuf>,
    /// Size limit of the cache: an integer with `KiB`, `MiB`, `GiB` or `TiB` (bytes if no unit;
    /// default: 2GiB). Above the limit, the entries used least recently are deleted first.
    #[arg(long, value_name = "SIZE", value_parser = parse_size)]
    cache_max_size: Option<u64>,
}

/// `--cache-max-size`: an integer with an optional binary unit.
fn parse_size(text: &str) -> Result<u64, String> {
    let digits = text.chars().take_while(char::is_ascii_digit).count();
    let (number, unit) = text.split_at(digits);
    let number: u64 = number.parse().map_err(|_| {
        format!("`{text}` is not a size: an integer and an optional KiB, MiB, GiB or TiB")
    })?;
    let factor: u64 = match unit {
        "" => 1,
        "KiB" => 1 << 10,
        "MiB" => 1 << 20,
        "GiB" => 1 << 30,
        "TiB" => 1 << 40,
        _ => {
            return Err(format!(
                "`{text}` is not a size: an integer and an optional KiB, MiB, GiB or TiB"
            ));
        }
    };
    number
        .checked_mul(factor)
        .ok_or_else(|| format!("`{text}` is too large"))
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum CacheAction {
    /// Print how much space the cache uses.
    Info,
    /// Check the artifact of every entry (changes nothing).
    Verify,
    /// Delete all entries and artifacts (snapshots are not affected).
    Clean,
}

#[derive(Subcommand)]
enum Command {
    /// Child process that runs the engine (ADR-097). `analyze` starts it itself.
    #[command(name = engine_process::COMMAND, hide = true)]
    EngineProcess,
    /// Print the metric catalog, including implementation status, as JSON.
    Catalog,
    /// Aggregate a saved snapshot (does not analyze again).
    Report {
        /// SQLite file saved by `lcm analyze --db`.
        #[arg(long, value_name = "PATH")]
        db: PathBuf,
        /// ID of the snapshot to aggregate (default: the one published last in the DB).
        #[arg(long, value_name = "ID")]
        snapshot: Option<i64>,
        /// Level to aggregate by: one of function, macro, record, variable, file, directory,
        /// module, repository, translation-unit. Each row is always separated by scope and build
        /// profile.
        #[arg(long, required = true, value_name = "LEVEL")]
        group_by: String,
        /// Metric IDs to aggregate.
        #[arg(long, value_delimiter = ',', required = true, value_name = "ID[,...]")]
        metric: Vec<String>,
        /// Statistics: sum, min, max, mean, median, p90, p95 (median, p90 and p95 use the nearest
        /// rank). A ratio metric always gives only ratio (sum of numerators / sum of denominators).
        #[arg(long, value_delimiter = ',', default_value = "sum,min,max,mean")]
        stats: Vec<String>,
        /// For a metric with a value per build profile, add the profile with the largest value of
        /// each statistic.
        #[arg(long)]
        worst_profile: bool,
        /// lcm.toml with `[[modules]]` (only with `--group-by module`, where it is required).
        #[arg(long, value_name = "PATH")]
        config: Option<PathBuf>,
        /// Output format (csv: only the rows, as RFC 4180, with warnings on stderr; html: one HTML
        /// document with the table, warnings and summary).
        #[arg(long, value_enum, default_value = "json")]
        format: csv::TableFormat,
    },
    /// List what a change to one variable or function affects, with the evidence (does not analyze
    /// again). It follows one step only. `limits` says why something may be missing from the rows.
    /// The lines in `uses` are from the source as it was analyzed; if `uses` has a macro, the line
    /// shows the macro name, not the variable name.
    #[command(group = clap::ArgGroup::new("changed").required(true))]
    Impact {
        /// SQLite file saved by `lcm analyze --db`.
        #[arg(long, value_name = "PATH")]
        db: PathBuf,
        /// ID of the snapshot to look in (default: the one published last in the DB).
        #[arg(long, value_name = "ID")]
        snapshot: Option<i64>,
        /// A file-scope variable. Lists the functions and initializers that refer to it, with the
        /// lines that refer to it (`uses`).
        #[arg(long, group = "changed", value_name = "[FILE:]NAME")]
        variable: Option<String>,
        /// A function. Lists the functions that call it, and the other functions and initializers
        /// that refer to variables this function writes, with the lines that refer to them
        /// (`uses`).
        #[arg(long, group = "changed", value_name = "[FILE:]NAME")]
        function: Option<String>,
        /// ID of the snapshot before a change. Lists the functions and variables that changed up to
        /// --snapshot (`changes`), what each change may reach, as --function and --variable tell
        /// it, from both snapshots (`rows`), and the changed text outside functions that no
        /// impact is told for (`unfollowed`). Does not analyze again.
        #[arg(long, group = "changed", value_name = "ID")]
        base: Option<i64>,
        /// Compare even if the formula or schema versions differ, with a warning.
        #[arg(long, requires = "base")]
        allow_incompatible: bool,
        /// Also follow the callers, per build profile, until there are no new ones (`callers` in
        /// the result). It starts from the functions in the rows of --variable, from
        /// --function, or with --base from the changed functions, and follows direct calls only; `limits` and `uncompiled_files` say where
        /// there may be more. Cannot be used with --format csv.
        #[arg(long)]
        callers: bool,
        /// lcm.toml with `[[modules]]` (adds the module to each row).
        #[arg(long, value_name = "PATH")]
        config: Option<PathBuf>,
        /// Output format (csv: only the rows, as RFC 4180, with limits on stderr; html: one HTML
        /// document with the table, counts and limits).
        #[arg(long, value_enum, default_value = "json")]
        format: csv::TableFormat,
    },
    /// Split file-scope variables by the kind of work needed to remove them (`kind`), and print
    /// counts, groups and a list (does not analyze again). The classes are candidates, not proof
    /// that a change is safe (uses from assembly, linker scripts and build profiles that were not
    /// analyzed are not seen).
    Variables {
        /// SQLite file saved by `lcm analyze --db`.
        #[arg(long, value_name = "PATH")]
        db: PathBuf,
        /// ID of the snapshot to look in (default: the one published last in the DB).
        #[arg(long, value_name = "ID")]
        snapshot: Option<i64>,
        /// ID of an earlier snapshot to compare with. Shows new variables, variables whose class
        /// changed and variables that are gone.
        #[arg(long, value_name = "ID")]
        base: Option<i64>,
        /// Compare even if the formula or schema versions differ, with a warning.
        #[arg(long, requires = "base")]
        allow_incompatible: bool,
        /// lcm.toml with `[[modules]]` (prints counts per module and adds the module to each row).
        #[arg(long, value_name = "PATH")]
        config: Option<PathBuf>,
        /// Print only the variable rows of this class (repeatable; counts and groups still cover
        /// all): constant, multiple_writer_files, undetermined, unreferenced, never_written,
        /// never_read, single_function, file_private, single_file, single_writer_file,
        /// writer_unknown.
        #[arg(long, value_name = "KIND", value_parser = variables_command::kind)]
        kind: Vec<lcm_core::VariableKind>,
        /// Output format (csv: only the variable rows, as RFC 4180; html: one HTML document with
        /// the counts, groups and variable table).
        #[arg(long, value_enum, default_value = "json")]
        format: csv::TableFormat,
    },
    /// Compare two snapshots in the same DB and print changed values, additions and removals (does
    /// not analyze again).
    Compare {
        /// SQLite file saved by `lcm analyze --db`.
        #[arg(long, value_name = "PATH")]
        db: PathBuf,
        /// ID of the snapshot to compare from (before the change).
        #[arg(long, value_name = "ID")]
        base: i64,
        /// ID of the snapshot to compare to (after the change).
        #[arg(long, value_name = "ID")]
        head: i64,
        /// Metric IDs to compare (default: all).
        #[arg(long, value_delimiter = ',', value_name = "ID[,...]")]
        metric: Vec<String>,
        /// Compare even if the formula or schema versions differ, with a warning.
        #[arg(long)]
        allow_incompatible: bool,
        /// Output format (csv: only the rows, as RFC 4180, with warnings on stderr; html: one HTML
        /// document with the table, warnings and summary).
        #[arg(long, value_enum, default_value = "json")]
        format: csv::TableFormat,
    },
    /// Check the values of a saved snapshot against the thresholds in a config file (does not
    /// analyze again). Exits with code 30 if there is at least one violation that counts as a
    /// failure.
    Gate {
        /// SQLite file saved by `lcm analyze --db`.
        #[arg(long, value_name = "PATH")]
        db: PathBuf,
        /// lcm.toml with `[[gate.rules]]` and `[[gate.exceptions]]`.
        #[arg(long, value_name = "PATH")]
        config: PathBuf,
        /// ID of the snapshot to check (default: the one published last in the DB).
        #[arg(long, value_name = "ID")]
        snapshot: Option<i64>,
        /// Compare with this snapshot and count only new and worsened violations as failures.
        #[arg(long, value_name = "ID")]
        base: Option<i64>,
        /// Compare even if the formula or schema versions differ, with a warning (with --base).
        #[arg(long, requires = "base")]
        allow_incompatible: bool,
        /// Output format (csv: only the violation rows, as RFC 4180; html: one HTML document with
        /// the table, warnings and totals per rule. Warnings go to stderr (csv) or into the
        /// document (html)).
        #[arg(long, value_enum, default_value = "json")]
        format: gate::Format,
    },
    /// List and count the findings (ADR-069) of a saved snapshot and judge them by `[rules]
    /// fail_on` of `--config` (does not analyze again). Exits with code 30 if there is at least one
    /// finding that counts as a failure.
    Findings {
        /// SQLite file saved by `lcm analyze --db`.
        #[arg(long, value_name = "PATH")]
        db: PathBuf,
        /// lcm.toml with `[rules] fail_on` (without it nothing counts as a failure).
        #[arg(long, value_name = "PATH")]
        config: Option<PathBuf>,
        /// ID of the snapshot to read (default: the one published last in the DB).
        #[arg(long, value_name = "ID")]
        snapshot: Option<i64>,
        /// Compare with this snapshot, mark only added findings as `new` and count only those as
        /// failures.
        #[arg(long, value_name = "ID")]
        base: Option<i64>,
        /// Compare even if the rule or schema versions differ, with a warning (with --base).
        #[arg(long, requires = "base")]
        allow_incompatible: bool,
        /// Output format (sarif: a SARIF 2.1.0 log; csv: only the finding rows, as RFC 4180; html:
        /// one HTML document with the table, warnings and totals).
        #[arg(long, value_enum, default_value = "json")]
        format: gate::Format,
    },
    /// Check whether the layout of structs and unions changed between two snapshots (does not
    /// analyze again). It does not see the meaning of values or byte sequences built by hand, and
    /// never says that two layouts are "compatible".
    Layout {
        /// SQLite file saved by `lcm analyze --db`.
        #[arg(long, value_name = "PATH")]
        db: PathBuf,
        /// ID of the snapshot to compare from. Use the version that is in the product.
        #[arg(long, value_name = "ID")]
        base: i64,
        /// ID of the snapshot to compare to.
        #[arg(long, value_name = "ID")]
        head: i64,
        /// Types to check (tag or typedef name; repeatable). Default: every named struct and union.
        #[arg(long = "type", value_name = "[FILE:]NAME")]
        types: Vec<String>,
        /// lcm.toml with `[persistent]`. Compares and judges its `types`; exits with code 30 if any
        /// is `extended`, `changed`, `removed` or `undecided` without an exception. Cannot be used
        /// with `--type`.
        #[arg(long, value_name = "PATH", conflicts_with = "types")]
        config: Option<PathBuf>,
        /// Compare even if the schema versions differ, with a warning.
        #[arg(long)]
        allow_incompatible: bool,
        /// Output format (csv: only the rows, as RFC 4180, with warnings on stderr; html: one HTML
        /// document with the table, warnings and summary).
        #[arg(long, value_enum, default_value = "json")]
        format: csv::TableFormat,
    },
    /// Inspect or delete the translation unit cache (ADR-056). It is separate from the `--db` of
    /// snapshots.
    Cache {
        #[arg(value_enum)]
        action: CacheAction,
        #[command(flatten)]
        cache: CacheArgs,
    },
    /// Analyze source files and print a snapshot as JSON.
    Analyze {
        /// Base directory of the paths in the output (default: the current directory). File
        /// arguments are still resolved from the current directory, whatever this is set to.
        #[arg(long)]
        root: Option<PathBuf>,
        /// UTF-8 input document with one file name per line, relative to the root.
        #[arg(long)]
        source_list: Option<PathBuf>,
        /// Config file (default: lcm.toml directly under --root, if there is one). An item given on
        /// the command line wins and replaces the whole item of the file. With --source-list,
        /// [[profiles]] is not used.
        #[arg(long, value_name = "PATH")]
        config: Option<PathBuf>,
        /// SQLite file to add the snapshot to (created if it does not exist).
        #[arg(long, value_name = "PATH")]
        db: Option<PathBuf>,
        /// Leave out the record of each entity and print only values and diagnostic counts
        /// (ADR-088). The saved snapshot and the exit code are the same as without this option.
        #[arg(long, requires = "db")]
        summary: bool,
        /// compile_commands.json that gives a build profile (repeatable). NAME defaults to the name
        /// of the parent directory.
        #[arg(long, value_name = "[NAME=]PATH")]
        compile_commands: Vec<String>,
        /// Directory of system headers (repeatable). With NAME it applies only to that build
        /// profile, without it to all profiles.
        #[arg(long, value_name = "[NAME=]DIR")]
        system_include: Vec<String>,
        /// Directory with the stack usage of a build profile (`.su` files of `-fstack-usage`;
        /// repeatable). All `*.su` under it are read (ADR-074). Replaces `stack_usage` of the
        /// config for that profile.
        #[arg(long, value_name = "NAME=DIR")]
        stack_usage: Vec<String>,
        /// Directory with the coverage of a build profile (LCOV tracefiles; repeatable). All
        /// `*.info` under it are read (ADR-077). Replaces `coverage` of the config for that
        /// profile.
        #[arg(long, value_name = "NAME=DIR")]
        coverage: Vec<String>,
        /// Directory with the results of an external tool (SARIF 2.1.0) to import into a build
        /// profile (repeatable). STANDARD is the name you give to the standard (`rule.standard` of
        /// the imported findings). All `*.sarif` under it are read (ADR-076). Replaces `sarif` of
        /// the config for that profile.
        #[arg(long, value_name = "NAME=STANDARD=DIR")]
        sarif: Vec<String>,
        /// Linked ELF of a build profile (repeatable). Gives `TEXT_SIZE`, `DATA_SIZE`, `BSS_SIZE`
        /// and `BINARY_SIZE` (ADR-079). Replaces `artifacts` of the config for that profile.
        #[arg(long, value_name = "NAME=FILE")]
        artifact: Vec<String>,
        /// Also print statistics of each function across build profiles (E_MAX, E_MIN, E_AVERAGE
        /// and so on).
        #[arg(long)]
        profile_stats: bool,
        /// If any value is not_available or unknown, publish and print nothing and exit with code
        /// 30.
        #[arg(long)]
        require_complete: bool,
        /// Number of jobs to run at the same time. A job is a translation unit in one build
        /// profile, or one file without build profiles. The results do not depend on this number.
        #[arg(long, value_name = "N", default_value_t = DEFAULT_JOBS)]
        jobs: NonZeroUsize,
        // Boxed so this variant stays near the size of the others (Windows paths are
        // larger, where clippy's `large_enum_variant` otherwise fails).
        #[command(flatten)]
        cache: Box<CacheArgs>,
        /// Analyze everything without reading or writing the cache (values, availability and
        /// diagnostics are the same as with the cache).
        #[arg(long, conflicts_with_all = ["cache_dir", "cache_max_size"])]
        no_cache: bool,
        /// Analyze every translation unit again and compare with what the cache would have
        /// returned. A difference ends with verification_mismatch and exit code 31 (the cached
        /// result is replaced by the engine result).
        #[arg(long, conflicts_with = "no_cache")]
        cache_verify: bool,
        /// Files to analyze (output in the given order). Default: all files of --compile-commands.
        // The explicit conflict also waives the positional requirement in
        // list mode, while retaining the legacy argv usage diagnostics.
        #[arg(conflicts_with = "source_list")]
        files: Vec<PathBuf>,
    },
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        // `--help` and `--version` are not errors: plain text, exit 0.
        Err(err) if !err.use_stderr() => {
            // 出力先が閉じている場合に報告できる先はないため無視する。
            let _ = err.print();
            return ExitCode::SUCCESS;
        }
        Err(err) => return report(subcommand_in_args().as_deref(), Failure::usage(&err)),
    };
    let command = match cli.command {
        Command::EngineProcess => engine_process::serve(),
        Command::Catalog => "catalog",
        Command::Analyze { .. } => "analyze",
        Command::Cache { .. } => "cache",
        Command::Report { .. } => "report",
        Command::Compare { .. } => "compare",
        Command::Layout { .. } => "layout",
        Command::Gate { .. } => "gate",
        Command::Findings { .. } => "findings",
        Command::Impact { .. } => "impact",
        Command::Variables { .. } => "variables",
    };
    match run(cli.command) {
        Ok(code) => code,
        Err(failure) => report(Some(command), failure),
    }
}

/// The subcommand named by argv, for a parse error that happens after it.
fn subcommand_in_args() -> Option<String> {
    let name = std::env::args().nth(1)?;
    Cli::command()
        .get_subcommands()
        .any(|subcommand| subcommand.get_name() == name)
        .then_some(name)
}

/// The one error path: a single envelope on stdout, the same message as one
/// line on stderr, and the exit code of the failure (§2.3).
fn report(command: Option<&str>, failure: Failure) -> ExitCode {
    eprintln!("lcm: {}", failure.message);
    write_envelope(&error_envelope(command, &failure), failure.exit)
}

fn run(command: Command) -> Result<ExitCode, Failure> {
    match command {
        Command::EngineProcess => unreachable!("served by main"),
        Command::Catalog => Ok(print_envelope("catalog", lcm_core::catalog(), &[], true)),
        Command::Report {
            db,
            snapshot,
            group_by,
            metric,
            stats,
            worst_profile,
            config,
            format,
        } => {
            let report = report::prepare(
                &db,
                snapshot,
                &group_by,
                &metric,
                &stats,
                worst_profile,
                config.as_deref(),
            )?;
            Ok(match format {
                csv::TableFormat::Json => write_envelope(&report.envelope(), 0),
                csv::TableFormat::Csv => {
                    write_csv(&report.columns(), &report.stderr_warnings(), 0, |visit| {
                        report.each_table_row(visit)
                    })
                }
                csv::TableFormat::Html => {
                    write_html(&report.columns(), &report.html_document(), 0, |visit| {
                        report.each_table_row(visit)
                    })
                }
            })
        }
        Command::Impact {
            db,
            snapshot,
            variable,
            function,
            base,
            allow_incompatible,
            callers,
            config,
            format,
        } => {
            if callers && format == csv::TableFormat::Csv {
                use clap::CommandFactory;
                return Err(Failure::usage(&Cli::command().error(
                    clap::error::ErrorKind::ArgumentConflict,
                    "--callers cannot be used with --format csv: the table has one kind of row",
                )));
            }
            let (impact, breaks, incompatibilities) = match base {
                Some(base) => {
                    let found = impact::prepare_base(
                        &db,
                        base,
                        snapshot,
                        config.as_deref(),
                        callers,
                        allow_incompatible,
                    )?;
                    (found.impact, found.breaks, found.incompatibilities)
                }
                None => {
                    let changed = match (&variable, &function) {
                        (Some(variable), _) => impact::Changed::Variable(variable),
                        (None, Some(function)) => impact::Changed::Function(function),
                        (None, None) => unreachable!("one of the group `changed` is required"),
                    };
                    let (impact, breaks) =
                        impact::prepare(&db, snapshot, changed, config.as_deref(), callers)?;
                    (impact, breaks, Vec::new())
                }
            };
            let warnings = compare::version_warnings(&incompatibilities);
            Ok(match format {
                csv::TableFormat::Json => {
                    let diagnostics: Vec<serde_json::Value> = warnings
                        .iter()
                        .map(|(code, message)| compare::warning(code, message))
                        .collect();
                    write_envelope(&success_envelope("impact", &impact, &diagnostics, true), 0)
                }
                csv::TableFormat::Csv => {
                    let mut stderr = impact::stderr_warnings(&impact);
                    if !incompatibilities.is_empty() {
                        stderr.insert(0, compare::describe(&incompatibilities));
                    }
                    write_csv(&impact::columns(), &stderr, 0, |visit| {
                        impact::each_row(&impact, visit)
                    })
                }
                csv::TableFormat::Html => {
                    let mut document = impact::html_document(&impact, &breaks);
                    document.warnings = warnings
                        .iter()
                        .map(|(code, _)| {
                            ((*code).to_owned(), compare::describe(&incompatibilities))
                        })
                        .collect();
                    write_html(&impact::columns(), &document, 0, |visit| {
                        impact::each_html_row(&impact, visit)
                    })
                }
            })
        }
        Command::Variables {
            db,
            snapshot,
            base,
            allow_incompatible,
            config,
            kind,
            format,
        } => {
            use variables_command as command;
            let variables = command::prepare(
                &db,
                snapshot,
                base,
                allow_incompatible,
                config.as_deref(),
                &kind,
            )?;
            Ok(match format {
                csv::TableFormat::Json => write_envelope(
                    &success_envelope(
                        "variables",
                        &variables,
                        &command::diagnostics(&variables),
                        true,
                    ),
                    0,
                ),
                csv::TableFormat::Csv => write_csv(
                    &command::columns(),
                    &command::stderr_warnings(&variables),
                    0,
                    |visit| command::each_row(&variables, visit),
                ),
                csv::TableFormat::Html => write_html(
                    &command::columns(),
                    &command::html_document(&variables),
                    0,
                    |visit| command::each_row(&variables, visit),
                ),
            })
        }
        Command::Compare {
            db,
            base,
            head,
            metric,
            allow_incompatible,
            format,
        } => {
            let compare = compare::prepare(&db, base, head, &metric, allow_incompatible)?;
            Ok(match format {
                csv::TableFormat::Json => write_envelope(&compare.envelope(), 0),
                csv::TableFormat::Csv => write_csv(
                    &compare::Prepared::columns(),
                    &compare.stderr_warnings(),
                    0,
                    |visit| compare.each_row(visit),
                ),
                csv::TableFormat::Html => write_html(
                    &compare::Prepared::columns(),
                    &compare.html_document(),
                    0,
                    |visit| compare.each_row(visit),
                ),
            })
        }
        Command::Layout {
            db,
            base,
            head,
            types,
            config,
            allow_incompatible,
            format,
        } => {
            let judge = config
                .map(|config| layout_policy::Judge::load(&config, gate::today()?))
                .transpose()?;
            let prepared =
                layout_command::prepare(&db, base, head, &types, judge, allow_incompatible)?;
            let exit = prepared.exit();
            let layout = &prepared.layout;
            let rows = |visit: &mut dyn FnMut(&serde_json::Value) -> std::io::Result<()>| {
                layout_command::each_row(layout, visit)
            };
            Ok(match format {
                csv::TableFormat::Json => write_envelope(
                    &success_envelope(
                        "layout",
                        layout,
                        &layout_command::warnings(&prepared),
                        prepared.complete(),
                    ),
                    exit,
                ),
                csv::TableFormat::Csv => write_csv(
                    &layout_command::columns(),
                    &layout_command::stderr_warnings(&prepared),
                    exit,
                    rows,
                ),
                csv::TableFormat::Html => write_html(
                    &layout_command::columns(),
                    &layout_command::html_document(&prepared),
                    exit,
                    rows,
                ),
            })
        }
        Command::Gate {
            db,
            config,
            snapshot,
            base,
            allow_incompatible,
            format,
        } => {
            let gate = gate::prepare(
                &db,
                &config,
                snapshot,
                base,
                allow_incompatible,
                gate::today()?,
            )?;
            let exit = gate.exit();
            Ok(match format {
                gate::Format::Json => write_envelope(&gate.envelope(), exit),
                gate::Format::Sarif => write_envelope(&gate_sarif::document(&gate), exit),
                gate::Format::Csv => write_csv(
                    &gate::Prepared::columns(),
                    &gate.stderr_warnings(),
                    exit,
                    |visit| gate.each_row(visit),
                ),
                gate::Format::Html => write_html(
                    &gate::Prepared::columns(),
                    &gate.html_document(),
                    exit,
                    |visit| gate.each_row(visit),
                ),
            })
        }
        Command::Findings {
            db,
            config,
            snapshot,
            base,
            allow_incompatible,
            format,
        } => {
            let findings = findings_command::prepare(
                &db,
                config.as_deref(),
                snapshot,
                base,
                allow_incompatible,
            )?;
            let exit = findings.exit();
            Ok(match format {
                gate::Format::Json => write_envelope(&findings.envelope(), exit),
                gate::Format::Sarif => write_envelope(&findings_sarif::document(&findings), exit),
                gate::Format::Csv => write_csv(
                    &findings_command::Prepared::columns(),
                    &findings.stderr_warnings(),
                    exit,
                    |visit| findings.each_value(visit),
                ),
                gate::Format::Html => write_html(
                    &findings_command::Prepared::columns(),
                    &findings.html_document(),
                    exit,
                    |visit| findings.each_value(visit),
                ),
            })
        }
        Command::Analyze {
            root,
            config,
            source_list: Some(list),
            compile_commands,
            system_include,
            stack_usage,
            coverage,
            sarif,
            artifact,
            profile_stats,
            db,
            summary,
            require_complete,
            jobs,
            cache,
            no_cache,
            cache_verify,
            ..
        } => {
            let config = config::load(config.as_deref(), root.as_deref())?;
            let cache_settings = cache_settings(&cache, no_cache, cache_verify)?;
            // The list selects the files; `--compile-commands` only gives the build
            // profiles (ADR-045). `--source-list` does not use `[[profiles]]`.
            let profiles = if compile_commands.is_empty() {
                if !system_include.is_empty() {
                    return Err(profile_option_needs_profiles("--system-include"));
                }
                if !stack_usage.is_empty() {
                    return Err(profile_option_needs_profiles("--stack-usage"));
                }
                if !coverage.is_empty() {
                    return Err(profile_option_needs_profiles("--coverage"));
                }
                if !sarif.is_empty() {
                    return Err(profile_option_needs_profiles("--sarif"));
                }
                if !artifact.is_empty() {
                    return Err(profile_option_needs_profiles("--artifact"));
                }
                if profile_stats {
                    return Err(profile_option_needs_profiles("--profile-stats"));
                }
                None
            } else {
                let mut input = compile_commands::Input::load(
                    &compile_commands,
                    &system_include,
                    &stack_usage,
                    &sarif,
                    &coverage,
                    &artifact,
                )?;
                input.profile_stats = profile_stats;
                input.embedded = config
                    .as_ref()
                    .map(|config| config.embedded.clone())
                    .unwrap_or_default();
                input.set_rules(config.as_ref())?;
                Some(input)
            };
            analyze_source_list(
                root.as_deref(),
                &list,
                profiles.as_ref(),
                db.as_deref(),
                RunOptions {
                    require_complete,
                    summary,
                    workers: jobs.get(),
                    cache: cache_settings.as_ref(),
                },
                config.as_ref(),
            )
        }
        Command::Analyze {
            root,
            config,
            source_list: None,
            files,
            compile_commands,
            system_include,
            stack_usage,
            coverage,
            sarif,
            artifact,
            profile_stats,
            require_complete,
            jobs,
            db,
            summary,
            cache,
            no_cache,
            cache_verify,
        } => {
            let config = config::load(config.as_deref(), root.as_deref())?;
            let cache_settings = cache_settings(&cache, no_cache, cache_verify)?;
            // CLI items replace the configuration's whole item (ADR-023).
            let compile_commands_from_config = compile_commands.is_empty()
                && config.as_ref().is_some_and(|c| !c.profiles.is_empty());
            let (specs, system_include, stack_usage, sarif, coverage, artifact) = profile_specs(
                config.as_ref(),
                compile_commands,
                system_include,
                stack_usage,
                sarif,
                coverage,
                artifact,
            );
            if specs.is_empty() {
                if !system_include.is_empty() {
                    return Err(profile_option_needs_profiles("--system-include"));
                }
                if !stack_usage.is_empty() {
                    return Err(profile_option_needs_profiles("--stack-usage"));
                }
                if !coverage.is_empty() {
                    return Err(profile_option_needs_profiles("--coverage"));
                }
                if !sarif.is_empty() {
                    return Err(profile_option_needs_profiles("--sarif"));
                }
                if !artifact.is_empty() {
                    return Err(profile_option_needs_profiles("--artifact"));
                }
                if profile_stats {
                    return Err(profile_option_needs_profiles("--profile-stats"));
                }
            }
            let mut input = compile_commands::Input::load(
                &specs,
                &system_include,
                &stack_usage,
                &sarif,
                &coverage,
                &artifact,
            )?;
            // Profiles from the configuration are recorded as written there, not
            // as found from the current directory (ADR-023).
            if compile_commands_from_config {
                let written = config.iter().flat_map(|c| &c.profiles).map(|p| &p.recorded);
                for (profile, written) in input.profiles.iter_mut().zip(written) {
                    profile.record_as_written(written);
                }
            }
            input.profile_stats = profile_stats;
            input.exclude = config
                .as_ref()
                .map(|config| config.exclude.clone())
                .unwrap_or_default();
            input.embedded = config
                .as_ref()
                .map(|config| config.embedded.clone())
                .unwrap_or_default();
            input.set_rules(config.as_ref())?;
            // ADR-016: FILE arguments select the files; without them the
            // databases do. S/P are per file, so each file appears once.
            if files.is_empty() && input.files.is_empty() {
                return Err(if specs.is_empty() {
                    Failure::input(
                        "usage_error",
                        "no file to analyze: give FILE arguments, --source-list, --compile-commands or a [[profiles]] table in lcm.toml",
                        json!({}),
                    )
                } else {
                    Failure::input(
                        "no_source_files",
                        "the compilation databases list no files to analyze",
                        json!({}),
                    )
                });
            }
            let config = config.as_ref();
            let config_record = config.map(config_snapshot);
            let destination = analyze::Destination {
                db: db.as_deref(),
                require_complete: require_complete || config.is_some_and(|c| c.require_complete),
                config: config_record.as_ref(),
                excluded_file_count: 0,
                jobs: jobs.get(),
                cache: cache_settings.as_ref(),
            };
            let selection = if files.is_empty() {
                analyze::Selection::Database
            } else {
                analyze::Selection::Named(&files)
            };
            let stored = analyze::run(root.as_deref(), selection, &input, destination)?;
            print_analysis(&stored, db.as_deref(), summary)
        }
        Command::Cache { action, cache } => run_cache(action, &cache),
    }
}

/// The cache of an analysis, or `None` with `--no-cache`. Nothing is opened
/// here: the analysis opens it when its inputs have been checked.
fn cache_settings(
    args: &CacheArgs,
    no_cache: bool,
    verify: bool,
) -> Result<Option<CacheSettings>, Failure> {
    if no_cache {
        return Ok(None);
    }
    Ok(Some(CacheSettings {
        dir: cache_dir(args)?,
        max_size: args.cache_max_size.unwrap_or(lcm_cache::DEFAULT_MAX_SIZE),
        verify,
    }))
}

fn cache_dir(args: &CacheArgs) -> Result<PathBuf, Failure> {
    args.cache_dir
        .clone()
        .or_else(lcm_cache::default_dir)
        .ok_or_else(|| {
            Failure::input(
                "cache_dir_unknown",
                "no user cache directory is known (no home directory): give --cache-dir, or --no-cache",
                json!({}),
            )
        })
}

/// `lcm cache info|verify|clean`.
fn run_cache(action: CacheAction, args: &CacheArgs) -> Result<ExitCode, Failure> {
    let dir = cache_dir(args)?;
    let max_size = args.cache_max_size.unwrap_or(lcm_cache::DEFAULT_MAX_SIZE);
    let cache =
        lcm_cache::Cache::open(&dir, max_size).map_err(|err| Failure::cache(err.to_string()))?;
    let failed = |err: lcm_cache::Error| Failure::cache(err.to_string());
    // The layout directory below the cache directory: what these commands act on.
    let directory = cache.directory().to_string_lossy().into_owned();
    let (result, complete) = match action {
        CacheAction::Info => {
            let info = cache.info().map_err(failed)?;
            (
                lcm_core::CacheCommandResult::Info {
                    directory,
                    entries: info.entries,
                    bytes: info.bytes,
                    max_size: info.max_size,
                },
                true,
            )
        }
        CacheAction::Verify => {
            let verified = cache.verify().map_err(failed)?;
            (
                lcm_core::CacheCommandResult::Verify {
                    directory,
                    entries: verified.entries,
                    corrupt: verified.corrupt,
                    orphans: verified.orphans,
                },
                verified.corrupt == 0,
            )
        }
        CacheAction::Clean => {
            let cleaned = cache.clean().map_err(failed)?;
            (
                lcm_core::CacheCommandResult::Clean {
                    directory,
                    removed_entries: cleaned.entries,
                    removed_bytes: cleaned.bytes,
                },
                true,
            )
        }
    };
    Ok(print_envelope(
        "cache",
        &result,
        &[] as &[lcm_core::Diagnostic],
        complete,
    ))
}

/// How an analysis of a source list runs.
struct RunOptions<'a> {
    require_complete: bool,
    summary: bool,
    workers: usize,
    cache: Option<&'a CacheSettings>,
}

/// The `--compile-commands`, `--system-include`, `--stack-usage`, `--sarif`,
/// `--coverage` and `--artifact` values of an analysis.
type ProfileSpecs = (
    Vec<String>,
    Vec<String>,
    Vec<String>,
    Vec<String>,
    Vec<String>,
    Vec<String>,
);

/// The profiles to analyze, as `[NAME=]PATH`, `--system-include`, `--stack-usage` and
/// `--sarif` values: the command line's if it gives any `--compile-commands`, else the
/// configuration's. A command-line `--system-include` replaces the configuration's; a
/// command-line `--stack-usage`, `--sarif`, `--coverage` or `--artifact` replaces the
/// `stack_usage`, `sarif`, `coverage` or `artifacts` of the profiles it names (ADR-074,
/// ADR-076, ADR-077, ADR-079).
fn profile_specs(
    config: Option<&config::Config>,
    compile_commands: Vec<String>,
    system_include: Vec<String>,
    stack_usage: Vec<String>,
    sarif: Vec<String>,
    coverage: Vec<String>,
    artifact: Vec<String>,
) -> ProfileSpecs {
    if !compile_commands.is_empty() {
        return (
            compile_commands,
            system_include,
            stack_usage,
            sarif,
            coverage,
            artifact,
        );
    }
    let Some(config) = config.filter(|config| !config.profiles.is_empty()) else {
        return (
            compile_commands,
            system_include,
            stack_usage,
            sarif,
            coverage,
            artifact,
        );
    };
    let specs = config
        .profiles
        .iter()
        .map(|profile| format!("{}={}", profile.name, profile.compile_commands))
        .collect();
    let system_include = if system_include.is_empty() {
        config
            .profiles
            .iter()
            .flat_map(|profile| {
                profile
                    .system_include
                    .iter()
                    .map(|dir| format!("{}={dir}", profile.name))
            })
            .collect()
    } else {
        system_include
    };
    let named_in = |options: &[String], name: &str| {
        options
            .iter()
            .any(|spec| spec.split_once('=').is_some_and(|(given, _)| given == name))
    };
    let from_config: Vec<String> = config
        .profiles
        .iter()
        .filter(|profile| !named_in(&stack_usage, &profile.name))
        .flat_map(|profile| {
            profile
                .stack_usage
                .iter()
                .map(|dir| format!("{}={dir}", profile.name))
        })
        .collect();
    let stack_usage = from_config.into_iter().chain(stack_usage).collect();
    let from_config: Vec<String> = config
        .profiles
        .iter()
        .filter(|profile| !named_in(&coverage, &profile.name))
        .flat_map(|profile| {
            profile
                .coverage
                .iter()
                .map(|dir| format!("{}={dir}", profile.name))
        })
        .collect();
    let coverage = from_config.into_iter().chain(coverage).collect();
    let from_config: Vec<String> = config
        .profiles
        .iter()
        .filter(|profile| !named_in(&artifact, &profile.name))
        .flat_map(|profile| {
            profile
                .artifacts
                .iter()
                .map(|file| format!("{}={file}", profile.name))
        })
        .collect();
    let artifact = from_config.into_iter().chain(artifact).collect();
    let from_config: Vec<String> = config
        .profiles
        .iter()
        .filter(|profile| !named_in(&sarif, &profile.name))
        .flat_map(|profile| {
            profile
                .sarif
                .iter()
                .map(|(standard, dir)| format!("{}={standard}={dir}", profile.name))
        })
        .collect();
    let sarif = from_config.into_iter().chain(sarif).collect();
    (
        specs,
        system_include,
        stack_usage,
        sarif,
        coverage,
        artifact,
    )
}

fn profile_option_needs_profiles(option: &str) -> Failure {
    Failure::input(
        "usage_error",
        format!(
            "{option} needs build profiles: give --compile-commands or a [[profiles]] table in lcm.toml"
        ),
        json!({}),
    )
}

fn config_snapshot(config: &config::Config) -> lcm_core::ConfigSnapshot {
    lcm_core::ConfigSnapshot {
        path: config.display.clone(),
        sha256: config.sha256.clone(),
    }
}

fn analyze_source_list(
    root: Option<&Path>,
    list: &Path,
    profiles: Option<&compile_commands::Input>,
    db: Option<&Path>,
    options: RunOptions,
    config: Option<&config::Config>,
) -> Result<ExitCode, Failure> {
    let mut excluder = config::Excluder::new(config.map_or(&[][..], |c| c.exclude.as_slice()));
    let jobs = source_list::prepare(root, list, &mut excluder)?;
    let excluded = excluder.count();
    if jobs.is_empty() {
        return Err(analyze::no_files_left(excluded).into());
    }
    let config_record = config.map(config_snapshot);
    let destination = analyze::Destination {
        db,
        require_complete: options.require_complete || config.is_some_and(|c| c.require_complete),
        config: config_record.as_ref(),
        excluded_file_count: excluded,
        jobs: options.workers,
        cache: options.cache,
    };
    let stored = match profiles {
        // The files of the list, analyzed like FILE arguments: each in every
        // profile with an entry for it, `missing_build_profile` for the others. The
        // list has applied `exclude` already.
        Some(input) => {
            let files = jobs.into_iter().map(|job| job.path).collect::<Vec<_>>();
            analyze::run(root, analyze::Selection::Named(&files), input, destination)?
        }
        None => {
            let jobs = jobs
                .into_iter()
                .map(|job| (job.path, job.display.to_string()))
                .collect::<Vec<_>>();
            analyze::run_list_jobs(jobs.into_iter(), destination)?
        }
    };
    print_analysis(&stored, db, options.summary)
}

/// The `analyze` envelope of the published snapshot, read back file by file
/// (ADR-015). A failure to read it back ends the output like a write failure:
/// exit 40 and no second envelope.
fn print_analysis(
    stored: &analyze::Stored,
    db: Option<&Path>,
    summary: bool,
) -> Result<ExitCode, Failure> {
    if summary {
        let result = summary::read(&stored.snapshot, stored.cache, &stored.completeness)
            .map_err(|err| Failure::storage_at(db, "read the stored snapshot", &err))?;
        return Ok(print_envelope(
            "analyze",
            &result,
            &[] as &[lcm_core::Diagnostic],
            stored.completeness.is_complete(),
        ));
    }
    let header = ordered_output::Header::read(&stored.snapshot)
        .map_err(|err| Failure::storage_at(db, "read the stored snapshot", &err))?;
    Ok(write_envelope(
        &ordered_output::analyze(
            &stored.snapshot,
            &header,
            db.map(|_| stored.snapshot.snapshot_id()),
            stored.completeness.is_complete(),
            stored.cache,
        ),
        0,
    ))
}

fn error_envelope(command: Option<&str>, failure: &Failure) -> serde_json::Value {
    json!({
        "lcm_output_version": 1,
        "command": command,
        "status": "error",
        "result": null,
        "diagnostics": [],
        "error": {
            "code": failure.code,
            "message": failure.message,
            "details": failure.details,
        },
    })
}

/// FR-036 の封筒（`docs/agent-integration.md` §2.2）。
fn print_envelope(
    command: &str,
    result: &impl Serialize,
    diagnostics: &[lcm_core::Diagnostic],
    complete: bool,
) -> ExitCode {
    write_envelope(&success_envelope(command, result, diagnostics, complete), 0)
}

fn success_envelope<T: Serialize>(
    command: &str,
    result: &impl Serialize,
    diagnostics: &[T],
    complete: bool,
) -> serde_json::Value {
    serde_json::json!({
        "lcm_output_version": 1,
        "command": command,
        "status": if complete { "complete" } else { "partial" },
        "result": result,
        "diagnostics": diagnostics,
        "error": null,
    })
}

fn write_envelope(envelope: &impl Serialize, exit: u8) -> ExitCode {
    emit_envelope(std::io::stdout().lock(), std::io::stderr(), envelope, exit)
}

/// `--format csv`: the header and the rows the JSON path produces; see `csv::emit`.
fn write_csv(
    columns: &[csv::Column],
    warnings: &[String],
    exit: u8,
    mut rows: impl FnMut(
        &mut dyn FnMut(&serde_json::Value) -> std::io::Result<()>,
    ) -> Result<(), rows::Stop<std::io::Error>>,
) -> ExitCode {
    csv::emit(
        std::io::stdout().lock(),
        std::io::stderr(),
        columns,
        warnings,
        &mut |visit| rows(visit),
        exit,
    )
}

/// `--format html`: the table of the CSV and the rest of the document; see `html::emit`.
fn write_html(
    columns: &[csv::Column],
    document: &html::Document,
    exit: u8,
    mut rows: impl FnMut(
        &mut dyn FnMut(&serde_json::Value) -> std::io::Result<()>,
    ) -> Result<(), rows::Stop<std::io::Error>>,
) -> ExitCode {
    html::emit(
        std::io::stdout().lock(),
        std::io::stderr(),
        columns,
        document,
        &mut |visit| rows(visit),
        exit,
    )
}

fn emit_envelope(
    stdout: impl Write,
    mut stderr: impl Write,
    envelope: &impl Serialize,
    exit: u8,
) -> ExitCode {
    let mut stdout = BufWriter::with_capacity(STDOUT_BUFFER_BYTES, stdout);
    let result = write_document(&mut stdout, envelope).and_then(|()| stdout.flush());
    // Discard our own pending bytes without a drop flush. Stdout's inner
    // LineWriter can still drain its buffer during Rust runtime shutdown.
    // LCM reports 40 without retrying or emitting a second envelope, even if
    // the bytes seen by the reader happen to form valid JSON.
    let _ = stdout.into_parts();
    match result {
        Ok(()) => ExitCode::from(exit),
        Err(err) => {
            let _ = writeln!(stderr, "lcm: failed to write output: {err}");
            ExitCode::from(EXIT_OUTPUT)
        }
    }
}

fn write_document(mut output: impl Write, envelope: &impl Serialize) -> std::io::Result<()> {
    serde_json::to_writer_pretty(&mut output, envelope)
        .map_err(std::io::Error::from)
        .and_then(|()| writeln!(output))
}
