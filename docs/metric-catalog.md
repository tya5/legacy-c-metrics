# メトリクスカタログ

文書番号: LCM-CAT-001
状態: Draft

## 1. 共通規則

各メトリクスは次のスコープを持つ。

| スコープ | 対象 |
|---|---|
| S | 展開前ソース |
| P | プリプロセッサディレクティブ |
| M | マクロ定義・展開 |
| E | 展開後の特定ビルド構成 |
| D | 展開前と展開後の差分 |
| I | include・シンボル依存 |
| C | 認知・保守性 |
| EMB | 組み込み固有 |
| EXT | コンパイラ、リンカ、実行時証跡 |

共通フィールドは次である。

```text
id
name
scope
unit
formula_or_algorithm
applies_to
availability
build_profile_required
uncertainty
aggregation_policy
```

未算定の場合は推定値ではなく `unknown` と未解決理由を返す。
集約ポリシーは、sum/distribution/ratio/max-min/evidence-count/noneのいずれかを
各metric IDへ明示する。異なるビルド構成間の暗黙の集約は禁止する。

## 2. 実装フェーズ

| フェーズ | 内容 | 主な依存 |
|---|---|---|
| P1 | LOC、S/P/E/D、マクロ追跡、ネスト | Clang |
| P2 | 認知複雑度、依存、マクロ品質、履歴 | Clang AST、SQLite |
| P3 | 組み込み固有ソース指標、静的診断 | Clang診断、ターゲット属性 |
| P4 | コールグラフ、スタック、リンカ、カバレッジ | コンパイラ、リンカ、実行証跡 |

## 3. 基本規模

| ID | 指標 | スコープ | 単位 | フェーズ | 定義 |
|---|---|---|---|---|---|
| LOC | 総行数 | S | lines | P1 | ファイルの物理行数 |
| BLOC | 空行を除く行数 | S | lines | P1 | 空行以外の行数 |
| CLOC | コメント行数 | S | lines | P1 | コメントとして認識した行数 |
| SLOC | ソース行数 | S | lines | P1 | LOCから空行・コメント行を除く |
| STATEMENT_COUNT | 文数 | S/E | count | P1 | 解析対象スコープの文数 |
| FUNCTION_COUNT | 関数数 | S/E | count | P1 | 定義を検出した関数数 |
| MACRO_COUNT | マクロ定義数 | P/M | count | P1 | 同名再定義を含む定義数 |
| MACRO_CALL_COUNT | マクロ呼び出し数 | M/E | count | P1 | 展開前に記述された呼び出し数 |
| AVG_FUNCTION_LOC | 平均関数LOC | S | lines | P1 | 関数LOC合計 / 関数数 |
| MAX_FUNCTION_LOC | 最大関数LOC | S | lines | P1 | 最大関数LOC |

## 4. 展開前・展開後複雑度

| ID | 指標 | スコープ | 単位 | フェーズ | 定義 |
|---|---|---|---|---|---|
| S_COMPLEXITY | 展開前循環的複雑度 | S | points | P1 | 基準式で直接記述された分岐を計数 |
| S_MAX | 最大展開前複雑度 | S | points | P1 | 関数Sの最大値 |
| S_AVERAGE | 平均展開前複雑度 | S | points | P1 | 関数Sの算術平均 |
| S_TOTAL | 展開前複雑度合計 | S | points | P1 | 関数Sの合計 |
| S_BRANCH_COUNT | 展開前分岐数 | S | count | P1 | if、三項、論理演算等の分岐数 |
| S_LOOP_COUNT | 展開前ループ数 | S | count | P1 | while、do、for数 |
| S_CONDITION_COUNT | 展開前条件数 | S | count | P1 | 制御式の条件数 |
| E_COMPLEXITY | 展開後実効複雑度 | E | points | P1 | ビルド構成ごとに展開後ASTを計数 |
| E_NATIVE | ネイティブ由来分岐 | E | points | P1 | 展開前ソース由来 |
| E_MACRO | マクロ由来分岐 | E/M | points | P1 | 展開で生成された制御構造 |
| E_CONDITION | 条件選択由来分岐 | E/P | points | P1 | プリプロセッサ選択により有効となる分岐 |
| E_MAX | 最大実効複雑度 | E | points | P1 | 構成間の最大値 |
| E_MIN | 最小実効複雑度 | E | points | P1 | 構成間の最小値 |
| E_AVERAGE | 平均実効複雑度 | E | points | P1 | 構成間の算術平均 |
| E_RANGE | 実効複雑度幅 | D | points | P1 | E_MAX - E_MIN |
| E_CONFIG_COUNT | 差がある構成数 | D | count | P1 | 異なるE値を持つ構成数 |
| D_COMPLEXITY | 展開差分 | D | points | P1 | E_COMPLEXITY - S_COMPLEXITY |
| D_POSITIVE_COUNT | 増加構成数 | D | count | P1 | D > 0の構成数 |
| D_NEGATIVE_COUNT | 減少構成数 | D | count | P1 | D < 0の構成数 |
| D_MACRO_SHARE | マクロ由来比率 | D/M | ratio | P2 | E_MACRO / E_COMPLEXITY |
| D_CONDITION_SHARE | 条件選択比率 | D/P | ratio | P2 | E_CONDITION / E_COMPLEXITY |

基準式は要件仕様書で固定し、プロファイル名と式バージョンをスナップショットへ保存する。

## 5. 認知・保守性

| ID | 指標 | スコープ | 単位 | フェーズ | 定義 |
|---|---|---|---|---|---|
| COGNITIVE_COMPLEXITY | 認知複雑度 | S/E | points | P2 | ネスト、線形分岐、再帰構造を加味 |
| NESTING_DEPTH | 最大ネスト深度 | S/E | depth | P1 | 制御構造の最大ネスト |
| PARAMETER_COUNT | 引数数 | S | count | P1 | 関数宣言の引数数 |
| LOCAL_VARIABLE_COUNT | ローカル変数数 | S | count | P2 | スコープ内のローカル宣言数 |
| GLOBAL_ACCESS_COUNT | グローバル参照数 | S/I | count | P2 | グローバルシンボル参照数 |
| STATE_MUTATION_COUNT | 状態変更数 | S/E | count | P2 | 代入・インクリメント・ポインタ更新数 |
| RETURN_COUNT | return数 | S | count | P1 | 関数内return文数 |
| EXIT_POINT_COUNT | 終了地点数 | S | count | P2 | return、break等を含む実効終了地点 |
| CONTINUATION_COUNT | 継続制御数 | S | count | P2 | return、break、continue、goto数 |
| POINTER_DEREFERENCE_COUNT | ポインタ間接参照数 | S/E | count | P2 | 間接参照式数 |
| FAN_OUT | ファンアウト | I | count | P2 | 呼び出し先関数・参照シンボル数 |
| FAN_IN | ファンイン | I | count | P2 | 呼び出し元箇所数 |
| HALSTEAD_VOLUME | Halstead量 | S | score | P2 | 演算子・オペランド集合から算出 |
| MAINTAINABILITY_INDEX | 保守性指数 | C | 0-100 | P2 | LOC、複雑度、Halstead量の合成 |

## 6. プリプロセッサ・マクロ

| ID | 指標 | スコープ | 単位 | フェーズ | 定義 |
|---|---|---|---|---|---|
| P_COMPLEXITY | プリプロセッサ複雑度 | P | points | P1 | 条件ディレクティブと論理演算子で算出 |
| PP_BRANCH_COUNT | プリプロセッサ分岐数 | P | count | P1 | if/ifdef/ifndef数 |
| PP_ELIF_COUNT | elif数 | P | count | P1 | #elifディレクティブ数 |
| PP_DEPENDENCY_COUNT | 条件依存マクロ数 | P/M | count | P1 | 条件式に現れるマクロ名数 |
| PP_DEPTH | プリプロセッサネスト深度 | P | depth | P1 | 最大ネスト |
| PP_ACTIVE_BRANCH_COUNT | 有効分岐数 | P/E | count | P1 | 特定構成で選択された分岐数 |
| PP_VARIANT_COUNT | プリプロセッサバリアント数 | P/E | count | P2 | 定義集合から生成可能な有効バリアント数 |
| PP_UNDEFINED_MACRO_COUNT | 未定義参照数 | P/M | count | P1 | 展開または条件式で未解決となるマクロ数 |
| PP_DIRECTIVE_DENSITY | ディレクティブ密度 | P | ratio | P1 | ディレクティブ数 / SLOC |
| M_REFERENCE_COUNT | マクロ参照数 | M | count | P1 | 展開前呼び出し回数 |
| M_DEFINITION_COUNT | マクロ定義数 | M | count | P1 | 同名再定義を含む |
| M_REDEFINITION_COUNT | 再定義数 | M | count | P2 | 同一スコープでの再定義回数 |
| M_PARAMETER_COUNT | マクロ引数数 | M | count | P1 | function-likeマクロ引数数 |
| M_EXPANSION_TOKENS | 展開トークン数 | M/E | count | P1 | 展開後トークン数 |
| M_EXPANSION_DEPTH | 展開ネスト深度 | M/E | depth | P1 | 最大マクロ展開ネスト |
| M_CONTROL_CONTRIBUTION | 制御寄与数 | M/E | count | P1 | 展開後に生成された制御構造数 |
| M_EXPRESSION_CONTRIBUTION | 式寄与数 | M/E | count | P1 | 展開後式・演算子数 |
| M_STATEMENT_CONTRIBUTION | 文寄与数 | M/E | count | P1 | 展開後文数 |
| M_SOURCE_EXPANSION_RATIO | 展開比率 | M/E | ratio | P1 | 展開後トークン数 / 展開前トークン数 |
| M_UNUSED_COUNT | 未使用マクロ数 | M | count | P2 | 定義後に参照されないマクロ数 |
| M_SIDE_EFFECT_COUNT | 副作用疑い数 | M | count | P2 | 引数の複数評価等を検出 |
| M_MULTIPLE_EVALUATION_COUNT | 多重評価数 | M | count | P2 | 引数が複数回展開される箇所数 |
| PP_CONDITIONAL_RATIO | 条件付き行比率 | P | ratio | P2 | 条件付きソース行数 / 線形ソース行数 |

## 7. 依存・結合

| ID | 指標 | スコープ | 単位 | フェーズ | 定義 |
|---|---|---|---|---|---|
| INCLUDE_COUNT | 直接include数 | I | count | P2 | 直接includeディレクティブ数 |
| RECURSIVE_INCLUDE_COUNT | 再帰到達ヘッダー数 | I | count | P2 | 再帰的に到達するヘッダー数 |
| INCLUDE_FAN_OUT | includeファンアウト | I | count | P2 | ファイルの直接・間接ヘッダー数 |
| INCLUDE_FAN_IN | includeファンイン | I | count | P2 | 同一ヘッダーを参照するファイル数 |
| EXTERNAL_SYMBOL_COUNT | 外部シンボル数 | I | count | P2 | 定義外シンボル参照数 |
| HEADER_COUPLING | ヘッダー結合数 | I | count | P2 | 共通ヘッダー依存数 |
| DATA_COUPLING | データ結合数 | I | count | P2 | 共通グローバル経由の依存数 |
| CONTROL_COUPLING | 制御結合数 | I | count | P2 | 関数ポインタ等を介する依存数 |
| MACRO_COUPLING | マクロ結合数 | I/M | count | P2 | 共通マクロ参照数 |
| CIRCULAR_INCLUDE_COUNT | include循環数 | I | count | P2 | include依存で検出した循環数 |
| CIRCULAR_DEPENDENCY_COUNT | モジュール循環数 | I | count | P2 | モジュール依存で検出した循環数 |
| PUBLIC_API_COUNT | 公開API数 | I | count | P2 | `static`でない関数・公開シンボル数 |
| STATIC_FUNCTION_RATIO | static関数比率 | I | ratio | P2 | static関数数 / 関数総数 |

## 8. 組み込み固有

| ID | 指標 | スコープ | 単位 | フェーズ | 定義 |
|---|---|---|---|---|---|
| ISR_COUNT | 割込みハンドラ数 | EMB | count | P3 | 属性・命名・設定で判定したISR数 |
| ISR_COMPLEXITY | ISR複雑度 | EMB/E | points | P3 | ISRの展開後複雑度 |
| VOLATILE_ACCESS_COUNT | volatile参照数 | EMB/E | count | P3 | volatile変数への読み書き数 |
| REGISTER_ACCESS_COUNT | レジスタ操作数 | EMB/E | count | P3 | レジスタ型・MMIO参照数 |
| BIT_FIELD_COUNT | ビットフィールド数 | EMB | count | P3 | ビットフィールド宣言数 |
| BITWISE_EXPRESSION_COUNT | ビット演算式数 | EMB/E | count | P3 | ビット演算式数 |
| FIXED_WIDTH_TYPE_RATIO | 固定幅型比率 | EMB | ratio | P3 | 固定幅型宣言数 / 整数型宣言数 |
| HEAP_API_COUNT | heap API使用数 | EMB | count | P3 | malloc/free等の検出数 |
| RECURSIVE_CALL_COUNT | 再帰呼び出し数 | EMB/I | count | P3 | 直接・間接再帰の検出数 |
| BLOCKING_CALL_COUNT | ブロッキング呼び出し数 | EMB/I | count | P3 | プロファイル登録APIの使用数 |
| CALL_CHAIN_DEPTH | コールチェーン深度 | I/EXT | depth | P4 | コールグラフ上の最大深度 |
| REALTIME_PATH_DEPTH | リアルタイム経路深度 | EMB/I | depth | P4 | ISR等から到達する最大経路 |

## 9. コンパイラ・リンカ・実行証跡

| ID | 指標 | スコープ | 単位 | フェーズ | 追加証跡 |
|---|---|---|---|---|---|
| STACK_ALLOCATION_ESTIMATE | 推定スタック量 | EXT | bytes | P4 | コンパイラスタック情報またはプロファイル |
| STACK_ALLOCATION_MEASURED | 測定スタック量 | EXT | bytes | P4 | 実行時計測 |
| RECURSIVE_CALL_FEASIBLE | 再帰実行可能性 | EXT/I | boolean | P4 | コールグラフ |
| BINARY_SIZE | バイナリサイズ | EXT | bytes | P4 | リンカ成果物 |
| TEXT_SIZE | text領域サイズ | EXT | bytes | P4 | リンカマップ |
| BSS_SIZE | BSS領域サイズ | EXT | bytes | P4 | リンカマップ |
| DATA_SIZE | data領域サイズ | EXT | bytes | P4 | リンカマップ |
| COVERAGE_LINES | 行カバレッジ | EXT | ratio | P4 | gcov等 |
| COVERAGE_BRANCHES | 分岐カバレッジ | EXT | ratio | P4 | gcov等 |

推定値には `estimated=true`、測定値には `measured=true` を付ける。

## 10. 診断ルール

MISRA、CERT、AUTOSAR等はライブラリ本体ではなく診断プラグインとして扱う。

| カテゴリ | フェーズ | ソース |
|---|---|---|
| MISRA C違反 | P3/P4 | Clangプラグインまたは商用エンジン連携 |
| CERT C違反 | P3 | Clang診断または専用ルール |
| 未初期化変数 | P3 | Clang CFG |
| NULL・境界候補 | P3 | Clang/静的解析プラグイン |
| 書式文字列不一致 | P3 | Clang診断 |
| 禁止API | P3 | 品質プロファイル |

診断ルールには規格名、エディション、ルールID、severity、除外理由を保持する。
