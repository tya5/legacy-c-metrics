# 実装ロードマップ

文書番号: LCM-RM-001
状態: Draft

## 1. 対象

メトリクスカタログを段階的に実装し、展開前・プリプロセッサ・展開後・外部証跡を混同しない。

## 2. P1: 基礎解析

### 実装対象

- LOC、BLOC、CLOC、SLOC
- 関数数、文数、引数数
- S-complexity、P-complexity、E-complexity、D-complexity
- 分岐数、ループ数、ネスト深度
- マクロ定義・参照・展開追跡
- 未解決展開、展開追跡率
- `compile_commands.json`
- JSON、SQLite

### 完了条件

- 同一ソースを展開前・プリプロセッサ・展開後で別レコードとして出力できる
- マクロ展開元と展開先をソース範囲で保持できる
- 複数ビルド構成でEとDを算出できる
- 対応不能箇所を推定せず未解決件数へ記録できる
- 同一入力で再解析して同一出値を得る

### 主なリスク

- コンパイラ固有拡張
- マクロ展開先のSourceLocation欠落
- 複数関数をまたぐマクロ展開
- 入力ファイル数、展開後解析のピークメモリ、出力レコードの増加（ADR-015）。source-only実装がつながった時点で大規模入力の基準を取り、既存の実装順に沿ってSQLite保存・並列処理・出力に反映する。

## 3. P2: 保守性・依存・履歴

### 実装対象

- 認知複雑度
- ローカル変数、グローバル参照、ポインタ参照
- 戻り値地点、継続地点、状態変更
- ファンイン、ファンアウト
- include依存、循環include、モジュール循環
- 外部シンボル、ヘッダー結合、データ結合、制御結合、マクロ結合
- マクロ再定義、未使用マクロ、副作用・多重評価疑い
- スナップショット比較
- CSV、SARIF、HTML

### 完了条件

- 関数・ファイル・モジュールの依存グラフを保存できる
- 展開前後の値の式バージョンを保持できる
- スナップショット間で位置だけではなくスコープを比較できる
- SARIFで元ソース位置へ診断を対応付けできる

## 4. P3: 組み込み固有解析

### 実装対象

- ISR属性・ISR複雑度
- volatile・レジスタ・ビットフィールド・ビット演算
- 固定幅型比率
- heap、再帰、ブロッキングAPI
- 禁止API
- 未初期化、NULL、境界候補
- 書式文字列不一致
- MISRA/CERT等の診断プラグイン

### 完了条件

- ISR判定根拠を記録できる
- volatile/MMIOアクセスをソース位置で列挙できる
- 診断ルールに規格・エディション・ルールIDを保持できる
- 除外理由をスナップショットへ記録できる
- 診断がないメトリクスを推測値で埋めない

### 主なリスク

- ISR属性のターゲット依存
- MMIO型のプロジェクト固有定義
- 診断規格ライセンス
- ルール判定の正確性

## 5. P4: 外部証跡

### 実装対象

- コンパイラスタック情報
- コールグラフ・コールチェーン
- リンカマップ
- text、BSS、data領域
- gcov等のカバレッジ
- 実行時スタック・メモリ

### 証跡アダプター

```text
compiler_stack_adapter
linker_map_adapter
callgraph_adapter
coverage_adapter
runtime_measurement_adapter
```

各アダプターは次を返す。

```text
source_range
symbol
tool
tool_version
input_hash
measured_or_estimated
value
unavailable_reason
```

### 完了条件

- 推定値と測定値を区別できる
- 証跡のツール・バージョン・入力ハッシュを保持できる
- 証跡がない場合に未知として返せる
- リンカマップのセクション名を正規化できる

## 6. 推奨する実装順序

1. カタログスキーマとメトリクスレジストリ
2. 展開前Lexer・LOC・関数境界
3. プリプロセッサコールバック・マクロ追跡
4. 展開後Clang AST・ビルド構成
5. S/P/E/D計算
6. 依存グラフと保守性
7. 組み込みソース指標
8. 診断プラグイン
9. リンカ・カバレッジ・実行証跡

## 7. 品質ゲート

各フェーズで次を検証する。

- 黄金サンプルとの一致
- 展開前後のソース位置一致
- 複数ビルド構成の再現性
- 大規模ソースの性能（NFR-003、[テスト戦略 §8](testing.md#8-大規模ベンチマーク)）。まずsource-onlyの基準を取得し、M2では複数ビルド構成の計測を含める
- 未解決件数ゼロまたは許容閾値内
- 式バージョンと出力スキーマの互換性
- 秘密情報を含むソースの外部送信なし

## 8. 差別化検証ゲート

製品リリース前に、次の差別化要件を検証する。

| ゲート | 必須条件 |
|---|---|
| 四平面分離 | 同一関数がS/P/E/Dレコードへ分離される |
| マクロ起源 | resolved/unresolved件数とカバレッジを出力できる |
| ビルドバリアント | 複数構成のE/Dとworst-profileを出力できる |
| 式互換性 | 式・スキーマ・計数プロファイル不一致で比較拒否または警告できる |
| 証拠監査 | tool/version/input hash/source rangeを保持できる |
| 非侵入連携 | SARIFと既存品質ゲートへ追加連携できる |
| 未解決処理 | 解析不能箇所を推定値へ置換しない |

## 9. 差分解析フェーズ

### D1: パッチ正規化

- unified diff
- Git diff
- git format-patch
- 変更ファイル・リネーム・削除

完了条件:

- 正規化モデルへ変換できる
- ベーススナップショットとソースハッシュを照合できる
- 不完全なパッチを推定解析せず検出できる

### D2: 増分キャッシュ

- 翻訳単位の`source`／`effective` stage cache（ADR-009、full解析と共有。関数単位の独立キャッシュは持たない）
- マクロ・include逆参照
- コール・シンボル参照
- 影響範囲プランナー

完了条件:

- direct/macro/include/symbol/call/variant依存を分類できる
- 未確認依存を保守的に再解析できる
- キャッシュヒット率と再解析量を出力できる

### D3: 高速差分メトリクス

- base/headメトリクス照合
- 追加・削除・変更・不一致分類
- fastモード
- JSON/SARIF差分出力

完了条件:

- 関数別S/P/E/D差分を返せる
- 関数移動・名前変更を推測せず保持できる
- マクロ・ヘッダー・プリプロセッサ変更を再解析できる

### D4: 検証とPR統合

- verified/fullモード
- 完全再解析との一致検証
- GitHub/GitLab連携
- 品質ゲート終了コード

完了条件:

- fastとfullの不一致を検出できる
- PRサマリーとSARIFへ結果を出せる
- ベーススナップショット不一致を検出できる

## 10. グルーピング・集計フェーズ

### G1: 基本階層

- 関数・ファイル・ディレクトリ・リポジトリ
- S/P/E/D・build profile別パーティション
- sum/min/max/mean

### G2: 比率・分布・モジュール

- 加重比率
- median/p90/p95/top-N
- 設定ファイルのmodule mapping
- ヘッダーsource-owner/translation-unitビュー

### G3: 差分集約

- base/headグループ比較
- PR差分のディレクトリ・モジュール要約
- profile別のworst-group

完了条件:

- unknownを0として扱わない
- build profileを暗黙に混ぜない
- 比率を分子・分母から再計算する
- 複数module一致を検出する

## 11. クロスプラットフォーム・部分解析

### Host support

- Windows x86_64
- Linux x86_64
- macOS x86_64
- macOS arm64

完了条件:

- CLI/Clang engine/SQLiteを各hostでビルド・起動できる
- CIで共通golden testsとOS固有integration testsを実行
- native packageのインストール/更新/削除を検証
- OS間で同一入力のS/P結果が一致

### Capability-based partial analysis

- compiler/licenseを起動せずcompile commandを入力データとして読む
- source-onlyでS/P・利用可能な字句M指標を計算
- profile/headers/sysrootが揃うときClang E解析を追加
- file/profile/metricごとのavailabilityとreason
- `--require-complete`

完了条件:

- 商用compiler/license serverなしでもS/Pを出力
- Eに必要なheader/profileがない場合、Eをunknown/not_availableとする
- 独立したファイル・指標の解析を継続
- 部分解析と完全解析のavailability差分をレポート
