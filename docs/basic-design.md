# 基本設計書

文書番号: LCM-DES-001
状態: Draft

## 1. システム構成

```text
[CLI / CI]
    |
    v
[Rust application]
    |-- BuildProfile
    |-- Analysis command
    |-- JSON / SARIF output
    |-- SQLite history
    |
    | C ABI
    v
[C++ analysis engine]
    |-- compile_commands / profile
    |-- LibTooling / Clang AST
    |-- PPCallbacks / SourceManager
    |-- S/P/E/D calculation
    `-- macro/source resolution
```

## 2. ワークスペース構成

```text
legacy-c-metrics/
  Cargo.toml
  crates/
    core/
    cli/
    cpp-bridge/
    storage/
    report/
  cpp/
    CMakeLists.txt
    include/
    src/
      build_profile.cpp
      source_index.cpp
      preprocessor.cpp
      effective_ast.cpp
      metrics.cpp
      ffi.cpp
  schemas/
  tests/
  docs/
```

## 3. Rustクレート

### core

解析結果と設定のスキーマを保持する。

- `BuildProfile`
- `SourceLocation`
- `SourceRange`
- `FunctionRecord`
- `SourceMetrics`
- `PreprocessorMetrics`
- `EffectiveMetrics`
- `AnalysisSnapshot`

Clang固有型をこのクレートに直接持ち込まない。

### cli

- 引数解析
- 設定ロード
- Rust/C++境界呼び出し
- 並列解析制御
- 終了コード判定

### cpp-bridge

C ABIでC++解析エンジンを呼び出す。

### storage

SQLiteへスナップショットを保存する。

```sql
snapshot
build_profile
source_file
function_record
source_metrics
preprocessor_metrics
effective_metrics
macro_resolution
```

### report

JSON、CSV、SARIF、HTMLへ変換する。

## 4. C++解析エンジン

### build_profile

ビルド構成を正規化する。

- 解析ディレクトリ
- コンパイルコマンド
- includeパス
- プリプロセッサ定義
- ターゲットトリプル
- コンパイラモード

### source_index

展開前ソースを解析する。

- Lexerまたは展開前トークン列
- 関数境界
- 制御構造
- LOC
- コメント
- マクロ呼び出し

展開後ASTをS-complexityへ直接加算しない。

### preprocessor

Clang `PPCallbacks`と`SourceManager`を使用する。

- マクロ定義・展開
- マクロ展開元・展開先対応
- `#if/#ifdef/#ifndef/#elif`
- 展開ネスト深度
- 未解決展開

対応不能箇所は推定せず、`unresolved_expansion_count`へ記録する。

### effective_ast

ビルド構成ごとに展開後ASTを構築する。

ASTノードは次のカテゴリへ分類する。

- native
- macro
- conditional

分類は同じソース範囲をもつノードへトラッキング情報を付与する。

### metrics

メトリクス式を集約する。

```text
S-complexity
P-complexity
E-complexity
D-complexity
Cognitive complexity
Nesting depth
LOC
Macro expansion ratio
```

メトリクス計算はカタログ上のメトリクスIDをキーとして登録する。
各計算器は次のインターフェースを持つ。

```text
MetricId
Scope (S/P/M/E/D/I/C/EMB/EXT)
RequiredEvidence
Input
Output
FormulaVersion
Uncertainty
```

未実装メトリクスはレジストリに登録せず、品質プロファイルから参照されてもエラーではなく
`unsupported`として扱う。算出可能なメトリクスのみスナップショットへ保存する。

### source_metrics

展開前ソース指標を責務とする。

- LOC・コメント・関数境界
- S-complexity・ネスト
- 認知複雑度
- ポインタ参照・グローバル参照
- 関数引数・ローカル変数

展開後ASTから得た制御構造を、ソース指標へ暗黙的に加算しない。

### preprocessor_metrics

プリプロセッサ指標を責務とする。

- P-complexity
- 条件ディレクティブ
- マクロ定義・参照
- 展開サイズ・ネスト
- マクロ副作用疑い
- 展開追跡率

副作用疑いは定義的な診断ではなく、追加の静的診断としてヒューリスティック名を付ける。

### dependency_metrics

includeとシンボル依存を責務とする。

- includeファンイン・ファンアウト
- include循環
- モジュール循環
- 外部シンボル
- ヘッダー・データ・制御・マクロ結合

解析対象に含まれないヘッダーは依存グラフへノードを作るが、メトリクス算出証跡へ
`not_analyzed`を記録する。

### embedded_metrics

組み込み固有のソース指標を責務とする。

- ISR属性・割込みハンドラ
- volatile・レジスタ・ビットフィールド・ビット演算
- 固定幅型比率
- heap API・再帰・ブロッキング呼び出し
- 禁止APIと規格診断

ISR判定はコンパイラ属性、ターゲット設定、品質プロファイルの優先順で行う。
判定根拠を記録し、推測だけでISR扱いしない。

### external_evidence

コンパイラ・リンカ・実行時証跡を統合する。

- コンパイラスタック使用量
- リンカマップ
- コールグラフ
- バイナリセクション
- gcov等のカバレッジ
- 実行時メモリ測定

証跡がない指標は生成しないか、推定であることを明示する。

## 5. Rust/C++ C ABI

FFIは不変のバージョン付きC ABIとする。

```c
typedef struct lcm_status {
    int32_t code;
    const char *message;
} lcm_status;

lcm_status lcm_analyze(
    const char *profile_json,
    const char *sources_json,
    char **result_json
);

void lcm_free_string(char *value);
```

大量の個別FFI呼び出しを避け、解析完了後に1スナップショットまたはファイル単位でJSONを返す。

Rust側はC文字列を検証し、所有権を返却後に解放する。

## 6. データモデル

関数レベルの代表構造は次の通り。

```json
{
  "source": "src/control.c",
  "name": "control_update",
  "source_range": {
    "start": [142, 1],
    "end": [210, 1]
  },
  "source": {
    "loc": 68,
    "complexity": 8,
    "cognitive": 11,
    "nesting": 3
  },
  "preprocessor": {
    "complexity": 2,
    "branch_count": 3,
    "max_depth": 2
  },
  "effective": [
    {
      "profile": "target-a",
      "complexity": 11,
      "native": 8,
      "macro": 3,
      "conditional": 0
    }
  ],
  "macro_resolutions": {
    "resolved": 12,
    "unresolved": 1
  }
}
```

フィールド名は初期実装と互換性維持のため、バージョン付きスキーマとして管理する。

スキーマはスコープごとに分離する。

```text
SourceMetric {
  metric_id
  scope
  value
  formula_version
  source_range
  evidence
}

PreprocessorMetric {
  metric_id
  scope
  value
  source_range
  macro_resolution
  uncertainty
}

EffectiveMetric {
  metric_id
  build_profile_id
  value
  native_value
  macro_value
  conditional_value
}

Evidence {
  kind
  tool
  tool_version
  input_hash
  measured_or_estimated
  unavailable_reason
}
```

SQLiteには通常メトリクスを正規化して保存する。

```sql
metric_catalog(
  metric_id,
  scope,
  unit,
  formula_version,
  availability
)

metric_value(
  snapshot_id,
  function_id,
  build_profile_id,
  metric_id,
  value,
  uncertainty,
  evidence_json
)
```

スキーマのメジャーバージョンをスナップショットに記録し、異なる式バージョンの値を直接比較しない。

## 7. 解析フロー

1. Rust CLIが設定と対象ファイルを受け取る
2. Rustがビルドプロファイルを正規化する
3. C++が展開前ソース解析を行う
4. C++がプリプロセッサ構造とマクロ対応を抽出する
5. プロファイルごとに展開後ASTを解析する
6. C++がS/P/E/Dと派生メトリクスを算出する
7. Rustがスキーマへ変換する
8. SQLiteへ保存し、レポートへ出力する

## 8. 並列実行

- Rustがソースファイル単位の解析ジョブを管理する
- ビルドプロファイルごとの解析は独立ジョブとする
- 同じソースへ同時書き込みを行わない
- 結果をスナップショット単位で原子的に保存する

## 9. エラー処理

次を識別する。

| エラー | 重要度 |
|---|---|
| ソース構文エラー | Error |
| プロファイル未解決 | Error |
| includeパス不在 | WarningまたはError |
| マクロ展開追跡不能 | Warning |
| コンパイラ固有構文未対応 | Warning |
| 解析結果のスキーマ不一致 | Error |

解析不能箇所を推定値で埋めず、警告と未解決件数を保持する。

## 10. AIの位置付け

AIクレートは解析結果のみを入力として文章を生成する。

許可:

- 異常関数の説明
- 変更差分の要約
- 閾値提案
- レポート文章生成

禁止:

- S/P/E/D算出
- マクロ展開対応
- AST分類
- プリプロセッサ分岐計数
- ソース位置推定

## 11. 初期段階

初期リリースは次を対象とする。

- 機能要件 FR-001からFR-008
- JSON出力
- SQLite保存
- `compile_commands.json`
- 関数単位のS/P/E/D
- マクロ展開追跡と未解決件数

履歴比較、SARIF、HTML、AI連携は後続フェーズとする。

## 12. メトリクス実装フェーズ

### P1: 展開前・プリプロセッサ・展開後の基礎

- LOC、BLOC、CLOC、SLOC
- S-complexity、P-complexity、E-complexity、D-complexity
- 関数・分岐・ループ・ネスト
- マクロ定義・展開・展開追跡
- `compile_commands.json`
- JSON、SQLite

### P2: 保守性・依存・履歴

- 認知複雑度
- Halstead量、保守性指数
- ファンイン・ファンアウト
- include依存・循環
- マクロ品質
- スナップショット比較
- SARIF、CSV、HTML

### P3: 組み込み固有解析

- ISR属性・ISR複雑度
- volatile・レジスタ・ビットフィールド
- 固定幅型・heap・再帰・ブロッキングAPI
- 禁止API
- Clang CFGベースの未初期化・境界候補
- 規格別診断プラグイン

### P4: 外部証跡統合

- コンパイラスタック情報
- コールグラフ・コールチェーン
- リンカマップ・セクションサイズ
- gcov等のカバレッジ
- 実行時メモリ・スタック測定

P4メトリクスは証跡フォーマットごとのアダプターで取り込み、推定値と測定値を分離する。

## 13. 差別化設計モジュール

### Evidence Ledger

全メトリクス値はEvidence Ledgerへ証拠を記録する。

```text
evidence_id
metric_id
scope
formula_version
profile_id
source_range
tool
tool_version
input_hash
measured_or_estimated
unresolved_reason
```

Evidence Ledgerは、値の再計算とスナップショット監査を可能にする。
証拠がない値は推定値へ変換せず、unknownまたはunresolvedとして保持する。

### Build Variant Matrix

ビルド構成ごとの解析結果はVariant Matrixへ格納する。

```text
variant_id
target_triple
compiler
command_hash
define_set_hash
include_set_hash
S_record
P_record
E_record
D_record
```

Variant MatrixはE-range、D-range、worst-profileを計算し、
構成間差分を単一複雑度へ潰さない。

### Macro Provenance Graph

マクロ展開の対応関係を有向グラフとして保持する。

```text
macro_definition -> macro_expansion -> generated_token -> AST_node
```

展開元を追跡できない辺は推定しない。
グラフにはresolved/unresolved件数とカバレッジを保持する。

### Compatibility Gate

スナップショット比較前に次の互換性を検証する。

- schema_version
- catalog_version
- formula_version
- counting_profile_id
- build_profile正規化方式
- tool_version

互換性がない場合は比較を拒否するか、明示的な警告付き比較を選択する。

### External Evidence Adapters

既存ツールを置換せず、次の証拠を統合する。

```text
clang_diagnostics
misra_plugin
cert_plugin
linker_map
call_graph
coverage
runtime_measurement
sarif_import
```

各アダプターはEvidence Ledger共通スキーマへ変換する。
