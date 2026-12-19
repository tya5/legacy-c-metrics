use std::io::Write;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// 入力または設定エラーの終了コード（`docs/package-architecture.md` §3）。
const EXIT_USAGE: u8 = 10;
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
        Command::Catalog => print_catalog(),
    }
}

/// FR-036 の封筒（`docs/agent-integration.md` §2.2）。カタログ表示は常に完全・診断なし。
fn print_catalog() -> ExitCode {
    let envelope = serde_json::json!({
        "lcm_output_version": 1,
        "command": "catalog",
        "status": "complete",
        "result": lcm_core::catalog(),
        "diagnostics": [],
        "error": null,
    });
    let mut stdout = std::io::stdout().lock();
    let result = serde_json::to_writer_pretty(&mut stdout, &envelope)
        .map_err(std::io::Error::from)
        .and_then(|()| writeln!(stdout));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("lcm: failed to write catalog: {err}");
            ExitCode::from(EXIT_OUTPUT)
        }
    }
}
