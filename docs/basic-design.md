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
