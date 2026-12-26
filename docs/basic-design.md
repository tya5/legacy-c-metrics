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

リポジトリ・クレート・C++コンポーネントの構成と依存方向は[パッケージ構成](package-architecture.md)を規範とする。
本書はその各パッケージの責務と処理の流れを記述する。

```text
Rust (crates/lcm-*)
  lcm-cli          引数解析、設定ロード、並列解析制御、終了コード
  lcm-config       lcm.toml、品質・計数プロファイル
  lcm-cpp-bridge   C ABI呼び出し
  lcm-capability   能力判定と部分解析
  lcm-aggregate    グルーピング・集約
  lcm-diff         差分解析
  lcm-evidence     外部証跡アダプター（P4）
  lcm-cache        永続stage cache
  lcm-storage      SQLite
  lcm-report       JSON/CSV/SARIF/HTML
  lcm-core         スキーマ型
       |
      C ABI
       |
C++ (cpp/src/*)
  build_profile / source_index / preprocessor / effective_ast /
  metrics / dependencies / embedded / ffi
```

host対応は次のネイティブビルドを対象とする。

```text
Windows x86_64
Linux x86_64
macOS x86_64
macOS arm64
```

OS固有処理はRust CLI/packaging adapterに閉じ込め、解析スキーマとClang分析契約は共通にする。
商用compilerを実行するOS依存adapterは実装せず、コマンド引数の正規化と診断だけを共通処理する。

## 3. Rustクレート

### lcm-core

解析結果と設定のスキーマを保持する。

- `BuildProfile`
- `SourceLocation`
- `SourceRange`
- `FunctionRecord`
- `MetricDefinition`（カタログ）
- `MetricValue`
- `Evidence`
- `AnalysisSnapshot`

Clang固有型をこのクレートに直接持ち込まない。

### lcm-cli

- 引数解析
- 設定ロード
- Rust/C++境界呼び出し
- 並列解析制御
- 終了コード判定

### lcm-cpp-bridge

C ABIでC++解析エンジンを呼び出す。

### lcm-config

`lcm.toml`、品質プロファイル、計数プロファイル、モジュール規則を読み込む。

### lcm-diff

差分入力の正規化、ベーススナップショット照合、影響範囲計画、base/head照合を行う（§14）。

### lcm-storage

SQLiteへスナップショットとEvidence Ledgerを保存する。テーブルは§6に従う。

```sql
snapshot
build_profile
source_file
function_record
metric_catalog
metric_value
metric_aggregate
macro_resolution
evidence
```

### lcm-report

JSON、CSV、SARIF、HTMLへ変換する。

### lcm-aggregate

責務:

- 関数/ファイル/ディレクトリ/モジュール/リポジトリの階層集約
- ビルド構成とS/P/E/Dを独立した次元として保持
- metric catalogに登録されたaggregation policyの適用
- 比率の分子・分母による再計算
- header source-owner / translation-unitビューの分離
- pivot可能なJSON/CSV/SQLite出力

集約器は個別メトリクス値を直接解釈せず、カタログの集約ポリシーを参照する。

### lcm-capability

責務:

- 入力ファイル・profile・利用可能evidenceの能力判定
- metric単位の依存判定
- 解析可能範囲の計画と部分実行
- `analysis_status`/`availability`/`unavailable_reason`の設定
- `--require-complete`時の終了判定

依存モデル:

```text
MetricSpec -> RequiredCapabilities -> AvailableInputs -> MetricAvailability
```

例:

```text
S_COMPLEXITY:
  requires source_file + directive_aware_scanner
E_COMPLEXITY:
  requires build_profile + clang_frontend + required_headers + target
STACK_ALLOCATION_MEASURED:
  requires runtime_measurement_evidence
```

欠落したE依存があってもS/P解析は継続する。
商用compilerを実行せず、Clang profileへ安全に変換できないcompile commandはunsupported診断にする。
ソースからbuild defineやprofileを推測しない。

### lcm-evidence

コンパイラ・リンカ・実行時の外部証跡を取り込む（P4、ADR-011）。

- コンパイラスタック使用量
- リンカマップ
- コールグラフ
- バイナリセクション
- gcov等のカバレッジ
- 実行時メモリ測定
- SARIF import

証跡がない指標は生成しないか、推定であることを明示する。
Clang診断はC++エンジンが解析中に取得し、解析結果JSONの証跡として返す。

## 4. C++解析エンジン

### build_profile

Rustが選択・伝送した構成を受け取り、Clang向けに検証・正規化する。

- 解析ディレクトリ
- コンパイルコマンド
- includeパス
- プリプロセッサ定義
- ターゲットトリプル
- コンパイラモード
- 欠落したprofile情報とunsupported flagの診断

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

対応不能箇所は推定せず、`M_UNRESOLVED_EXPANSION_COUNT`へ記録する。

### effective_ast

ビルド構成ごとに展開後ASTを構築する。

AST判定点は起源と有効化理由を直交属性で分類する。

- spelling origin: `source_file` / `macro_replacement` / `builtin_or_generated` / `unresolved`
- activation: `unconditional` / `selected_conditional_arm` / `condition_unknown`

activationをEの加算カテゴリに使わず、各AST判定点をE合計へ一度だけ加える。

### metrics

メトリクス式を計算する。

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

未実装メトリクス（カタログ上`catalog_status=planned`）はレジストリに登録せず、品質プロファイルから参照されてもエラーではなく
`unsupported`として扱う。カタログに存在しないmetric IDはエラーとする。算出可能なメトリクスのみスナップショットへ保存する。

スコープ別の責務は次の通り。

#### 展開前ソース指標

- LOC・コメント・関数境界
- S-complexity・ネスト
- 認知複雑度
- ポインタ参照・グローバル参照
- 関数引数・ローカル変数

展開後ASTから得た制御構造を、ソース指標へ暗黙的に加算しない。

#### プリプロセッサ指標

- P-complexity
- 条件ディレクティブ
- マクロ定義・参照
- 展開サイズ・ネスト
- マクロ副作用疑い
- 展開追跡率

副作用疑いは定義的な診断ではなく、追加の静的診断としてヒューリスティック名を付ける。

### dependencies

includeとシンボル依存を責務とする。

- includeファンイン・ファンアウト
- include循環
- モジュール循環
- 外部シンボル
- ヘッダー・データ・制御・マクロ結合

解析対象に含まれないヘッダーは依存グラフへノードを作るが、メトリクス算出証跡へ
`not_analyzed`を記録する。

### embedded

組み込み固有のソース指標を責務とする。

- ISR属性・割込みハンドラ
- volatile・レジスタ・ビットフィールド・ビット演算
- 固定幅型比率
- heap API・再帰・ブロッキング呼び出し
- 禁止APIと規格診断

ISR判定はコンパイラ属性、ターゲット設定、品質プロファイルの優先順で行う。
判定根拠を記録し、推測だけでISR扱いしない。

## 5. Rust/C++ C ABI

C ABIは[設計決定記録](decisions.md) ADR-010に従う。

```c
#define LCM_ABI_VERSION 1u

typedef struct lcm_status {
    int32_t code;
    const char *message;
} lcm_status;

uint32_t lcm_abi_version(void);

lcm_status lcm_analyze_file(
    const char *request_json,
    char **result_json
);

void lcm_free_string(char *value);
```

1回の呼び出しは1翻訳単位（1ソースファイル × 1ビルドプロファイル、またはprofileなしのsource-only解析）を解析し、
そのファイルの全メトリクスと診断をJSONで返す。大量の個別FFI呼び出しを避ける。
並列化はRustがファイル・profile単位のジョブとして行う。

Rust側はC文字列を検証し、`result_json`の所有権を`lcm_free_string`で返却する。
`lcm_status.message`は静的寿命の文字列とし、解放しない。詳細な診断は`result_json`に含める。

## 6. データモデル

スナップショットのJSON出力は次の形とする（`lcm analyze`の封筒の`result`。ファイル値は抜粋）。
スナップショットの版は`result.snapshot_schema_version`で判別する（現在の版は`schemas/snapshot.schema.json`が定める）。
封筒の`lcm_output_version`は1のままとする。

```json
{
  "snapshot_schema_version": 3,
  "tool": {"lcm_version": "0.1.0", "engine_abi_version": 1, "clang_version": "18.1.8"},
  "files": [
    {
      "path": "src/control.c",
      "input_hash": "sha256:...",
      "analysis_status": "complete",
      "values": [
        {"metric_id": "SLOC", "scope": "S", "entity_kind": "file", "entity_id": "src/control.c",
         "build_profile_id": null, "value": 120, "formula_version": "SLOC/v1",
         "availability": "available", "unavailable_reason": null}
      ],
      "functions": [
        {
          "id": "[\"src/control.c\",[142,1],\"void control_update(void)\",[]]",
          "name": "control_update",
          "source_range": {"start": [142, 1], "end": [210, 1]},
          "values": [
            {"metric_id": "FUNCTION_LOC", "scope": "S", "entity_kind": "function",
             "entity_id": "[\"src/control.c\",[142,1],\"void control_update(void)\",[]]",
             "build_profile_id": null, "value": 69, "formula_version": "FUNCTION_LOC/v1",
             "availability": "available", "unavailable_reason": null},
            {"metric_id": "S_COMPLEXITY", "scope": "S", "entity_kind": "function",
             "entity_id": "[\"src/control.c\",[142,1],\"void control_update(void)\",[]]",
             "build_profile_id": null, "value": 8, "formula_version": "LCM-BC-v1",
             "availability": "available", "unavailable_reason": null}
          ]
        }
      ]
    }
  ]
}
```

- `path`はルートからの相対パス（POSIX区切り）。`input_hash`は入力ファイル内容のSHA-256。
- 展開前・プリプロセッサ・展開後の分離は各値の`scope`と`build_profile_id`で表す（README 原則2・3）。同じmetric IDでもprofileごとに別の値になる。
- `values`には`catalog_status=implemented`のmetricだけを出す（FR-011）。範囲を確定した各関数には`FUNCTION_LOC`と`S_COMPLEXITY`を1件ずつ出す。関数の範囲が確定しなければ診断だけを出す。
- 値がavailableでないmetricは`value`をnullにし、`availability`と`unavailable_reason`で理由を示す。0で代用しない。

エンジンの結果では各関数がS系の値（`s_complexity`ほか）を持つ。Sの診断は共通結果に置き、構成付き解析（`profile`）の状態には反映しない。

値レコードはスコープに依存しない一つの型とする。スコープはmetric IDのカタログ定義と`scope`フィールドで区別し、
E起源内訳（E_SOURCE等）は独立したmetric IDとして保持する（サブフィールドにしない）。

```text
MetricValue {
  metric_id
  scope
  entity_kind        # function / file / macro / translation_unit / repository
  entity_id
  build_profile_id   # E/Dおよびprofile依存M/P値では必須、S値ではnull
  value              # availability=available の場合のみ
  numerator          # ratioのみ
  denominator        # ratioのみ
  formula_version
  source_range
  analysis_status
  availability
  unavailable_reason
  evidence_id
}

Evidence {
  evidence_id
  kind
  tool
  tool_version
  input_hash
  measured_or_estimated
  unavailable_reason
}
```

SQLiteには値を正規化して保存する。

```sql
metric_catalog(
  metric_id,
  scope,
  unit,
  formula_version,
  catalog_status
)

metric_value(
  snapshot_id,
  entity_kind,
  entity_id,
  build_profile_id,
  metric_id,
  value,
  numerator,
  denominator,
  formula_version,
  analysis_status,
  availability,
  unavailable_reason,
  evidence_id
)

metric_aggregate(
  snapshot_id,
  group_dimension,
  group_key,
  build_profile_id,
  scope,
  metric_id,
  statistic,
  value,
  numerator,
  denominator,
  entity_count,
  evidence_json
)
```

スキーマのメジャーバージョンをスナップショットに記録し、異なる式バージョンの値を直接比較しない。

## 7. 解析フロー

1. Rust CLIが設定と対象ファイルを受け取る
2. Rustがビルドプロファイルを選択・伝送し、C++のbuild_profileがClang向けに検証・正規化する
3. C++が展開前ソース解析を行う
4. C++がプリプロセッサ構造とマクロ対応を抽出する
5. プロファイルごとに展開後ASTを解析する
6. C++がS/P/E/Dと派生メトリクスを算出する
7. Rustが翻訳単位の結果をスキーマへ変換し、解析済みレコードをSQLiteへ順次書き込む
8. スナップショットを原子的に確定し、確定結果を安定順で読み出してレポートへ出力する（§8、ADR-015）

## 8. 大規模入力・並列実行・スナップショット確定

[ADR-015](decisions.md)に従う。100万物理LOCの合否判定は[テスト戦略 §8](testing.md#8-大規模ベンチマーク)に従う。

1. **入力:** Rust CLIは全パスをコマンドライン引数に列挙せず指定できる入力を正規化し、同じ解析計画へ渡す。相対パスへの正規化、対象範囲と除外の適用後に入力順を確定し、ジョブ完了順で入力順を変えない。
2. **実行:** Rustはsource-onlyならファイルごと、profile解析なら翻訳単位・ビルド構成ごとに独立したジョブを管理する。C ABIは1ジョブ1呼び出し。エンジンは入力ソースへ書き込まず、ASTやトークン列を次の翻訳単位まで保持しない。
3. **上限:** 実行中ジョブと保存待ちの結果に別々の上限を設け、保存待ち上限に達したら投入を抑える。保存側は入力順を待たず到着済み結果を処理する。次の結果を待つために完了済み結果を全件滞留させない。並列度の既定値はC++のピークメモリを含む実測で決める。
4. **保存:** `lcm-storage`は順不同で到着する結果を安定順に読み出せるキーとともにSQLiteへ順次保存する。全ジョブの成否・可用性・`--require-complete`ゲートを確定してから、一つの`complete`または許容された`partial`スナップショットを原子的に公開する。ゲート未達時は部分スナップショットを公開・出力せず、終了30のエラー封筒を返す。解析可能な範囲を確定した`partial`とは別に、途中で中止・失敗した未確定データは公開しない。
5. **出力:** `lcm-report`は確定結果を入力順と安定した構成・レコード順で読み出し、JSON封筒を逐次エンコードする。結果全体の配列やJSON木をメモリ上に作り直さない。stdoutの書き込みが失敗した場合は第二の封筒を出さず終了40とする。既に確定済みのスナップショットは取り消さない。`--summary`や`--metric`は読み出し側の出力量を制御し、スナップショットの保存範囲は変えない。

## 9. エラー処理

次を識別する。

| 事象 | 扱い |
|---|---|
| ソース構文エラー、include不足、非対応の拡張 | 影響範囲に診断を付け、独立して解析できる範囲は継続する |
| ビルドプロファイルがない | 構成を与えない解析（`--compile-commands`なし）は、構成なしで測る値（S/P等）だけを出し、構成で測る値は出さない（どれが構成を要るかはカタログの`build_profile_required`で分かる、Issue #73）。構成を与えた解析で、あるファイルがその構成のdatabaseにない場合は、そのファイルの構成で測る値を`not_available/missing_build_profile`とする |
| マクロ展開追跡不能 | 影響する値に未解決理由を保持する |
| 不正な入力・設定や、解析結果のスキーマ不一致 | CLIのエラー契約に従う |

解析不能箇所を推定値で埋めず、診断と未解決件数を保持する。
profileやmetric単位の非対応は、通常は`partial`結果として保存して終了0とする。`--require-complete`で必須条件が未達なら公開・出力の確定前に終了30とし、部分結果を公開・出力しない。
致命的な入力・解析・保存エラーは[CLI終了コード](agent-integration.md#23-終了コード)に従い、部分解析とは区別する。

## 10. AIの位置付け

製品にAIクレートやLLM API呼び出しは置かない。製品外の利用者側エージェントがCLIの解析結果を入力として文章を生成できる（ADR-007）。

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

初期リリースは[実装ロードマップ](roadmap.md)のP1と、メトリクスカタログのP1メトリクスを対象とする。
出力はJSONとSQLite。履歴比較、SARIF、CSV、HTML、AI連携は後続フェーズとする。
要件のうちP2以降に分類されたメトリクス（例: 認知複雑度、条件付き行比率）はカタログのフェーズに従う。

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

Variant MatrixはE-range、worst-profileを計算し（D-rangeはE-rangeと常に等しいため算出しない）、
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
compiler_stack_usage
linker_map
call_graph
binary_sections
coverage
runtime_measurement
sarif_import
```

上記の外部証跡はRustの`lcm-evidence`が取り込み、Evidence Ledger共通スキーマへ変換する（ADR-011）。
Clang診断は外部証跡ではなく、C++エンジンが解析結果JSONに含める。P3の診断ルールと1.0の拡張の範囲はADR-005/007に従う。

## 14. 差分解析モジュール

差分解析は既存スナップショットを再利用し、完全解析を避ける。

```text
Diff Ingest
  -> Unified Diff / Git / PR Adapter
  -> Base Snapshot Compatibility Check
  -> Change Impact Planner
  -> Incremental C++ Reanalysis
  -> Metric Delta Engine
  -> Verification / Cache Stats
  -> JSON / SARIF / SQLite
```

### Diff Input Adapters

入力アダプターは外部差分形式を正規化する。

```text
NormalizedChange {
  repository
  base_commit
  head_commit
  file_path
  status (added/modified/deleted/renamed)
  old_path
  new_path
  old_range
  new_range
  old_hash
  new_hash
  patch
}
```

対応ソース:

- unified diff
- git diffまたはgit format-patch
- GitHub/GitLab PR差分API
- base/headコミット間比較
- 明示的な変更ファイル一覧

PR入力は可能な場合、コミット単位ではなくベースコミットからヘッドコミットまでの最終差分へ正規化する。

### Snapshot Compatibility Gate

差分解析前にベーススナップショットを検証する。

- リポジトリ識別子
- ベースコミットハッシュまたはベーススナップショットID
- ソースファイルハッシュ
- ビルド構成ハッシュ
- スキーマ・カタログ・式バージョン
- 計数プロファイル

検証後、変更ファイルごとにベース状態とヘッド状態のハッシュを保持する。
互換性がない差分はエラーとして返し、自動で完全解析へ切り替えない（[差分解析仕様](diff-analysis.md) §3）。

### Change Impact Planner

影響範囲を次のインデックスから導出する。

```text
MacroReverseIndex
IncludeReverseIndex
FunctionRangeIndex
CallGraphIndex
SymbolReferenceIndex
PreprocessorVariantIndex
SourceHashIndex
```

影響規則:

| 変更 | 影響判定の対象 |
|---|---|
| 関数本文 | 該当関数、同一ビルドプロファイル |
| 関数シグネチャ | 関数本体、呼び出し側、型依存 |
| マクロ定義 | マクロ逆参照から到達する関数・ファイル |
| include変更 | include逆参照から到達する翻訳単位 |
| `#if`変更 | 該当ファイルと関連ビルドプロファイル |
| グローバル/staticシンボル | シンボル参照関数 |
| 依存ヘッダー | fan-in翻訳単位 |
| ファイル追加/削除 | 新旧モジュール依存グラフ |

影響判定は保守的に行い、確認不能な依存は再解析対象へ含める。影響判定・照合に関数粒度を使っても、エンジンの再解析は該当ファイル・ビルド構成の翻訳単位で行う（ADR-010）。

### Incremental Cache

増分再解析とfull解析は`lcm-cache`の永続stage cacheを共有する（ADR-009）。
キャッシュ単位はC ABIの1呼び出し結果で、stageは`source`と`effective`の二つ。
`effective`のキーには正規化build profileハッシュと、プリプロセッサが読んだ全ファイルの内容ハッシュを含める。
エンジン内部のASTやトークン列はキャッシュしない。

再利用した値には次を付ける。

```text
cache_status=hit
cache_key
```

キャッシュの破損・不一致はdiagnostic付きのmissとして再解析する。
再解析不能な値はベース値へフォールバックせず、unknownまたはstaleとして返す。

### Metric Delta Engine

ベースとヘッドのメトリクスレコードをキーで照合する。

照合キー:

```text
metric_id
source_file
function_id
scope
build_profile_id
formula_version
```

関数の移動・リネームだけでIDが変わる場合は、シグネチャ、スコープ、ソース差分証拠で対応候補を提示する。
自動名称推定は行わず、`matched_as`または`ambiguous`を記録する。

出力:

```text
added
removed
modified
unchanged
ambiguous
```

### Verification Modes

| モード | 動作 | 用途 |
|---|---|---|
| `fast` | 差分影響範囲とキャッシュのみ再解析 | PRフィードバック、開発者向け |
| `verified` | fast結果を完全再解析で検証 | 品質ゲート、リリース |
| `full` | ベースとヘッドを完全再解析 | キャッシュ無効時、監査 |

`verified`は差分結果と完全再解析結果が一致しない場合に、`verification_mismatch`を返す。

### Parallel Flow

1. Rust CLIが差分入力を正規化する
2. Rustがベーススナップショットの互換性を検証する
3. Rustが変更ファイルと逆参照インデックスを取得する
4. 影響翻訳単位を並列ジョブへ分割する
5. C++が展開前・プリプロセッサ・展開後解析を再実行する
6. Rustがベース値とヘッド値を照合する
7. `verified`または`full`の場合、完全再解析と比較する
8. 差分レポートとキャッシュ統計を保存する

## 15. グルーピング・集約モジュール

Aggregation ServiceはMetric Catalogに登録された集約規則を読み、解析済みレコードを
次元ごとにまとめる。

```text
MetricRecord
  -> ScopePartitioner
  -> EntityHierarchy
  -> BuildProfilePartitioner
  -> AggregationPolicy
  -> AggregateRecord
```

グループ次元:

```text
function
file
directory
module
repository
scope
build_profile
snapshot
provenance
evidence_status
```

集約規則:

- 加算指標は合計
- 分布指標はsum/min/max/mean/median/percentile
- 比率は分子・分母を合算後に再計算
- unknownを0へ変換しない
- 異なるビルド構成を既定でまとめない
- header source-ownerとtranslation-unitビューを分離

### Path and Module Resolver

パスをリポジトリ相対POSIX形式へ正規化し、ディレクトリ階層とユーザー定義モジュールへ割り当てる。
複数モジュール一致は既定で設定エラーとする。

### Aggregation Query

Rust側の集約クエリは次を保持する。

```text
snapshot selector
base/head selector
group dimensions
metric IDs
build profiles
scope filters
statistics
path filters
ownership view
```

結果はJSON/CSV/SQLite/HTMLへ同一意味で出力する。
