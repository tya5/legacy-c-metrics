# legacy-c-metrics

組み込みレガシーCコード向けの、プリプロセッサ対応メトリクス解析ツール。

展開前ソース、プリプロセッサ構造、ビルド構成ごとの展開後ソースを分離して計測し、コードの変化を追跡します。
Linux・Windows・macOS向けのCLIで、有償ビルドツールがなくても計算可能な指標を部分解析できる設計です。
MVPの設計目標は、Cソースとヘッダーの100万物理行を1つのスナップショットとして解析することです。
対応済みという意味ではなく、性能は[専用ベンチマーク](docs/testing.md#8-大規模ベンチマーク)で検証します。

## インストール

[GitHub Releases](https://github.com/tya5/legacy-c-metrics/releases) に、ホストごとに 1 つの実行ファイルを置いています（v0.2.1 は技術プレビュー）。
Linux x86_64（glibc 2.28 以上）、macOS arm64・x86_64（11.0 以上）、Windows x86_64 の 4 つで、ほかのインストールは要りません。
同じ場所の `SHA256SUMS` で確かめてから使ってください。

```sh
shasum -a 256 -c SHA256SUMS --ignore-missing
chmod +x lcm-0.2.1-macos-arm64
./lcm-0.2.1-macos-arm64 catalog
./lcm-0.2.1-macos-arm64 analyze --compile-commands build/compile_commands.json --db lcm.sqlite
```

実行ファイルは署名していません。macOS では初回の起動時に、システム設定で実行を許可してください。
この版の変更は [0.2.1 のリリースノート](release-notes/v0.2.1.md)、使い方と既知の制限は [0.2.0 のリリースノート](release-notes/v0.2.0.md) にあります。ソースからのビルドは [AGENTS.md](AGENTS.md) を参照してください。

## 主なメトリクス

- `S-complexity`: 条件分岐の全アームを含む展開前ソース分岐複雑度
- `P-complexity`: `#if` 系プリプロセッサ分岐の複雑度
- `E-complexity`: 指定ビルド構成で展開後に実効となる分岐複雑度
- `D-complexity`: 展開前後の差分
- `TEXT_SIZE`・`DATA_SIZE`・`BSS_SIZE`・`BINARY_SIZE`: リンク後のELFから読む、構成ごとのサイズ

詳細は [仕様書](docs/requirements.md) と [基本設計書](docs/basic-design.md) を参照してください。
全メトリクスの定義・優先度・依存関係は [メトリクスカタログ](docs/metric-catalog.md) を参照してください。
フェーズ別の実装順序は [実装ロードマップ](docs/roadmap.md) を参照してください。
Rust/C++パッケージ境界は [パッケージ構成](docs/package-architecture.md)、
製品化までのマイルストーンは [製品化ロードマップ](docs/product-milestones.md) を参照してください。
競合製品との比較・差別化方針は [競合比較と差別化](docs/competitive-analysis.md) を参照してください。公開ファームウェアで実際に解析した記録（`lcm`に不利な結果を含む）は [Betaflightの実例](docs/case-study-betaflight.md) にあります。
Git diff、パッチファイル、PR差分からメトリクス変化を高速導出する方式は [差分解析仕様](docs/diff-analysis.md) を参照してください。
関数・ファイル・フォルダ・ビルド構成をまたぐ集計は [グルーピング・集計仕様](docs/aggregation.md) を参照してください。
採択した設計判断・MVP範囲は [設計決定記録](docs/decisions.md) を参照してください。
AIエージェント・CIからのCLI利用契約は [AIエージェント連携仕様](docs/agent-integration.md) を参照してください。
テストの方針は [テスト戦略](docs/testing.md) を参照してください。
開発規則の入口は [AGENTS.md](AGENTS.md) です。

## 想定構成

```text
Rust
  CLI / スキーマ / SQLite / レポート
       |
      C ABI
       |
C++
  Clang AST / プリプロセッサ / ソース位置対応
```

## 証跡と計測の原則

1. メトリクス算出は決定的なパーサー・AST処理で行う
2. 展開前、プリプロセッサ、展開後の結果を別フィールドで保持する
3. ビルド構成ごとにメトリクスを分離する
4. マクロ展開元と展開先の対応をソース位置で保持する
5. AIは要約・説明・閾値提案にのみ使用する

## ライセンス

[MIT License](LICENSE)
