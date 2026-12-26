# パッケージ構成

文書番号: LCM-PKG-001
状態: Draft

## 1. リポジトリ全体

```text
legacy-c-metrics/
  Cargo.toml
  rust-toolchain.toml
  CMakePresets.json
  crates/
    lcm-core/
    lcm-cli/
    lcm-cpp-bridge/
    lcm-storage/
    lcm-report/
    lcm-aggregate/
    lcm-config/
    lcm-diff/
    lcm-capability/
    lcm-evidence/
    lcm-cache/
  cpp/
    CMakeLists.txt
    include/lcm/
    src/
      build_profile/
      source_index/
      preprocessor/
      effective_ast/
      metrics/
      dependencies/
      embedded/
      ffi/
  schemas/
    snapshot.schema.json
    catalog.schema.json
  tests/
    cpp/
    rust/
    fixtures/c/
    fixtures/profiles/
    golden/
  docs/
  examples/
  integrations/
    github-actions/
    gitlab-ci/
  packaging/
    windows/
    linux/
    macos/
  benches/
  scripts/
```

## 2. Cargoワークスペース

```text
[workspace]
members = [
  "crates/lcm-core",
  "crates/lcm-cli",
  "crates/lcm-cpp-bridge",
  "crates/lcm-config",
  "crates/lcm-storage",
  "crates/lcm-report",
  "crates/lcm-aggregate",
  "crates/lcm-diff",
  "crates/lcm-capability",
  "crates/lcm-evidence",
  "crates/lcm-cache",
]
resolver = "2"
```

推奨する依存方向は次の通り。

```text
lcm-cli
  -> lcm-config
  -> lcm-cpp-bridge
  -> lcm-diff
  -> lcm-aggregate
  -> lcm-capability
  -> lcm-evidence
  -> lcm-cache
  -> lcm-storage
  -> lcm-report
  -> lcm-core

lcm-cpp-bridge -> lcm-core
lcm-storage -> lcm-core
lcm-report -> lcm-core
lcm-config -> lcm-core
lcm-diff -> lcm-core
lcm-aggregate -> lcm-core
lcm-capability -> lcm-core
lcm-evidence -> lcm-core
lcm-cache -> lcm-core
```

ワークスペースmemberは、そのクレートの責務を実装するタスクで追加する。空のクレートを先行作成しない。

`lcm-core`はCLI、解析エンジン、ストレージ双方から参照されるが、外部ツールへ依存しない。

## 3. Rustパッケージ

### lcm-core

責務:

- スナップショット型
- メトリクスカタログ型
- ソース位置・範囲型
- ビルドプロファイル型
- 証跡・不確実性型
- `AnalysisStatus`、`MetricAvailability`、`UnavailableReason`
- スキーマバージョン
- シリアライズ

許可する依存:

- `serde`
- `serde_json`
- `schemars`
- `thiserror`

禁止事項:

- Clang型の直接保持
- C ABIポインタの保持
- ソース解析ライブラリへの直接依存
- host OS固有パスやprocess APIの保持

### lcm-config

責務:

- CLI設定
- 品質プロファイル
- 計数プロファイル
- 除外パターン
- 必須ビルド構成
- 閾値

設定ファイル形式は初期版でTOMLとし、リポジトリ固有設定を次の一つに集約する。

```text
lcm.toml
```

### lcm-cpp-bridge

責務:

- C ABIの翻訳単位ごとの呼び出し
- JSON入力・出力
- C++エンジンのライフサイクル
- ABIバージョン検証
- エラー変換
- 所有権解放

個別メトリクスごとにFFI呼び出しをしない。

インターフェースは[設計決定記録](decisions.md) ADR-010と[基本設計書](basic-design.md) §5に従う。

```c
uint32_t lcm_abi_version(void);
lcm_status lcm_analyze_file(const char *request_json, char **result_json);
void lcm_free_string(char *value);
```

起動時に`lcm_abi_version()`がブリッジのビルド時`LCM_ABI_VERSION`と一致しない場合、解析せずエラーにする。

ADR-012・ADR-037に従い、エンジンは静的ライブラリ`lcm_engine`としてビルドし、`lcm`にリンクする。リンクするライブラリはCMakeが書き出すリンク行（`lcm_engine_link.txt`）で決まる。Clangの組み込みヘッダーは`cpp/tools/embed_headers.cpp`がビルド時にソースへ書き出し、`cpp/src/profile/builtin_headers.cpp`が実行時に仮想ファイルシステムとしてClangに見せる。リリースはLLVMも静的にリンクし、実行に要るのはOSのライブラリだけとする（ADR-037）。

### lcm-diff

責務:

- unified diff・Git diff・パッチ正規化
- GitHub/GitLab PR差分の取得インターフェース
- ベーススナップショット互換性検証
- 影響範囲プランニング
- 増分キャッシュキー
- base/headメトリクス照合
- fast/verified/fullモード

外部PR取得は認証済みHTTPクライアントで行い、取得済み差分を正規化モデルへ変換する。
ソース全文を外部AIへ送信しない。

推奨ライブラリ:

- `git2`またはGit CLIラップ
- `patch`/unified diff解析ライブラリ
- `reqwest`はPR APIアダプターでのみ使用

### lcm-evidence

責務（P4、ADR-011）:

- リンカマップ、コールグラフ、カバレッジ、実行時測定、コンパイラスタック情報、SARIF importのアダプター
- 証跡ハッシュ・ツールバージョン管理
- 推定値と測定値の分離

アダプターは次の共通契約を実装し、`lcm-core`のEvidence型を返す。Evidence Ledgerの保存は`lcm-storage`が行う。

```text
detect()
parse()
normalize()
attach_source_range()
return Evidence[]
```

Clang診断は外部証跡ではなく、C++エンジンが解析中に取得して解析結果JSONに含める。

### lcm-cache

責務（ADR-009）:

- full解析・差分解析で共有する永続stage cache（`source`/`effective`）
- 内容アドレスの不変artifactとSQLite索引
- LRU追い出し、`lcm cache info|verify|clean`
- checksum・スキーマ版検証、atomic publish、並行実行

スナップショットの正本は持たない。正本は`lcm-storage`。

### lcm-storage

責務:

- スナップショット保存
- メトリクス履歴
- スキーマ移行
- 比較対象検索
- 結果レコードの順次書き込み、スナップショットの原子的コミット、安定順での読み出し（基本設計 §8、ADR-015）

推奨ライブラリ:

- `rusqlite`
- `r2d2` は初期版では不要

スキーマ移行はバージョン番号付きで管理し、読み取り互換性を優先する。

### lcm-aggregate

責務:

- グループ階層とモジュール解決
- メトリクス別sum/distribution/ratio集約
- ビルド構成、スコープ、証拠状態でのpartition
- header source-owner/translation-unitビューの分離
- base/head集計差分

`lcm-core`のMetric Catalogに登録されたaggregation policyを利用し、独自の計数式を持たない。

### lcm-report

責務:

- JSON
- CSV
- SARIF
- HTML
- テンプレートレンダリング

レポート生成は解析結果を変更しない純粋変換とする。大規模JSONは確定済みスナップショットを順次読み出して単一の封筒へ書き出し、全結果をメモリに複製しない（ADR-007/015）。

### lcm-cli

責務:

- `analyze`（多数ファイルの入力正規化、上限付きジョブ実行・保存制御）
- `compare`
- `export`
- `catalog`
- `profiles`
- `validate`
- 結果の終了コード判定
- `analyze-diff`差分解析
- PR/パッチ入力正規化
- group-by/reportクエリの受付

推奨ライブラリ:

- `clap`
- `tracing`
- `indicatif`
- `miette`

host-specific package:

| Host | Architecture | Packaging target |
|---|---|---|
| Windows | x86_64 | MSI/ZIP |
| Linux | x86_64 | tar.gz、Debian/RPM |
| macOS | x86_64 | signed/notarized pkg or tar.gz |
| macOS | arm64 | signed/notarized pkg or tar.gz |

各packageは同じCLI機能とschemaを提供する。OS release、署名、notarizationはリリースsupport matrixで管理する。

### lcm-capability

責務:

- MetricSpecと必要入力の依存判定
- source-only/profile/evidenceの解析能力分類
- partial結果の組み立て
- availability reason付与
- `--require-complete`の品質ゲート

解析を一括成功/失敗にせず、file/profile/metric単位で状態を保持する。
source-only解析は商用compilerやlicense serverを起動せず、組み込みのdirective-aware scannerだけで実行できる。

終了コードと結果ステータスは[AIエージェント連携仕様 §2.3](agent-integration.md#23-終了コード)に従う。

## 4. C++パッケージ

C++エンジンは単一の静的ライブラリ`lcm_engine`として構築し、`lcm`にリンクする（ADR-012・ADR-037）。以下はその内部の責務ごとのコンポーネントで、外部に公開するのはC ABIだけとする。

### lcm_build_profile

Rustが選択・伝送した構成を受け取り、Clang向けに検証・正規化する。コンパイラは起動しない。

責務:

- 選択済み構成からClang設定への正規化
- 明示されたdefine/undef・include入力の検証
- ターゲットトリプル
- プロファイル識別子

出力は解析エンジン共通の `BuildProfile`になる。

### lcm_source_index

責務:

- 展開前Lexer
- 関数・文・制御構造検出
- LOC/CLOC/SLOC
- 展開前ソース位置

展開後Clang ASTを直接混入しない。

### lcm_preprocessor

責務:

- マクロ定義・展開
- 展開ネスト
- `PPCallbacks`
- マクロ展開元・展開先対応
- `#if/#ifdef/#ifndef/#elif`

対応不能箇所は推定せず、未解決数へ記録する。

### lcm_effective_ast

責務:

- ビルド構成ごとの展開後AST
- spelling-origin分類とconditional activation属性
- E-complexity計算の入力生成

### lcm_metrics

責務:

- カタログメトリクスレジストリ
- S/P/E/D計算
- 認知・保守性
- 差分集約
- プロファイル式バージョン管理

メトリクス計算は純粋関数または明確な入力から出力を生成する。

### lcm_dependencies

責務:

- include依存
- シンボル依存
- コールグラフ
- モジュール循環
- ファンイン・ファンアウト

初期版は静的依存。P4のリンカ・コンパイラ証跡はRustの`lcm-evidence`が取り込む。

### lcm_embedded

責務:

- ISR判定
- volatile/MMIO
- ビットフィールド・ビット演算
- 固定幅型
- heap/再帰/ブロッキングAPI
- 診断ルール登録

ターゲット固有規則はコンパイルプロファイルと品質プロファイルで注入する。

### lcm_ffi

責務:

- C ABI
- バージョンネゴシエーション
- JSONシリアライズ
- 例外の捕捉
- メモリ所有権

例外をABI境界へ漏らさず、ステータスコードへ変換する。

## 5. 外部ライブラリ

| パッケージ | ライブラリ | 用途 | 代替・分離方針 |
|---|---|---|---|
| source_index | Clang Lexer / directive-aware scanner | 展開前構文 | `#if` choice parsingを含むscannerをsource-of-truthとする |
| preprocessor | LLVM/Clang PPCallbacks | マクロ・条件分岐 | 意味解釈フロントエンドはClangのみ（ADR-003）。代替プリプロセッサを持たない |
| effective_ast | libclang/Clang LibTooling | 展開後AST | 解析モードを抽象化 |
| build_profile | 独自実装 | compile_commands正規化 | JSONSchemaで検証 |
| storage | SQLite/rusqlite | 履歴・スナップショット | ストレージ差し替え可能 |
| report | Serde/SARIFライブラリ等 | レポート | 出力アダプターで分離 |
| cli | clap | CLI | ライブラリ化し独立テスト |

LLMライブラリは解析パッケージへ追加しない。

## 6. ビルド成果物

| 成果物 | 内容 |
|---|---|
| `lcm` | Rust CLI実行ファイル。C++解析エンジン（静的ライブラリ`lcm_engine`）、静的にリンクしたLLVM/Clang、Clangの組み込みヘッダーを含む1ファイル（ADR-037） |
| `lcm_engine.h` | C ABIヘッダー（ビルド時だけ使う） |
| `catalog.json` | メトリクスカタログ |
| `snapshot.schema.json` | JSONスキーマ |
| `lcm.toml.example` | 設定例 |
| 配布物 | ホストごとの`lcm`の1ファイルと、そのSBOM（SPDX 2.3）・`THIRD_PARTY_LICENSES`（ADR-037）。OSのパッケージ形式（Debian/RPM/MSI）は作らない |

リリースのビルドは`tests/ci/check-release-dependencies.sh`で、OSの外のライブラリ・rpathがないこと、Linuxはglibc 2.28まで、macOSは最低版11.0であることを確かめる（ADR-037）。

## 7. テストパッケージ

テストを書く基準・決定性・golden期待値の扱いは[テスト戦略](testing.md)に従う。

```text
tests/
  fixtures/
    macro/
    conditional/
    function/
    include/
    embedded/
    callgraph/
  golden/
  rust/
  cpp/
  integration/
  benchmarks/
```

テストレベル:

1. メトリクス式の単体テスト
2. 展開前・プリプロセッサ・展開後ASTの単体テスト
3. マクロ追跡の黄金テスト
4. 複数ビルド構成の統合テスト
5. 100万物理LOCのベンチマーク（[テスト戦略 §8](testing.md#8-大規模ベンチマーク)）
6. ABI互換テスト
7. スキーマ互換テスト

差分解析専用テスト:

```text
unified_diff/
git_diff/
git_format_patch/
github_pr/
gitlab_merge_request/
renamed_file/
deleted_file/
macro_changed/
header_changed/
preprocessor_changed/
signature_changed/
cache_hit/
cache_miss/
verified_mismatch/
```
