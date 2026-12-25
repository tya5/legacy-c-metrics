mod analyze;
mod compile_commands;
mod completeness;
mod failure;
mod ordered_output;
mod profile_stats;
mod report;
mod source_list;
mod source_metrics;

#[cfg(test)]
mod output_tests;

#[cfg(test)]
#[path = "../tests/support/capture_fixture.rs"]
mod capture_fixture;

use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{CommandFactory, Parser, Subcommand};
use serde::Serialize;
use serde_json::json;

use completeness::Completeness;
use failure::{EXIT_OUTPUT, Failure};

const STDOUT_BUFFER_BYTES: usize = 64 * 1024;

#[derive(Parser)]
#[command(name = "lcm", version, about = "legacy-c-metrics")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// メトリクスカタログ（実装状態を含む）をJSONで出力する
    Catalog,
    /// 保存済みスナップショットを集計する（解析は再実行しない）
    Report {
        /// `lcm analyze --db`で保存したSQLiteファイル
        #[arg(long, value_name = "PATH")]
        db: PathBuf,
        /// 集計するスナップショットID（省略時はDBで最後に公開したもの）
        #[arg(long, value_name = "ID")]
        snapshot: Option<i64>,
        /// 集計単位（function、file、directory、repositoryのどれか1つ）。
        /// 各行は常にscopeとビルド構成で分かれる
        #[arg(long, required = true, value_name = "LEVEL")]
        group_by: String,
        /// 集計するmetric ID
        #[arg(long, value_delimiter = ',', required = true, value_name = "ID[,...]")]
        metric: Vec<String>,
        /// 統計（sum、min、max、mean）
        #[arg(long, value_delimiter = ',', default_value = "sum,min,max,mean")]
        stats: Vec<String>,
        /// ビルド構成ごとの値を持つ指標に、統計ごとの最大の構成を付ける
        #[arg(long)]
        worst_profile: bool,
    },
    /// ソースファイルを解析し、スナップショットをJSONで出力する
    Analyze {
        /// パスの基準ディレクトリ（既定: カレントディレクトリ）
        #[arg(long)]
        root: Option<PathBuf>,
        /// UTF-8の入力文書（1行につきroot相対ファイル名1件）
        #[arg(long)]
        source_list: Option<PathBuf>,
        /// スナップショットを追加保存するSQLiteファイル（なければ作る）
        #[arg(long, value_name = "PATH")]
        db: Option<PathBuf>,
        /// ビルド構成を与えるcompile_commands.json（複数可）。NAMEの既定は親ディレクトリ名
        #[arg(long, value_name = "[NAME=]PATH", conflicts_with = "source_list")]
        compile_commands: Vec<String>,
        /// システムヘッダーの場所（複数可）。NAMEを付けるとその構成だけ、付けなければ全構成に適用
        #[arg(long, value_name = "[NAME=]DIR", requires = "compile_commands")]
        system_include: Vec<String>,
        /// 関数ごとにビルド構成をまたぐ統計（E_MAX、E_MIN、E_AVERAGE等）も出す
        #[arg(long, requires = "compile_commands")]
        profile_stats: bool,
        /// not_availableまたはunknownの値が一つでもあれば、公開・出力せず終了30にする
        #[arg(long)]
        require_complete: bool,
        /// 解析するファイル（指定順に出力する）。省略時は--compile-commandsの全ファイル
        // The explicit conflict also waives the positional requirement in
        // list mode, while retaining the legacy argv usage diagnostics.
        #[arg(
            required_unless_present_any = ["source_list", "compile_commands"],
            conflicts_with = "source_list"
        )]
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
        Command::Catalog => "catalog",
        Command::Analyze { .. } => "analyze",
        Command::Report { .. } => "report",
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
        Command::Catalog => Ok(print_envelope("catalog", lcm_core::catalog(), &[], true)),
        Command::Report {
            db,
            snapshot,
            group_by,
            metric,
            stats,
            worst_profile,
        } => {
            let report = report::run(&db, snapshot, &group_by, &metric, &stats, worst_profile)?;
            Ok(print_envelope("report", &report, &[], true))
        }
        Command::Analyze {
            root,
            source_list: Some(list),
            db,
            require_complete,
            ..
        } => analyze_source_list(root.as_deref(), &list, db.as_deref(), require_complete),
        Command::Analyze {
            root,
            source_list: None,
            files,
            compile_commands,
            system_include,
            profile_stats,
            require_complete,
            db,
        } => {
            let mut input = compile_commands::Input::load(&compile_commands, &system_include)?;
            input.profile_stats = profile_stats;
            // ADR-016: FILE arguments select the files; without them the
            // databases do. S/P are per file, so each file appears once.
            let files = if files.is_empty() {
                std::mem::take(&mut input.files)
            } else {
                files
            };
            if files.is_empty() {
                return Err(Failure::input(
                    "no_source_files",
                    "the compilation databases list no files to analyze",
                    json!({}),
                ));
            }
            let result = analyze::run(root.as_deref(), &files, &input)?;
            let completeness = Completeness::of(&result.snapshot);
            gate(require_complete, &completeness)?;
            if let Some(db) = &db {
                store(db, &result.snapshot)?;
            }
            Ok(print_envelope(
                "analyze",
                &result.snapshot,
                &result.diagnostics,
                completeness.is_complete(),
            ))
        }
    }
}

fn analyze_source_list(
    root: Option<&Path>,
    list: &Path,
    db: Option<&Path>,
    require_complete: bool,
) -> Result<ExitCode, Failure> {
    let jobs = source_list::prepare(root, list)?;
    let mut result = analyze::run_list_jobs(
        jobs.into_iter()
            .map(|job| Ok((job.path, job.display.to_string()))),
    )?;
    gate(require_complete, &result.completeness())?;
    if let Some(db) = db {
        store(db, result.snapshot_with_entity_ids())?;
    }
    Ok(write_envelope(&ordered_output::source_list(&result), 0))
}

/// ADR-006: with `--require-complete`, an incomplete result is neither stored
/// nor printed; the command ends with exit 30 and one error envelope.
fn gate(require_complete: bool, completeness: &Completeness) -> Result<(), Failure> {
    if require_complete && !completeness.is_complete() {
        return Err(Failure::incomplete(completeness));
    }
    Ok(())
}

/// ADR-017: append the snapshot before anything is printed.
fn store(db: &Path, snapshot: &lcm_core::Snapshot) -> Result<(), Failure> {
    lcm_storage::save_snapshot(db, snapshot)
        .map(drop)
        .map_err(|err| {
            Failure::storage(
                format!("cannot store the snapshot in {}: {err}", db.display()),
                json!({"path": db.to_string_lossy()}),
            )
        })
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
    diagnostics: &[analyze::Diagnostic],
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
