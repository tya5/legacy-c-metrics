mod analyze;

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use serde::Serialize;

/// 入力または設定エラーの終了コード（`docs/agent-integration.md` §2.3）。
const EXIT_USAGE: u8 = 10;
/// 解析エラーの終了コード。
const EXIT_ANALYSIS: u8 = 20;
/// 保存・出力エラーの終了コード。
const EXIT_OUTPUT: u8 = 40;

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
        /// 解析するファイル（指定順に出力する）
        #[arg(required = true)]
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
        Command::Analyze { root, files } => match analyze::run(root.as_deref(), &files) {
            Ok(result) => print_envelope("analyze", &result.snapshot, &result.diagnostics),
            Err(err) => {
                eprintln!("lcm: {err}");
                ExitCode::from(match err {
                    analyze::AnalyzeError::Usage(_) => EXIT_USAGE,
                    analyze::AnalyzeError::Analysis(_) => EXIT_ANALYSIS,
                })
            }
        },
    }
}

/// FR-036 の封筒（`docs/agent-integration.md` §2.2）。
fn print_envelope(
    command: &str,
    result: &impl Serialize,
    diagnostics: &[analyze::Diagnostic],
) -> ExitCode {
    let envelope = serde_json::json!({
        "lcm_output_version": 1,
        "command": command,
        "status": if diagnostics.is_empty() { "complete" } else { "partial" },
        "result": result,
        "diagnostics": diagnostics,
        "error": null,
    });
    let mut stdout = std::io::stdout().lock();
    let written = serde_json::to_writer_pretty(&mut stdout, &envelope)
        .map_err(std::io::Error::from)
        .and_then(|()| writeln!(stdout));
    match written {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("lcm: failed to write output: {err}");
            ExitCode::from(EXIT_OUTPUT)
        }
    }
}
