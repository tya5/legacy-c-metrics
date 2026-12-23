mod analyze;
mod compile_commands;
mod ordered_output;
mod profile_input;
mod source_list;

#[cfg(test)]
mod output_tests;

#[cfg(test)]
#[path = "../tests/support/capture_fixture.rs"]
mod capture_fixture;

use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use serde::Serialize;

/// 入力または設定エラーの終了コード（`docs/agent-integration.md` §2.3）。
const EXIT_USAGE: u8 = 10;
/// 解析エラーの終了コード。
const EXIT_ANALYSIS: u8 = 20;
/// 保存・出力エラーの終了コード。
const EXIT_OUTPUT: u8 = 40;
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
        /// システムヘッダーの場所（複数可、全構成に適用）
        #[arg(long, value_name = "DIR", requires = "compile_commands")]
        system_include: Vec<PathBuf>,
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
        Err(err) => {
            let code = if err.use_stderr() { EXIT_USAGE } else { 0 };
            // 出力先が閉じている場合に報告できる先はないため無視する。
            let _ = err.print();
            return ExitCode::from(code);
        }
    };
    match cli.command {
        Command::Catalog => print_envelope("catalog", lcm_core::catalog(), &[]),
        Command::Analyze {
            root,
            source_list: Some(list),
            db,
            ..
        } => analyze_source_list(root.as_deref(), &list, db.as_deref()),
        Command::Analyze {
            root,
            source_list: None,
            files,
            compile_commands,
            system_include,
            db,
        } => {
            let mut input = match compile_commands::Input::load(&compile_commands, &system_include)
            {
                Ok(input) => input,
                Err(message) => {
                    eprintln!("lcm: {message}");
                    return ExitCode::from(EXIT_USAGE);
                }
            };
            // ADR-016: FILE arguments select the files; without them the
            // databases do. S/P are per file, so each file appears once.
            let files = if files.is_empty() {
                std::mem::take(&mut input.files)
            } else {
                files
            };
            if files.is_empty() {
                eprintln!("lcm: the compilation databases list no files to analyze");
                return ExitCode::from(EXIT_USAGE);
            }
            match analyze::run(root.as_deref(), &files) {
                Ok(mut result) => {
                    result.snapshot.profiles = input.profiles;
                    if let Some(db) = &db
                        && let Err(code) = store(db, &result.snapshot)
                    {
                        return code;
                    }
                    print_envelope("analyze", &result.snapshot, &result.diagnostics)
                }
                Err(err) => {
                    eprintln!("lcm: {err}");
                    ExitCode::from(match err {
                        analyze::AnalyzeError::Usage(_) => EXIT_USAGE,
                        analyze::AnalyzeError::Analysis(_) => EXIT_ANALYSIS,
                    })
                }
            }
        }
    }
}

fn analyze_source_list(root: Option<&Path>, list: &Path, db: Option<&Path>) -> ExitCode {
    let jobs = match source_list::prepare(root, list) {
        Ok(jobs) => jobs,
        Err(err) => {
            return print_list_error(
                EXIT_USAGE,
                err.code,
                &err.message,
                serde_json::json!({"line": err.line, "first_line": err.first_line}),
            );
        }
    };
    match analyze::run_list_jobs(
        jobs.into_iter()
            .map(|job| Ok((job.path, job.display.to_string()))),
    ) {
        Ok(mut result) => {
            if let Some(db) = db
                && let Err(code) = store(db, result.snapshot_with_entity_ids())
            {
                return code;
            }
            write_envelope(&ordered_output::source_list(&result), 0)
        }
        Err(err) => print_list_error(
            EXIT_ANALYSIS,
            "analysis_failed",
            &err.to_string(),
            serde_json::json!({}),
        ),
    }
}

/// ADR-017: append the snapshot before anything is printed. A failure is
/// exit 40 with a message on stderr and no envelope on stdout.
fn store(db: &Path, snapshot: &lcm_core::Snapshot) -> Result<(), ExitCode> {
    lcm_storage::save_snapshot(db, snapshot)
        .map(drop)
        .map_err(|err| {
            eprintln!("lcm: cannot store the snapshot in {}: {err}", db.display());
            ExitCode::from(EXIT_OUTPUT)
        })
}

fn print_list_error(exit: u8, code: &str, message: &str, details: serde_json::Value) -> ExitCode {
    write_envelope(&error_envelope(code, message, details), exit)
}

fn error_envelope(code: &str, message: &str, details: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "lcm_output_version": 1,
        "command": "analyze",
        "status": "error",
        "result": null,
        "diagnostics": [],
        "error": {"code": code, "message": message, "details": details},
    })
}

/// FR-036 の封筒（`docs/agent-integration.md` §2.2）。
fn print_envelope(
    command: &str,
    result: &impl Serialize,
    diagnostics: &[analyze::Diagnostic],
) -> ExitCode {
    write_envelope(&success_envelope(command, result, diagnostics), 0)
}

fn success_envelope<T: Serialize>(
    command: &str,
    result: &impl Serialize,
    diagnostics: &[T],
) -> serde_json::Value {
    serde_json::json!({
        "lcm_output_version": 1,
        "command": command,
        "status": if diagnostics.is_empty() { "complete" } else { "partial" },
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
