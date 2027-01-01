# AGENTS.md — legacy-c-metrics 開発規則

このリポジトリで作業する人・エージェント向けの入口。規則の本文は各文書にあり、ここはその索引と最小限の手順だけを持つ。

## 1. 先に読む文書（この順）

| 文書 | 内容 | 拘束力 |
|---|---|---|
| [docs/decisions.md](docs/decisions.md) | 採択済みADR（式、分類、ABI、ビルド、公開範囲） | 規範。他文書と食い違えばADRが優先 |
| [docs/requirements.md](docs/requirements.md) | 機能・非機能要件（FR/NFR） | 規範 |
| [docs/metric-catalog.md](docs/metric-catalog.md) | 全metric ID、フェーズ、集約分類、式バージョン規則 | 規範。`catalog.json`はテストで同期 |
| [docs/roadmap.md](docs/roadmap.md) | 実装フェーズと順序 | フェーズ順を飛ばさない |
| [docs/package-architecture.md](docs/package-architecture.md) | Rust/C ABI/C++の分担、クレート構成 | 規範 |
| [docs/basic-design.md](docs/basic-design.md) | 各パッケージの責務、データモデル、スナップショットJSON | 規範 |
| [docs/testing.md](docs/testing.md) | テストを書く基準、作りすぎ対策、決定性、golden fixture | 規範 |
| [docs/agent-integration.md](docs/agent-integration.md) | CLI出力契約（封筒、終了コード） | 規範 |
| [docs/aggregation.md](docs/aggregation.md)、[docs/diff-analysis.md](docs/diff-analysis.md) | 集約・差分解析 | 該当フェーズで規範 |
| [docs/product-milestones.md](docs/product-milestones.md)、[docs/competitive-analysis.md](docs/competitive-analysis.md) | 製品計画・位置付け | 参考 |
| [docs/user-guide.md](docs/user-guide.md) | 利用者向けの手引き（入れる、上げる、消す、困ったとき、報告）。リリースごとに版と制限を見直す | 参考 |
| [docs/guides/](docs/guides/README.md) | 困りごとから選ぶガイド。コマンドの動きを変えたら、当たるガイドも同じ変更で直す | 参考 |
| [docs/gallery/](docs/gallery/README.md) | 結果を見せる例。数字は元の出力とソースで確かめてから載せる | 参考 |
| [docs/case-study-betaflight.md](docs/case-study-betaflight.md) | 公開ファームウェアの実例（手順と結果） | 参考 |
| [docs/license-audit.md](docs/license-audit.md) | 依存ライセンス・再配布条件の監査（Issue #6） | 草案。承認までバイナリを配布しない（ADR-005）。承認後の決定はADRへ移す |

## 2. 原則

1. メトリクスは決定的なパーサー・AST処理で算出する。AIは要約・説明・閾値提案だけに使う
2. 展開前（S）、プリプロセッサ（P）、展開後（E）を混同しない
3. ビルド構成ごとに値を分け、暗黙に集約しない
4. マクロ展開元と展開先をソース位置で追跡する
5. 解析できない値は推定や0で埋めず、unknown/not_availableと理由を返す

## 3. 変更の進め方

- 文書が定める仕組みだけを作る。フォールバック、二重経路、将来用の空のクレートや型を作らない。
- 文書にない設計判断が必要なら、先に決めてADRとして`docs/decisions.md`へ書く。文書と実装を食い違わせない。
- 仕様・文書の変更は`main`へ直接コミットする。実装は`task/<name>`ブランチで作り、レビュー後に`main`へfast-forwardする。
- コミットに資格情報、顧客ソース、ローカルDB、非公開ログを含めない（ADR-013）。テストfixtureは自作のCソースに限る。
- ソースはMIT License（ADR-014）。新しい依存はMITのソースと一緒に配布できるライセンスであることを確認する。

## 4. ビルドとチェック

前提: Rustは`rust-toolchain.toml`で固定。C++エンジンはLLVM/Clang 18.1.8、CMake、Ninja（ADR-012）。
LLVMの場所は`CMAKE_PREFIX_PATH`で渡す（macOS/Homebrew例: `/opt/homebrew/opt/llvm@18`）。

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
# C++単体層のテスト（`tests/cpp`、testing.md §5）
cmake -S cpp -B target/native-tests -G Ninja -DCMAKE_BUILD_TYPE=Release -DLCM_BUILD_NATIVE_TESTS=ON
cmake --build target/native-tests
ctest --test-dir target/native-tests --output-on-failure --no-tests=error
```

- JSONスキーマを型から再生成: `LCM_UPDATE_SCHEMA=1 cargo test --workspace --locked`
- テスト実行時に`PATH`/`DYLD_LIBRARY_PATH`/`LD_LIBRARY_PATH`を設定しない（ADR-012）

## 5. CI

`.github/workflows/ci.yml`。Windows x86_64、Linux x86_64、macOS x86_64、macOS arm64でClippyと全テスト（Rustのテストと`tests/cpp`のC++単体テスト）を実行する（NFR-006）。Windowsでは、C++単体テストもエンジンと同じMSVCでビルドする。`cargo fmt --all --check`はLinuxジョブで実行する。
文書だけの変更（`docs/**`、`README.md`、`README.ja.md`、`AGENTS.md`）では走らない。ただしテストが読む文書（現在は`docs/metric-catalog.md`）は対象に残す。
テストが新しく文書を読むようにしたら、その文書をCIの対象へ戻すこと。
