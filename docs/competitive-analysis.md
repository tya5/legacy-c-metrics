# 競合比較と差別化

文書番号: LCM-CMP-001
状態: Draft
調査基準日: 2026-12-19

## 1. 目的

既存の静的解析、品質管理、組み込み検証製品と、本ツールの責務を比較する。
本ツールは、MISRA/CERT等の規格チェッカーや欠陥解析器を置き換えることを主目的にしない。
目的は、展開前ソース・プリプロセッサ・ビルド構成別展開後ソースを分離した、
再現可能なメトリクス証拠を提供することである。

競合資料は公式ページを優先する。調査時点で公式資料から確認できない機能は、
「不明」または「要ベンダー検証」とし、未確認機能を対応済みと主張しない。

## 2. 比較製品

| 製品/ツール | 主な強み | 本ツールとの差別化ポイント | 確認状況 |
|---|---|---|---|
| SciTools Understand | コード理解、メトリクス、検索、依存関係、商用IDE連携 | S/P/E/Dを独立した監査可能なメトリクスとして出力し、式・構成・マクロ対応をスナップショット化する | 商用製品資料が必要 |
| Perforce Helix QAC | 組み込みC/C++静的解析、MISRA・コーディング規約、クロスビルド | レガシーコードの展開前基準値と構成別実効値を分離し、差分履歴を標準化する | 商用資料で要確認 |
| LDRA tool suite | 静的解析、テスト、カバレッジ、組み込み検証、規格支援 | S/P/E/Dとマクロ起源をメトリクス証拠として保持し、軽量オープンな差分基盤として使う | 商用資料で要確認 |
| GrammaTech CodeSonar | 深い静的解析、欠陥検出、ビルド解析、セキュリティ | 欠陥検出より、展開前後の複雑度変動とマクロ由来分岐を中心にする | 商用資料で要確認 |
| SonarSource SonarQube CFamily | 品質ゲート、履歴、CI、マーケットプレイス、規則・メトリクス統合 | CFamilyの品質管理に加え、独立した展開前後メトリクスとマクロ対応を提供する | 公式C-family文書で要確認 |
| Cppcheck | 軽量CLI、複数設定解析、MISRAアドオン、幅広いC/C++解析 | 静的解析結果を、S/P/E/Dとソース証拠へ分離して統合する | OSSツール資料で比較可能 |
| LLVM clang-tidy | compile_commands、Clang AST、拡張可能な診断、OSSライセンス | 診断を含む一貫したメトリクススナップショットと履歴を提供する | Clang公式資料で比較可能 |
| 商用スタック量・リンカ解析製品 | スタック、コールグラフ、バイナリ、カバレッジの測定 | 証跡アダプターとして統合し、推定値と測定値を分離する | P4として外部製品連携 |

## 3. 競合の共通して強い領域

| 領域 | 既存製品の強み | 本ツールでの対応 |
|---|---|---|
| 静的解析 | 欠陥、未初期化、境界、規格違反 | P3以降でプラグイン化。独立コアと分離 |
| 規格準拠 | MISRA/CERT/組織独自規格の診断 | 診断ルールを成果物へ統合し、規格エディション・ルールIDを保持 |
| ビルド解析 | クロスコンパイル、ディレクトリ、define/include | `compile_commands.json`と正規化プロファイルを基準にする |
| 品質ゲート | CI、閾値、履歴、レポート | 品質ゲート前に式バージョン・構成・未解決数を検証 |
| カバレッジ・スタック | 実行証跡とリンカ証拠 | 外部証跡アダプターで取り込み、推定・測定を区別 |

## 4. 本ツールの差別化ポイント

### 4.1 四平面メトリクスモデル

既存製品の単一のcomplexity値ではなく、次を別フィールドで保持する。

```text
S: 展開前ソース
P: プリプロセッサ構造
E: ビルド構成ごとの展開後実効ソース
D: SとEの差分
```

これにより、マクロ追加・プリプロセッサ分岐変更・ビルド構成変更のどれが複雑度を変えたかを分離できる。

**仕様反映:**

- 関数ごとのS/P/E/Dレコード
- S/P/E/Dの式バージョン
- ビルドプロファイルごとのE
- バリアント間の最大・最小・平均

### 4.2 マクロ起源の証拠保持

展開後の制御構造を、展開元マクロの位置へ可能な範囲でトレースする。

分類は[設計決定記録](decisions.md) ADR-002に従い、起源と条件選択を直交属性として固定する。

```text
spelling_origin: source_file | macro_replacement | builtin_or_generated | unresolved
activation:      unconditional | selected_conditional_arm | condition_unknown
```

起源はE合計の加算内訳（E_SOURCE/E_MACRO_BODY/E_BUILTIN_OR_GENERATED/E_UNRESOLVED）であり、
条件選択は加算内訳ではない属性カウント（E_CONDITIONAL_ACTIVE_COUNT）である。

対応不能箇所は推定せず、次を出力する。

```text
resolved_expansion_count
unresolved_expansion_count
macro_trace_coverage
```

**仕様反映:**

- マクロ展開元・展開先のSourceRange
- 展開ネスト深度
- 未解決理由
- マクロ由来比率

### 4.3 ビルドバリアント証拠

単一の `E-complexity`ではなく、構成ごとの証拠を保存する。

```text
profile_id
compiler
target_triple
compile_command_hash
define_set_hash
include_set_hash
S
P
E_SOURCE
E_MACRO_BODY
E_BUILTIN_OR_GENERATED
E_UNRESOLVED
E_CONDITIONAL_ACTIVE_COUNT  # 属性カウント。E内訳の和に含めない
D
```

**仕様反映:**

- `compile_commands.json`
- プロファイル正規化
- コマンド・定義・includeのハッシュ
- E-range、E-config-count、worst-profile

### 4.4 式とスキーマの互換性管理

メトリクス式の変更はスナップショット間比較を壊す可能性がある。
式バージョンとスキーマバージョンを常に保存し、互換性のない比較を拒否または警告する。

**仕様反映:**

- `formula_version`
- `schema_version`
- 計数プロファイルID
- メトリクスカタログ版
- 品質ゲートの式固定

### 4.5 未解決・未知をファーストクラスで扱う

解析不能箇所を推定値で埋めない。

出力:

- `unknown`
- `unresolved_count`
- `coverage_ratio`
- `unavailable_reason`
- 証跡種別

これにより、大規模レガシーコードでも「測定できた範囲」と「推定不能範囲」を区別できる。

### 4.6 Rust/C++境界による安全な運用

Rustがスキーマ、履歴、CLI、レポート、並列処理を担当し、
C++/Clangがソース位置・プリプロセッサ・ASTを担当する。

**差別化効果:**

- 解析の決定性をC++に集約
- CLI・履歴・シリアライズの安全性をRustに集約
- バージョン付きC ABIで解析エンジンを置換可能にする
- LLMを計算境界に入れない

### 4.7 品質ゲートをメトリクス証拠で実行

品質ゲートは単一閾値だけでなく、次を検証する。

- 式バージョンの一致
- プロファイルの一致
- 未解決率の許容範囲
- S/P/E/D別の閾値
- マクロ由来比率
- スナップショット間差分

**差別化効果:**

同じ複雑度閾値でも、マクロ変更とネイティブ変更を区別して判断できる。

### 4.8 証跡アダプター

既存のコンパイラ、リンカ、カバレッジ、スタック解析を置き換えず、証拠として統合する。

各証跡に次を付ける。

```text
tool
tool_version
input_hash
measured_or_estimated
unavailable_reason
```

これにより商用スタック・規格ツールとの競合ではなく、証拠統合レイヤーとして相補的にできる。

### 4.9 商用ビルド環境がない場合の部分解析

有償compiler、license server、独自SDKを利用できない環境でも、source-onlyでS/P等を算出し、
Eや外部証跡は必要入力がないと明示する。商用toolを起動せず、利用可能なmetricだけを返す。
これは「完全解析できる」という主張ではなく、利用可能な解析結果を失わない運用上の差別化である。

### 4.10 展開前解析の先行事例との違い

プリプロセス前のCを構文解析・計測する先行事例は、研究と実用ツールの2系統がある（調査日: 2026-12-24）。

| 系統 | 事例 | 内容 |
|---|---|---|
| 研究: 可変性を保った完全構文解析 | TypeChef（OOPSLA 2011） | 展開前の入力を条件付きトークン列に変換し、`#if`の分岐を保ったまま構文解析する |
| 研究: 可変性を保った完全構文解析 | SuperC（PLDI 2012）、Kmax | LR構文解析を条件ごとに分岐・合流させ、x86 Linuxカーネル全体を解析したと報告。Kmaxと組み合わせて構成情報を扱う |
| 実用: 展開前の見た目の複雑度 | Lizard、pmccabe、GNU Complexity | プリプロセス・マクロ展開をせずに循環的複雑度を数える。`#if`は片側を無視するか、区別せずに数える |
| 実用: 展開前ソースの構造化 | srcML / srcMetrics、cppstats | ディレクティブを残したまま展開前ソースをXML化し、計測や可変性分析に使う |

本ツールとの違い:

- 展開前のS（ADR-001）は、全アームを選択肢として保持して数える点でTypeChef/SuperCの考え方に近い。ただし目的は制御構造の計数に限り、完全な構文木を作らない。構文を確定できない関数は推定せず`unproven_source_structure`、状態数の上限を超えた場合は`analysis_limit_exceeded`として返す。
- Lizard等の実用ツールが返す「見た目の複雑度」はSに相当する。本ツールは`#if`の全アームを数える規則を式として固定し、未確定をunknownとして区別する。
- 主な差別化は、展開前のSと、Clangでビルド構成ごとに計測した展開後のEを関数単位で対応づけ、差分Dとマクロ起源の内訳まで出す点にある。調べた範囲の先行事例は、展開前か展開後のどちらか一方だけを扱う。
- 実プロジェクトで`unproven_source_structure`や`analysis_limit_exceeded`が多い場合は、SuperCの分岐・合流による状態管理を改善の参考にする。

## 5. 弱点と対策

| 弱点候補 | リスク | 必須対策 |
|---|---|---|
| Clangで解析できないコンパイラ拡張 | 解析不能や誤分類 | プロファイルで拡張モードを指定、未対応件数を保持 |
| マクロ起源対応の不完全性 | S/E/D差分の誤解 | カバー率と未解決数を公開、推測ではない分類のみ有効 |
| 膨大なプリプロセッサバリアント | 解析時間と組み合わせ爆発 | compile_commands単位、キャッシュ、差分解析 |
| 大規模ソースの性能 | 製品版で使えない | 上限付きのRust並列ジョブ、SQLiteへの順次保存、キャッシュ無効での100万物理LOCベンチマーク（ADR-015） |
| 静的解析・規格準拠が弱い | QAC/LDRAとの比較で劣る | 診断プラグイン、外部ツール連携、規格チェッカーとは責務分離 |
| 計数式の解釈が異なる | 顧客との比較不能 | 式バージョン、計数プロファイル、換算禁止を明示 |
| スナップショット比較の意味 | 関数名称変更を誤検出 | 関数位置・スコープ・シグネチャの証拠を分けて保存 |
| ライセンス・配布依存 | Clang/LLVMの配布制約 | ライセンス監査、SBOM、共有/静的リンク検証 |
| 既存品質ゲートとの重複 | 導入メリットが薄い | Sonar/SARIF等へ出力し、既存ツールを置換しない |
| 低い回帰精度 | 製品信頼が失われる | 黄金サンプル、ABI・スキーマ互換、実プロジェクト検証 |

## 6. 差別化を強化する追加要件

### DR-001 監査可能なメトリクス証拠

各値に式バージョン、ビルドプロファイル、ソース範囲、ツールバージョン、入力ハッシュを付ける。

### DR-002 マクロ起源カバレッジ

マクロ由来分岐のうち起源を追跡できた割合と未解決数を必ず出力する。

### DR-003 バリアント差分

ビルド構成ごとのEとDを保存し、worst-profile、E-rangeを算出する（D-rangeはE-rangeと等しい）。

### DR-004 互換性拒否

式・スキーマ・計数プロファイルが異なるスナップショットの比較を拒否または明示的に警告する。

### DR-005 証拠型の統合

ソース・プリプロセッサ・AST・リンカ・カバレッジ・実行測定を同じ証跡スキーマへ統合する。

### DR-006 既存ツール非侵入

LLM、Clang診断、MISRAプラグイン、リンカツール、Sonar等を置換せず、
標準形式で連携できる。

## 7. 推奨ポジショニング

**推奨名称:**

> プリプロセッサ対応レガシーCメトリクス証拠基盤

**推奨キャッチフレーズ:**

> 展開前の安定した基準値と、ビルド構成ごとの実効複雑度を分離する。

避けるべき主張:

- MISRA完全準拠を保証する
- 全てのプリプロセッサバリアントを網羅する
- コンパイラ拡張を完全に解析する
- 商用認証済みツールである
- マクロ起源を常に100%追跡できる

## 8. 公式資料

比較の証拠となる公式入口:

- [Perforce Helix QAC](https://help.perforce.com/qac/)
- [LDRA tool suite](https://ldra.com/ldra-tool-suite/)
- [GrammaTech CodeSonar](https://docs.grammatech.com/codesonar/)
- [SciTools Understand](https://scitools.com/understand/)
- [SonarSource C/C++ analysis](https://docs.sonarsource.com/sonarqube-server/analyzing-source-code/languages/c-family/)
- [Cppcheck manual](https://cppcheck.sourceforge.io/manual.pdf)
- [Cppcheck project](https://cppcheck.sourceforge.io/)
- [clang-tidy](https://clang.llvm.org/extra/clang-tidy/)
- [JSON Compilation Database](https://clang.llvm.org/docs/JSONCompilationDatabase.html)
- [LLVM license](https://llvm.org/LICENSE.txt)
- [TypeChef: Variability-Aware Parsing（OOPSLA 2011）](https://www.pl.informatik.uni-mainz.de/files/2019/04/oopsla11_typechef.pdf)
- [SuperC: Parsing All of C by Taming the Preprocessor（PLDI 2012）](https://paulgazzillo.com/papers/pldi12.pdf)
- [Lizard](https://pypi.org/pypi/lizard)
- [pmccabe](https://github.com/edadell/pmccabe)
- [GNU Complexity](https://www.gnu.org/software/complexity/manual/html_section/parsing.html)
- [srcMetrics](https://github.com/srcML/srcMetrics)
- [cppstats](https://www.se.cs.uni-saarland.de/projects/cppstats)

調査時点では外部ネットワークで公式ページ本文を取得できず、
各競合が本モデルを提供しないという証明はできない。
そのため本書では、特定機能の対応を断定せず「不明」「要ベンダー検証」とする。
