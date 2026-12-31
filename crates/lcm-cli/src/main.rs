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
    /// キャッシュのディレクトリ（既定: OSのユーザーキャッシュディレクトリの`lcm`。
    /// macOS `~/Library/Caches/lcm`、Linux `$XDG_CACHE_HOME/lcm`、Windows `%LOCALAPPDATA%\lcm\cache`）。
    /// `lcm analyze`は`--no-cache`でキャッシュを作らない
    #[arg(long, value_name = "DIR")]
    cache_dir: Option<PathBuf>,
    /// キャッシュの上限。整数に`KiB`・`MiB`・`GiB`・`TiB`（省略でバイト）を付ける（既定: 2GiB）。
    /// 超えたら最後に使った時刻の古いエントリから消す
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
    /// 使っているキャッシュの量を出す
    Info,
    /// 全エントリのartifactを調べる（何も変更しない）
    Verify,
    /// 全エントリとartifactを消す（スナップショットには影響しない）
    Clean,
}

#[derive(Subcommand)]
enum Command {
    /// エンジンを動かす子プロセス（ADR-097）。`analyze`が自分で起動する
    #[command(name = engine_process::COMMAND, hide = true)]
    EngineProcess,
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
        /// 集計単位（function、macro、record、variable、file、directory、module、repository、
        /// translation-unitのどれか1つ）。各行は常にscopeとビルド構成で分かれる
        #[arg(long, required = true, value_name = "LEVEL")]
        group_by: String,
        /// 集計するmetric ID
        #[arg(long, value_delimiter = ',', required = true, value_name = "ID[,...]")]
        metric: Vec<String>,
        /// 統計（sum、min、max、mean、median、p90、p95。median・p90・p95は最近順位）。
        /// 比率の指標は常にratio（分子の和/分母の和）だけを出す
        #[arg(long, value_delimiter = ',', default_value = "sum,min,max,mean")]
        stats: Vec<String>,
        /// ビルド構成ごとの値を持つ指標に、統計ごとの最大の構成を付ける
        #[arg(long)]
        worst_profile: bool,
        /// `[[modules]]`を持つlcm.toml（`--group-by module`のときだけ、必須）
        #[arg(long, value_name = "PATH")]
        config: Option<PathBuf>,
        /// 出力の形式（csvは行だけをRFC 4180で出す。警告はstderr。htmlは表・警告・要約を1つのHTML文書に出す）
        #[arg(long, value_enum, default_value = "json")]
        format: csv::TableFormat,
    },
    /// 変数か関数一つの変更の影響範囲を、根拠とともに一覧にする（解析は再実行しない）。たどるのは
    /// 1段だけ。行に出ないものがあり得る理由をlimitsに出す。usesの行は解析した時のソースのもので、
    /// usesのmacroがあれば、その行には変数の名前でなくマクロの名前が書かれている
    #[command(group = clap::ArgGroup::new("changed").required(true))]
    Impact {
        /// `lcm analyze --db`で保存したSQLiteファイル
        #[arg(long, value_name = "PATH")]
        db: PathBuf,
        /// 調べるスナップショットID（省略時はDBで最後に公開したもの）
        #[arg(long, value_name = "ID")]
        snapshot: Option<i64>,
        /// ファイルスコープの変数。それを参照する関数と初期化子を、参照する行（uses）とともに出す
        #[arg(long, group = "changed", value_name = "[FILE:]NAME")]
        variable: Option<String>,
        /// 関数。その関数を呼ぶ関数と、この関数が書く変数を参照するほかの関数・初期化子を、参照する行（uses）とともに出す
        #[arg(long, group = "changed", value_name = "[FILE:]NAME")]
        function: Option<String>,
        /// `[[modules]]`を持つlcm.toml（行にモジュールを付ける）
        #[arg(long, value_name = "PATH")]
        config: Option<PathBuf>,
        /// 出力の形式（csvは行だけをRFC 4180で出す。limitsはstderr。htmlは表・件数・limitsを1つのHTML文書に出す）
        #[arg(long, value_enum, default_value = "json")]
        format: csv::TableFormat,
    },
    /// ファイルスコープの変数を、減らすのに要る作業の種類（kind）で分け、件数・組・一覧を出す（解析は
    /// 再実行しない）。分類は候補で、変えて安全であることの証明ではない（アセンブリ、リンカスクリプト、
    /// 解析していない構成からの使用は見えない）
    Variables {
        /// `lcm analyze --db`で保存したSQLiteファイル
        #[arg(long, value_name = "PATH")]
        db: PathBuf,
        /// 調べるスナップショットID（省略時はDBで最後に公開したもの）
        #[arg(long, value_name = "ID")]
        snapshot: Option<i64>,
        /// 比べる前のスナップショットID。新しい変数、分類の変わった変数、なくなった変数が分かる
        #[arg(long, value_name = "ID")]
        base: Option<i64>,
        /// 式・スキーマの版が違っても、警告を付けて比べる
        #[arg(long, requires = "base")]
        allow_incompatible: bool,
        /// `[[modules]]`を持つlcm.toml（モジュールごとの件数を出し、行にモジュールを付ける）
        #[arg(long, value_name = "PATH")]
        config: Option<PathBuf>,
        /// この分類の変数の行だけを出す（繰り返せる。件数と組は全体のまま）: constant、
        /// multiple_writer_files、undetermined、unreferenced、never_written、never_read、
        /// single_function、file_private、single_file、single_writer_file、writer_unknown
        #[arg(long, value_name = "KIND", value_parser = variables_command::kind)]
        kind: Vec<lcm_core::VariableKind>,
        /// 出力の形式（csvは変数の行だけをRFC 4180で出す。htmlは件数・組・変数の表を1つのHTML文書に出す）
        #[arg(long, value_enum, default_value = "json")]
        format: csv::TableFormat,
    },
    /// 同じDBの二つのスナップショットを比べ、変わった値と追加・削除を出す（解析は再実行しない）
    Compare {
        /// `lcm analyze --db`で保存したSQLiteファイル
        #[arg(long, value_name = "PATH")]
        db: PathBuf,
        /// 比較元（変更前）のスナップショットID
        #[arg(long, value_name = "ID")]
        base: i64,
        /// 比較先（変更後）のスナップショットID
        #[arg(long, value_name = "ID")]
        head: i64,
        /// 比べるmetric ID（省略時はすべて）
        #[arg(long, value_delimiter = ',', value_name = "ID[,...]")]
        metric: Vec<String>,
        /// 式・スキーマの版が違っても、警告を付けて比べる
        #[arg(long)]
        allow_incompatible: bool,
        /// 出力の形式（csvは行だけをRFC 4180で出す。警告はstderr。htmlは表・警告・要約を1つのHTML文書に出す）
        #[arg(long, value_enum, default_value = "json")]
        format: csv::TableFormat,
    },
    /// 保存済みスナップショットの値を、設定ファイルの閾値で検査する（解析は再実行しない）。
    /// 失敗に数える違反が一つでもあれば終了30
    Gate {
        /// `lcm analyze --db`で保存したSQLiteファイル
        #[arg(long, value_name = "PATH")]
        db: PathBuf,
        /// `[[gate.rules]]`と`[[gate.exceptions]]`を持つlcm.toml
        #[arg(long, value_name = "PATH")]
        config: PathBuf,
        /// 検査するスナップショットID（省略時はDBで最後に公開したもの）
        #[arg(long, value_name = "ID")]
        snapshot: Option<i64>,
        /// このスナップショットと比べ、新しい違反と悪化した違反だけを失敗に数える
        #[arg(long, value_name = "ID")]
        base: Option<i64>,
        /// 式・スキーマの版が違っても、警告を付けて比べる（--baseのとき）
        #[arg(long, requires = "base")]
        allow_incompatible: bool,
        /// 出力の形式（csvは違反の行だけをRFC 4180で、htmlは表・警告・規則ごとの集計を1つのHTML文書で出す。警告はstderr（csv）または文書内（html））
        #[arg(long, value_enum, default_value = "json")]
        format: gate::Format,
    },
    /// 保存済みスナップショットのfinding（ADR-069）を一覧・集計し、`--config`の`[rules] fail_on`で
    /// 判定する（解析は再実行しない）。失敗に数えるfindingが一つでもあれば終了30
    Findings {
        /// `lcm analyze --db`で保存したSQLiteファイル
        #[arg(long, value_name = "PATH")]
        db: PathBuf,
        /// `[rules] fail_on`を持つlcm.toml（なければ何も失敗に数えない）
        #[arg(long, value_name = "PATH")]
        config: Option<PathBuf>,
        /// 読むスナップショットID（省略時はDBで最後に公開したもの）
        #[arg(long, value_name = "ID")]
        snapshot: Option<i64>,
        /// このスナップショットと比べ、足したfindingだけを`new`とし、それだけを失敗に数える
        #[arg(long, value_name = "ID")]
        base: Option<i64>,
        /// 規則の版・スキーマの版が違っても、警告を付けて比べる（--baseのとき）
        #[arg(long, requires = "base")]
        allow_incompatible: bool,
        /// 出力の形式（sarifはSARIF 2.1.0のログ。csvはfindingの行だけをRFC 4180で、htmlは表・警告・集計を1つのHTML文書で出す）
        #[arg(long, value_enum, default_value = "json")]
        format: gate::Format,
    },
    /// 二つのスナップショットで、struct/unionの配置が変わったかを調べる（解析は再実行しない）。
    /// 値の意味や、手で組み立てたバイト列は見えない。「互換である」とは言わない
    Layout {
        /// `lcm analyze --db`で保存したSQLiteファイル
        #[arg(long, value_name = "PATH")]
        db: PathBuf,
        /// 比較元のスナップショットID。製品に入っている版にする
        #[arg(long, value_name = "ID")]
        base: i64,
        /// 比較先のスナップショットID
        #[arg(long, value_name = "ID")]
        head: i64,
        /// 調べる型（タグかtypedefの名前。複数可）。省略すると名前のあるstruct/unionの全部
        #[arg(long = "type", value_name = "[FILE:]NAME")]
        types: Vec<String>,
        /// `[persistent]`を持つlcm.toml。その`types`を比べて判定し、除外のない`extended`・
        /// `changed`・`removed`・`undecided`があれば終了コード30。`--type`とは併用できない
        #[arg(long, value_name = "PATH", conflicts_with = "types")]
        config: Option<PathBuf>,
        /// スキーマの版が違っても、警告を付けて比べる
        #[arg(long)]
        allow_incompatible: bool,
        /// 出力の形式（csvは行だけをRFC 4180で出す。警告はstderr。htmlは表・警告・要約を1つのHTML文書に出す）
        #[arg(long, value_enum, default_value = "json")]
        format: csv::TableFormat,
    },
    /// 翻訳単位のキャッシュ（ADR-056）を調べる・消す。スナップショットの`--db`とは別のもの
    Cache {
        #[arg(value_enum)]
        action: CacheAction,
        #[command(flatten)]
        cache: CacheArgs,
    },
    /// ソースファイルを解析し、スナップショットをJSONで出力する
    Analyze {
        /// 出力のパスの基準ディレクトリ（既定: カレントディレクトリ）。引数のファイルは、この指定に
        /// よらず現在のディレクトリからたどる
        #[arg(long)]
        root: Option<PathBuf>,
        /// UTF-8の入力文書（1行につきroot相対ファイル名1件）
        #[arg(long)]
        source_list: Option<PathBuf>,
        /// 設定ファイル（既定: --root直下のlcm.toml、あれば）。CLIで同じ項目を指定したらCLIが優先し、
        /// 項目ごとに丸ごと置き換える。--source-listでは[[profiles]]を使わない
        #[arg(long, value_name = "PATH")]
        config: Option<PathBuf>,
        /// スナップショットを追加保存するSQLiteファイル（なければ作る）
        #[arg(long, value_name = "PATH")]
        db: Option<PathBuf>,
        /// entityごとのレコードを省き、値と診断の件数だけを出力する（ADR-088）。保存するスナップショットと
        /// 終了コードは付けないときと同じ
        #[arg(long, requires = "db")]
        summary: bool,
        /// ビルド構成を与えるcompile_commands.json（複数可）。NAMEの既定は親ディレクトリ名
        #[arg(long, value_name = "[NAME=]PATH")]
        compile_commands: Vec<String>,
        /// システムヘッダーの場所（複数可）。NAMEを付けるとその構成だけ、付けなければ全構成に適用
        #[arg(long, value_name = "[NAME=]DIR")]
        system_include: Vec<String>,
        /// 構成のスタック使用量（`-fstack-usage`の`.su`）があるディレクトリ（複数可）。その下の`*.su`をすべて読む
        /// （ADR-074）。指定した構成の設定の`stack_usage`を置き換える
        #[arg(long, value_name = "NAME=DIR")]
        stack_usage: Vec<String>,
        /// 構成のカバレッジ（LCOVのトレースファイル）があるディレクトリ（複数可）。その下の`*.info`を
        /// すべて読む（ADR-077）。指定した構成の設定の`coverage`を置き換える
        #[arg(long, value_name = "NAME=DIR")]
        coverage: Vec<String>,
        /// 構成に取り込む外部ツールの検出（SARIF 2.1.0）があるディレクトリ（複数可）。STANDARDは利用者が付ける
        /// 規格の名前（取り込んだfindingの`rule.standard`）。その下の`*.sarif`をすべて読む（ADR-076）。
        /// 指定した構成の設定の`sarif`を置き換える
        #[arg(long, value_name = "NAME=STANDARD=DIR")]
        sarif: Vec<String>,
        /// 構成のリンク後のELF（複数可）。`TEXT_SIZE`・`DATA_SIZE`・`BSS_SIZE`・`BINARY_SIZE`を出す（ADR-079）。
        /// 指定した構成の設定の`artifacts`を置き換える
        #[arg(long, value_name = "NAME=FILE")]
        artifact: Vec<String>,
        /// 関数ごとにビルド構成をまたぐ統計（E_MAX、E_MIN、E_AVERAGE等）も出す
        #[arg(long)]
        profile_stats: bool,
        /// not_availableまたはunknownの値が一つでもあれば、公開・出力せず終了30にする
        #[arg(long)]
        require_complete: bool,
        /// 同時に走らせるジョブ（翻訳単位×ビルド構成、構成なしならファイル）の数。
        /// 結果はこの値に依らない
        #[arg(long, value_name = "N", default_value_t = DEFAULT_JOBS)]
        jobs: NonZeroUsize,
        // Boxed so this variant stays near the size of the others (Windows paths are
        // larger, where clippy's `large_enum_variant` otherwise fails).
        #[command(flatten)]
        cache: Box<CacheArgs>,
        /// キャッシュを読みも書きもせず、すべて解析する（値・可用性・診断はキャッシュありと同じ）
        #[arg(long, conflicts_with_all = ["cache_dir", "cache_max_size"])]
        no_cache: bool,
        /// すべての翻訳単位を解析し直し、キャッシュが返すはずだった結果と比べる。違えば
        /// verification_mismatchで終了31（キャッシュの結果はエンジンの結果に置き換える）
        #[arg(long, conflicts_with = "no_cache")]
        cache_verify: bool,
        /// 解析するファイル（指定順に出力する）。省略時は--compile-commandsの全ファイル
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
            config,
            format,
        } => {
            let changed = match (&variable, &function) {
                (Some(variable), _) => impact::Changed::Variable(variable),
                (None, Some(function)) => impact::Changed::Function(function),
                (None, None) => unreachable!("one of the group `changed` is required"),
            };
            let impact = impact::prepare(&db, snapshot, changed, config.as_deref())?;
            Ok(match format {
                csv::TableFormat::Json => print_envelope("impact", &impact, &[], true),
                csv::TableFormat::Csv => write_csv(
                    &impact::columns(),
                    &impact::stderr_warnings(&impact),
                    0,
                    |visit| impact::each_row(&impact, visit),
                ),
                csv::TableFormat::Html => write_html(
                    &impact::columns(),
                    &impact::html_document(&impact),
                    0,
                    |visit| impact::each_html_row(&impact, visit),
                ),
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
