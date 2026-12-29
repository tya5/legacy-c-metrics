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

§3-§9の「スコープ」列は、実装済みの指標は値のscope（テストで確かめる）。plannedの指標は分類で、実装の時に値のscopeに直す。

共通フィールドは次である。

```text
id
name
scope
unit
phase
definition
formula_version
aggregation_class
catalog_status
entity_kinds
inputs
```

`inputs`は、その指標の値を出すためにlcmへ渡す入力（ADR-087）で、`{"required": [...], "optional": [...]}`の二つの配列を持つ。`required`は、ないとその指標の値がどのentityでも利用できない入力。`optional`は、なくても値は出るが、あると値が変わるか増える入力。どちらの配列も下の表の順に並べる。`implemented`のmetricだけが持ち、`planned`のmetricは`—`（JSONでは持たない）。§3-§9の表では「入力」列に、`required`を`, `で区切って書き、`optional`はその後に`; 任意: `を付けて書く。どちらも空なら`なし`。他の指標の値から求める指標は、元の指標の入力も含める。S/Eの指標は、ビルド構成がなくてもSの値が出るので、`compile_commands`は`optional`である。

| 名前 | 渡し方 |
|---|---|
| `compile_commands` | `--compile-commands`・`[[profiles]]`の`compile_commands` |
| `stack_usage` | `--stack-usage`・`[[profiles]]`の`stack_usage`（コンパイラの`.su`） |
| `coverage` | `--coverage`・`[[profiles]]`の`coverage`（LCOV） |
| `artifacts` | `--artifact`・`[[profiles]]`の`artifacts`（リンク後のELF） |
| `modules` | `[[modules]]` |
| `isr_names`・`heap_apis`・`blocking_apis`・`register_types`・`register_variables` | `[embedded]`の同じ名前のキー |

SARIFと`[rules]`は指標ではなくfinding（ADR-069・ADR-076）の入力なので、`inputs`には入らない。
`formula_version`は、ADR-004が名前を付けた式を使うmetricではその名前（S_COMPLEXITY、S_MAX、S_AVERAGE、S_TOTAL、
E_COMPLEXITY、E_SOURCE、E_MACRO_BODY、E_BUILTIN_OR_GENERATED、E_UNRESOLVED、E_MAX、E_MIN、E_AVERAGE、E_RANGE、
D_COMPLEXITYは`LCM-BC-v1`、P_COMPLEXITYは`LCM-PC-v1`、COGNITIVE_COMPLEXITYは`LCM-COG-v1`、
MAINTAINABILITY_INDEXは`MAINTAINABILITY_INDEX_V1`）、それ以外は`<metric ID>/v1`とする。定義を変更したら版を上げる。
不確実性・未解決数は定義ではなく値レコードに持つ。

`entity_kinds`は、そのmetricが値を持つentityの種類（`file`、`function`、`macro`、`record`、`variable`、`artifact`をこの順に）。§3-§9の表では「entity」列に`/`でつなぐ。`implemented`のmetricだけが持ち、`planned`のmetricは決まっていないので`—`とする（JSONでは持たない）。値がentityではなくモジュールのグループに付く`CIRCULAR_DEPENDENCY_COUNT`（ADR-057）は、スナップショットに値を持たないので空の配列（JSONは`[]`）で、表では`なし`と書く。スナップショットの値の`entity_kind`は、そのmetricの`entity_kinds`に含まれるものだけである（テストで確かめる）。
`catalog_status`は`implemented`または`planned`。スナップショットへは`implemented`のmetricだけを出力する（FR-011）。
解析値ごとの`availability`/`unavailable_reason`はカタログではなく値レコードに持つ（ADR-006）。
`S_COMPLEXITY`（`LCM-BC-v1`）は範囲を確定した各関数に1件出力する。E/D（E_COMPLEXITY、起源内訳、E_CONDITIONAL_ACTIVE_COUNT、D_COMPLEXITY）は`--compile-commands`で与えたビルド構成ごとに、`build_profile_id`つきで関数単位に出力する（ADR-016）。

未算定の場合は推定値ではなく `unknown` と未解決理由を返す。
`aggregation_class`は§11の集約分類のいずれか一つを各metric IDへ明示する。異なるビルド構成間の暗黙の集約は禁止する。

## 2. 実装フェーズ

| フェーズ | 内容 | 主な依存 |
|---|---|---|
| P1 | LOC、S/P/E/D、マクロ追跡、ネスト | Clang |
| P2 | 認知複雑度、依存、マクロ品質、履歴 | Clang AST、SQLite |
| P3 | 組み込み固有ソース指標、静的診断 | Clang診断、ターゲット属性 |
| P4 | コールグラフ、スタック、リンカ、カバレッジ | コンパイラ、リンカ、実行証跡 |

## 3. 基本規模

| ID | 指標 | スコープ | 単位 | entity | 入力 | フェーズ | 定義 |
|---|---|---|---|---|---|---|---|
| LOC | 総行数 | S | lines | file | なし | P1 | ファイルの物理行数 |
| BLOC | 空行を除く行数 | S | lines | file | なし | P1 | 空白文字だけで、かつトークンに覆われない行を除く物理行数（ADR-004） |
| CLOC | コメント行数 | S | lines | file | なし | P1 | コメントトークンに覆われる物理行数（コードとの混在を含む、ADR-004） |
| SLOC | ソース行数 | S | lines | file | なし | P1 | コードトークンに覆われる物理行数（コメントとの混在を含む、ADR-004） |
| STATEMENT_COUNT | 文数 | S/E | count | function | 任意: compile_commands | P1 | 関数本体のCの文の数。宣言文・式文・if・switch・while・do・for・goto・continue・break・return・asmを数え、複合文・空文・ラベル・elseは数えない（ADR-030） |
| FUNCTION_COUNT | 関数数 | S/E | count | file | 任意: compile_commands | P1 | 定義を検出した関数数 |
| AVG_FUNCTION_LOC | 平均関数LOC | S | lines | file | なし | P1 | 関数LOC合計 / 関数数 |
| MAX_FUNCTION_LOC | 最大関数LOC | S | lines | file | なし | P1 | 最大関数LOC |
| FUNCTION_LOC | 関数LOC | S | lines | function | なし | P1 | 関数の開始宣言トークンから対応する終端`}`までのinclusive物理行数（ADR-004） |

## 4. 展開前・展開後複雑度

| ID | 指標 | スコープ | 単位 | entity | 入力 | フェーズ | 定義 |
|---|---|---|---|---|---|---|---|
| S_COMPLEXITY | 展開前分岐複雑度 | S | points | function | なし | P1 | 全条件アームの直接記述を`LCM-BC-v1`で計数 |
| S_MAX | 最大展開前複雑度 | S | points | file | なし | P1 | 関数Sの最大値 |
| S_AVERAGE | 平均展開前複雑度 | S | points | file | なし | P1 | 関数Sの算術平均 |
| S_TOTAL | 展開前複雑度合計 | S | points | file | なし | P1 | 関数Sの合計 |
| S_BRANCH_COUNT | 展開前分岐数 | S | count | function | なし | P1 | if文数 + switch内case/defaultラベル数 + 三項演算子数 |
| S_LOOP_COUNT | 展開前ループ数 | S | count | function | なし | P1 | while文数 + do文数 + for文数 |
| S_CONDITION_COUNT | 展開前条件数 | S | count | function | なし | P1 | 論理演算子（&&と論理OR）の数。S_COMPLEXITY = 1 + S_BRANCH_COUNT + S_LOOP_COUNT + S_CONDITION_COUNT |
| E_COMPLEXITY | 展開後実効分岐複雑度 | E | points | function | compile_commands | P1 | ビルド構成ごとに展開後ASTを`LCM-BC-v1`で計数 |
| E_SOURCE | ソース記述トークン由来分岐 | E | points | function | compile_commands | P1 | 判定トークンが入力ソースに記述されている |
| E_MACRO_BODY | マクロ置換リスト由来分岐 | E | points | function | compile_commands | P1 | 判定トークンがマクロ置換リストから生成 |
| E_BUILTIN_OR_GENERATED | 組み込み/生成起源分岐 | E | points | function | compile_commands | P1 | コンパイラ組み込み等から生成され、別起源へ分類不能 |
| E_UNRESOLVED | 起源未解決分岐 | E | points | function | compile_commands | P1 | 判定トークンの起源を確定できない |
| E_CONDITIONAL_ACTIVE_COUNT | 条件アーム内の実効分岐 | E | count | function | compile_commands | P1 | 選択された条件アーム内の分岐。E加算内訳ではない |
| E_MAX | 最大実効複雑度 | E | points | function | compile_commands | P1 | 構成間の最大値 |
| E_MIN | 最小実効複雑度 | E | points | function | compile_commands | P1 | 構成間の最小値 |
| E_AVERAGE | 平均実効複雑度 | E | points | function | compile_commands | P1 | 構成間の算術平均 |
| E_RANGE | 実効複雑度幅 | D | points | function | compile_commands | P1 | E_MAX - E_MIN |
| E_CONFIG_COUNT | 異なるE値の数 | D | count | function | compile_commands | P1 | 対象関数のE_COMPLEXITYが構成間で取る異なる値の数。全構成で一致すれば1 |
| D_COMPLEXITY | 展開差分 | D | points | function | compile_commands | P1 | E_COMPLEXITY - S_COMPLEXITY |
| D_POSITIVE_COUNT | 増加構成数 | D | count | function | compile_commands | P1 | D > 0の構成数 |
| D_NEGATIVE_COUNT | 減少構成数 | D | count | function | compile_commands | P1 | D < 0の構成数 |
| D_MACRO_SHARE | マクロ由来比率 | D | ratio | function | compile_commands | P2 | 同じエンティティ・構成のE_MACRO_BODY / E_COMPLEXITY。両方がavailableのときだけ値を出し、どちらかが利用不可なら同じ可用性（分母、分子の順に最初のもの）。E_COMPLEXITYが0ならnot_applicable（ADR-053） |
| D_CONDITION_SHARE | 条件選択比率 | D | ratio | function | compile_commands | P2 | 同じエンティティ・構成のE_CONDITIONAL_ACTIVE_COUNT / E_COMPLEXITY。可用性と分母0はD_MACRO_SHAREと同じ。起源別内訳と重複するため、D_MACRO_SHAREと加算不可（ADR-053） |

基準式は要件仕様書で固定し、プロファイル名と式バージョンをスナップショットへ保存する。
基本式は`LCM-BC-v1`であり、標準McCabe式との数値互換性を主張しない。

E_MAX、E_MIN、E_AVERAGE、E_RANGE、E_CONFIG_COUNT、D_POSITIVE_COUNT、D_NEGATIVE_COUNTは`lcm analyze --profile-stats`指定時だけ、関数ごとに構成をまたいで計算する（FR-030）。その関数のEがnot_applicableの構成と、コンパイルDBにそのファイルのエントリがない構成（その構成ではビルドしない）は対象から外す。残る構成のどれかでEがavailableでなければ、7つとも最初のその構成の状態・理由とし、一部の構成だけで計算しない。残る構成がなければnot_applicable。

## 5. 認知・保守性

| ID | 指標 | スコープ | 単位 | entity | 入力 | フェーズ | 定義 |
|---|---|---|---|---|---|---|---|
| COGNITIVE_COMPLEXITY | 認知複雑度 | S/E | points | function | 任意: compile_commands | P2 | `LCM-COG-v1`。制御構造は1+深さ、`else`は1、論理演算子（&&と論理OR）の列は1つの式ごとに最初と種類の変わり目で加算（ADR-039） |
| NESTING_DEPTH | 最大ネスト深度 | S/E | depth | function | 任意: compile_commands | P1 | if/switch/while/do/forの本体の最大入れ子数。関数本体直下の制御構造が1。else ifは同じ深さ。制御構造がなければ0 |
| PARAMETER_COUNT | 引数数 | S | count | function | なし | P1 | 関数定義の仮引数数。`(void)`は0、`...`は数えない |
| LOCAL_VARIABLE_COUNT | ローカル変数数 | E | count | function | compile_commands | P2 | 関数本体のSTATEMENT_COUNTのEと同じ走査で出会う宣言文（forの初期化部と文式の中を含む）が定義するブロックスコープの変数の数。staticのローカル変数は数え、externのブロックスコープの宣言・関数の宣言・typedef・タグ・列挙子・仮引数は数えない。複数の宣言子はそれぞれ1つ。マクロの展開から来た宣言も数える（ADR-049） |
| GLOBAL_ACCESS_COUNT | グローバル参照数 | E | count | function | compile_commands | P2 | ファイルスコープの変数（externとファイルスコープのstaticを含み、関数内のstaticを除く）を参照する式の出現数。読み書きを区別しない（ADR-044） |
| STATE_MUTATION_COUNT | 状態変更数 | E | count | function | compile_commands | P2 | 代入演算子（=と複合代入）と前置・後置の++・--の数。初期化子つきの宣言は数えない（ADR-044） |
| RETURN_COUNT | return数 | S | count | function | なし | P1 | 関数内return文数 |
| EXIT_POINT_COUNT | 終了地点数 | E | count | function | compile_commands | P2 | 展開後のASTのReturnStmtの数、呼び先が戻らない関数呼び出し（宣言または呼び先の式の関数型がnoreturn。sizeof等の評価されない式の中は除く）の数、本体の終わりまで落ちて戻る経路があれば1の和（Clang 18のCFGで判定）。break・continue・gotoは数えない。到達できないreturnと戻らない呼び出しも数える。構成ごと、Eだけ（ADR-061） |
| CONTINUATION_COUNT | 継続制御数 | S/E | count | function | 任意: compile_commands | P2 | 関数本体のreturn・break・continue・goto（計算型gotoも）の文の数。Sは展開前の字句、Eは構成ごとの展開後のAST（マクロ由来も数える）（ADR-043） |
| POINTER_DEREFERENCE_COUNT | ポインタ間接参照数 | E | count | function | compile_commands | P2 | 単項*（関数を指すポインタへのものを除く）、->、ポインタ型の値への添字の数。配列型への添字と関数ポインタの呼び出しは数えない（ADR-044） |
| FAN_OUT | ファンアウト | I | count | function | compile_commands | P2 | 構成の呼び出しグラフで、関数から直接の辺がある異なる呼び出し先のノード（解析した関数、名前だけの外部ノード、外部リンケージの定義が2つ以上ある名前）の数。関数ポインタを通した間接呼び出しは含めない（ADR-046） |
| FAN_IN | ファンイン | I | count | function | compile_commands | P2 | 構成で解析したすべての関数から、この関数への直接の呼び出しの数（呼び出し箇所の数）（ADR-046） |
| HALSTEAD_VOLUME | Halstead量 | S | score | function | なし | P2 | 関数の範囲（頭部の始まりから本体の`}`まで）にある書かれたままのトークン（ディレクティブとコメントを除く）を演算子とオペランドに分け、標準のvolume式で求める。条件グループの各アームを1回ずつ数え、マクロの呼び出しは書かれたとおりに読む。演算子は綴りで区別し（`(`は呼び出しのときだけ、`[`は`[]`、`?`は`?:`、`,`・`;`・`{`・`}`・`...`は数えない）、リテラルは型と正規化した値で区別する。可用性はS_COMPLEXITYと同じ、n=0ならnot_applicable（ADR-052） |
| MAINTAINABILITY_INDEX | 保守性指数 | C | 0-100 | function | なし | P2 | `MAINTAINABILITY_INDEX_V1`の式（Volumeは同じ関数のHALSTEAD_VOLUME、BCは同じ関数のS_COMPLEXITY、SLOCは関数の範囲の中のSLOCの行数）を関数ごとに0-100へ丸めずに求める。入力が利用不可なら同じ可用性、Volume<=0またはSLOC<=0ならnot_applicable。集約は関数の分布（ADR-052） |

## 6. プリプロセッサ・マクロ

| ID | 指標 | スコープ | 単位 | entity | 入力 | フェーズ | 定義 |
|---|---|---|---|---|---|---|---|
| P_COMPLEXITY | プリプロセッサ複雑度 | P | points | file/function | なし | P1 | `LCM-PC-v1`で条件ディレクティブと論理演算子を算出 |
| PP_BRANCH_COUNT | プリプロセッサ分岐数 | P | count | file/function | なし | P1 | if/ifdef/ifndef数 |
| PP_ELIF_COUNT | elif数 | P | count | file/function | なし | P1 | #elif・#elifdef・#elifndefディレクティブ数（ADR-034） |
| PP_DEPENDENCY_COUNT | 条件依存マクロ数 | P | count | file | なし | P1 | ファイル内の#if/#elifの式に現れる識別子と#ifdef/#ifndef/#elifdef/#elifndefの対象名の異なり数。definedと、__has_で始まる組み込み演算子名は除く（条件が依存するマクロ） |
| PP_DEPTH | プリプロセッサネスト深度 | P | depth | file/function | なし | P1 | 条件グループの最大入れ子数。関数の値は関数の範囲内で始まったグループだけを数える |
| PP_ACTIVE_BRANCH_COUNT | 有効分岐数 | E | count | file/function | compile_commands | P1 | その構成のどれかの翻訳単位で選ばれた条件アーム（#if/#ifdef/#ifndef/#elif/#elifdef/#elifndef/#elseが始める範囲）の異なる数（ADR-027） |
| PP_VARIANT_COUNT | プリプロセッサバリアント数 | E | count | file | compile_commands | P2 | その構成でファイルを読んだ翻訳単位ごとに、ファイルの条件グループで選ばれたアームの集合（PP_ACTIVE_BRANCH_COUNTが和集合を取る前の翻訳単位ごとの集合。同じ翻訳単位で何度読んでも和集合）を作り、その異なる集合の数。条件グループのないファイルと、1つの翻訳単位だけが読むファイルは1。値が2以上のヘッダーは、同じ構成の中で翻訳単位によって違う形にコンパイルされている。可用性はPP_ACTIVE_BRANCH_COUNTと同じ（ADR-063） |
| PP_UNDEFINED_MACRO_COUNT | 未定義参照数 | M | count | file | compile_commands | P1 | その構成で評価された#if/#elifの式に現れ、評価の時点でマクロとして定義されていなかった識別子の、異なる名前の数。definedの被演算子と__has_で始まる組み込み演算子は除く（ADR-027） |
| PP_DIRECTIVE_DENSITY | ディレクティブ密度 | P | ratio | file | なし | P1 | ディレクティブ数 / SLOC |
| M_REFERENCE_COUNT | マクロ参照数 | M | count | macro | compile_commands | P1 | その構成でClangがこの定義を展開した呼び出しのうち、名前トークンが解析対象ファイルに書かれている位置の異なる数（ADR-026） |
| M_DEFINITION_COUNT | マクロ定義数 | M | count | file | なし | P1 | ファイル内の#defineディレクティブ数。全条件アームを数え、同名の再定義も1件ずつ数える。#undefは数えない |
| M_REDEFINITION_COUNT | 再定義数 | M | count | file | compile_commands | P2 | ファイル内の#defineのうち、構成のどれかの翻訳単位で処理された時点で同名の別の定義が有効で、置換リストが同一でなかったものの数（-Wmacro-redefinedの対象） |
| M_PARAMETER_COUNT | マクロ引数数 | M | count | macro | なし | P1 | function-likeマクロの仮引数の数。...とname...は1つと数える。object-likeはnot_applicable（ADR-026） |
| M_EXPANSION_TOKENS | 展開トークン数 | M | count | macro | compile_commands | P1 | 定義のソース呼び出しごとに、その呼び出しが最終的に生成したトークン数の和（ADR-029） |
| M_EXPANSION_DEPTH | 展開ネスト深度 | M | depth | macro | compile_commands | P1 | 定義のソース呼び出しの展開ネストの最大。定義の展開を1とする（ADR-029） |
| M_CONTROL_CONTRIBUTION | 制御寄与数 | M | count | macro | compile_commands | P1 | その構成の関数のE点のうち、起源がmacro_replacementでspelling locationが定義の置換リストの中にある点の数（ADR-029） |
| M_EXPRESSION_CONTRIBUTION | 式寄与数 | M | count | macro | compile_commands | P1 | その構成の関数本体の演算子の式のうち、演算子のトークンのspelling locationが定義の置換リストの中にあるものの数（ADR-030） |
| M_STATEMENT_CONTRIBUTION | 文寄与数 | M | count | macro | compile_commands | P1 | その構成の関数のEのSTATEMENT_COUNTに数えた文のうち、最初のトークンのspelling locationが定義の置換リストの中にあるものの数（ADR-030） |
| M_CONTINUATION_CONTRIBUTION | 継続制御寄与数 | M | count | macro | compile_commands | P2 | その構成の関数のEのCONTINUATION_COUNTに数えた文のうち、キーワードのspelling locationが定義の置換リストの中にあるものの数（ADR-043） |
| M_SOURCE_EXPANSION_RATIO | 展開比率 | M | ratio | macro | compile_commands | P1 | M_EXPANSION_TOKENS / 同じソース呼び出しの書かれたトークン数の和。ソース呼び出しがなければnull（ADR-029） |
| M_UNRESOLVED_EXPANSION_COUNT | 未解決展開数 | M/E | count | file/macro | compile_commands | P1 | 展開元・展開先のソース位置対応を確定できないマクロ展開数 |
| MACRO_TRACE_COVERAGE | マクロ起源追跡率 | M/E | ratio | function/macro | compile_commands | P1 | resolved_macro_origin_points / (resolved + unresolved_macro_origin_points)。分母0はnull（ADR-002） |
| M_UNUSED_COUNT | 未使用マクロ数 | M | count | file | compile_commands | P2 | ファイル内のマクロ定義のうち、構成で参照が0で、defined・#ifdef・#ifndef・#elifdef・#elifndefのどれでも調べられず、include guardでもないものの数 |
| M_SIDE_EFFECT_COUNT | 副作用疑い数 | M | count | macro | compile_commands | P2 | ソース呼び出しのうち、2回以上展開される仮引数の実引数に代入・複合代入・++・--・呼び出しの形があるものの数 |
| M_MULTIPLE_EVALUATION_COUNT | 多重評価数 | M | count | macro | なし | P2 | function-likeマクロの仮引数のうち、置換リストの#・##の被演算子でない位置に2回以上現れるものの数 |
| PP_CONDITIONAL_RATIO | 条件付き行比率 | P | ratio | file | なし | P2 | SLOCの行のうち、条件グループのアームの中にある行の数 / SLOC。アームの中は、アームを始めるディレクティブの最後の物理行より後で、同じグループの次のディレクティブの最初の物理行より前。入れ子のグループのディレクティブの行も外側のアームの行。include guardはアームとみなさず、#if 0のアームは数える。SLOCが0ならnot_applicable（ADR-047） |

P_COMPLEXITY、PP_BRANCH_COUNT、PP_ELIF_COUNT、PP_DEPTHはファイルと関数の両方で出す。関数の値は、関数の物理範囲（開始宣言トークンから対応する終端`}`まで、ADR-004）の中にある条件ディレクティブだけで計算する。PP_DEPTHは範囲内で開始した`#if`グループの最大入れ子数とし、範囲の外で開いたグループ（関数定義全体を囲む`#if`等）は数えない。範囲内に条件ディレクティブがなければP_COMPLEXITYは1、ほかは0。

## 7. 依存・結合

| ID | 指標 | スコープ | 単位 | entity | 入力 | フェーズ | 定義 |
|---|---|---|---|---|---|---|---|
| INCLUDE_COUNT | 直接include数 | I | count | file | compile_commands | P2 | 構成で処理された、ファイルに書かれた#include・#include_nextディレクティブの異なる位置の数 |
| RECURSIVE_INCLUDE_COUNT | 再帰到達ヘッダー数 | I | count | file | compile_commands | P2 | 構成のincludeグラフで、ファイルから辺をたどって到達する自分以外の異なるノードの数（解析対象ファイルの先だけたどる） |
| INCLUDE_FAN_OUT | includeファンアウト | I | count | file | compile_commands | P2 | 構成のincludeグラフで、ファイルから直接の辺がある異なるノード（ルート外のファイルは書かれた名前ごとの外部ノード）の数 |
| INCLUDE_FAN_IN | includeファンイン | I | count | file | compile_commands | P2 | 構成のincludeグラフで、ファイルへ直接の辺を持つ異なる解析対象ファイルの数 |
| EXTERNAL_SYMBOL_COUNT | 外部シンボル数 | I | count | file | compile_commands | P2 | 構成ごとに、ファイルに書かれたコード（関数の本体とファイルスコープの変数の初期化子）が名前で参照するファイルスコープの関数・変数（call・address・data）のうち、外部リンケージで、参照先の定義がこのファイルにないものの異なる名前の数（外部ノード・ambiguous・他の解析したファイルの定義を含む）（ADR-055） |
| HEADER_COUPLING | ヘッダー結合数 | I | count | file | compile_commands | P2 | 構成ごとに、その構成の翻訳単位のうち、プリプロセスでこのファイルを読んだもの（このファイルが主ファイルである翻訳単位を除く）の数。主ファイルとしてだけ使われるファイルは0（ADR-060） |
| DATA_COUPLING | データ結合数 | I | count | file | compile_commands | P2 | 構成ごとに、ファイルに書かれたコードのdataの参照（変数の読み書き・アドレス取得）の参照先の定義を持つ、このファイル以外の解析したファイルの異なる数（ambiguousは数えない）（ADR-055） |
| CONTROL_COUPLING | 制御結合数 | I | count | file | compile_commands | P2 | 構成ごとに、ファイルに書かれたコードのaddressの参照（関数を直接呼び出し以外で使う）の参照先の定義を持つ、このファイル以外の解析したファイルの異なる数（ambiguousは数えない）（ADR-055） |
| VARIABLE_FUNCTION_COUNT | 変数を参照する関数数 | I | count | variable | compile_commands | P2 | 構成ごとに、ファイルスコープの変数を名前で参照する異なる関数の数（変数の初期化子は数えない）（ADR-085） |
| VARIABLE_FILE_COUNT | 変数を参照するファイル数 | I | count | variable | compile_commands | P2 | 構成ごとに、ファイルスコープの変数への参照が書かれている異なるファイルの数（変数の初期化子を含む）（ADR-085） |
| VARIABLE_WRITER_FILE_COUNT | 変数に書くファイル数 | I | count | variable | compile_commands | P2 | 構成ごとに、ファイルスコープの変数へのwriteかread_writeの参照が書かれている異なるファイルの数（アドレスを通した書き込みは含まない）（ADR-085） |
| MACRO_COUPLING | マクロ結合数 | I | count | file | compile_commands | P2 | 構成ごとに、このファイルに書かれた位置（呼び出しの名前トークンの位置。#if/#elifの式の中を含む）で展開されたマクロのうち、定義が別の解析したファイルにあるものの、定義のファイルの異なる数（-D・組み込み・--rootの外のマクロは数えない）（ADR-060） |
| CIRCULAR_INCLUDE_COUNT | include循環数 | I | count | file | compile_commands | P2 | 構成のincludeグラフで、ファイルが2つ以上の解析対象ファイルからなる強連結成分に属するか自分への辺を持てば1、そうでなければ0 |
| CIRCULAR_DEPENDENCY_COUNT | モジュール循環数 | I | count | なし | compile_commands, modules | P2 | 構成ごとのモジュールの依存グラフ（モジュールのファイルが、`#include`・関数の呼び出し・関数のaddress参照・変数のdata参照で別のモジュールのファイルを指す辺）で、そのモジュールと同じ強連結成分にあるほかのモジュールの数（循環がなければ0）。値はファイルではなくモジュールのグループに付き、`lcm report --group-by module`だけが出す（ADR-057） |
| PUBLIC_API_COUNT | 公開API数 | I | count | file | compile_commands | P2 | ファイルに書かれた定義のうち、構成でClangが外部リンケージとする関数の定義（FUNCTION_COUNTのEで数える関数）と、ファイルスコープの変数の定義の数。extern だけの宣言は数えない。仮定義はその翻訳単位の定義として1つ。マクロで隠れるリンケージ（#define PRIVATE static）は展開後の判定で見る。ヘッダーの定義は翻訳単位をまたいでADR-024のまとめ方で1つ（ADR-051） |
| STATIC_FUNCTION_RATIO | static関数比率 | I | ratio | file | compile_commands | P2 | ファイルの関数の定義のうち、構成でClangが内部リンケージとするもの（static。static inlineを含む）の数 / 関数の定義の数（FUNCTION_COUNTのEで数えるものと同じ集合）。関数の定義が0ならnot_applicable（ADR-051） |

### 7.1 データ構造

struct/union定義を型entity（`entity_kind=record`）として計測する（FR-039、ADR-008）。
Sは全条件アームのmember、Eはprofileで有効なmemberを数える。

| ID | 指標 | スコープ | 単位 | entity | 入力 | フェーズ | 定義 |
|---|---|---|---|---|---|---|---|
| RECORD_TYPE_COUNT | record型定義数 | S/E | count | file | 任意: compile_commands | P2 | ファイルに書かれた、本体を持つstruct/unionの定義の数。全条件アームの定義を数え、匿名・入れ子・関数の本体の中の定義も含む。typedef aliasは数えない。定義の本体の波括弧の対応がアームによって決まらないときはunknown（ADR-054）。Eは、その構成でClangが定義として読んだ、そのファイルの定義の数（ADR-059） |
| TYPE_MEMBER_COUNT | member数 | S/E | count | record | 任意: compile_commands | P2 | recordの直接のmember宣言子の数（`int a, b;`は2）。全条件アームに書かれたものを一度ずつ数える。宣言子のない匿名の入れ子struct/unionは1 memberで、その中身は入れ子のrecordに帰属する。名前のないビットフィールドは数えない（ADR-054）。Eは、その構成でClangが読んだ定義のFieldDeclの数（匿名の入れ子は1、名前のないビットフィールドは数えない。ADR-059） |
| TYPE_NESTING_DEPTH | by-value入れ子深度 | E | depth | record | compile_commands | P2 | 1 + by-value record member（配列を含む）の最大深度。record memberがなければ1。pointerは辿らない。memberの型の定義が解析対象の外でもClangの定義から求める（ADR-059） |
| TYPE_POINTER_INDIRECTION_MAX | 最大pointer段数 | S/E | depth | record | 任意: compile_commands | P2 | memberの宣言子に書かれた`*`の数の最大。関数ポインタの仮引数リストの中の`*`と、typedef名の後ろに隠れたポインタは数えない。memberがなければ0（ADR-054）。Eは、memberの正準型（typedefをたどる）を外側からポインタと配列をたどったときのポインタの段数の最大（配列は透過、関数型で止める。`int **(*q)[2]`は3。ADR-059） |
| TYPE_ARRAY_DIMENSION_MAX | 最大配列次元 | S/E | depth | record | 任意: compile_commands | P2 | memberの宣言子に書かれた`[ … ]`の数の最大（`[]`も1）。仮引数リストの中は数えない。memberがなければ0（ADR-054）。Eは、memberの正準型の外側から続く配列の段数の最大（ポインタで止める。`int a[2][3]`は2、`int (*p)[3]`は0。ADR-059） |
| TYPE_FAN_OUT | 型ファンアウト | I | count | record | compile_commands | P2 | 構成ごとに、recordのmember（FieldDecl。匿名の入れ子を含む）の正準型を外側から配列とポインタでたどった先（関数型で止める）の定義がrecordエンティティであるものの異なる数（自分を含む）。ヘッダーのrecordは読んだ翻訳単位ごとのmemberの行き先の和集合（定義の見えない翻訳単位は辺を否定しない）。root外・定義の見えない型は数えない（ADR-062） |
| TYPE_FAN_IN | 型ファンイン | I | count | record | compile_commands | P2 | 構成ごとに、型依存グラフでこのrecordへの辺を持つ、このrecord以外のrecordの異なる数（ADR-062） |
| TYPE_CYCLE_COUNT | 型依存循環数 | I | count | file | compile_commands | P2 | 構成ごとに、型依存グラフで、このファイルのrecordを含む2つ以上のrecordからなる強連結成分の数と、このファイルのrecordで自分への辺を持ち、ほかのrecordと強連結成分をなさないものの数の和（ADR-062） |

## 8. 組み込み固有

| ID | 指標 | スコープ | 単位 | entity | 入力 | フェーズ | 定義 |
|---|---|---|---|---|---|---|---|
| ISR_COUNT | 割込みハンドラ数 | E | count | file | compile_commands; 任意: isr_names | P3 | その構成でそのファイルに定義のある関数のうち、ISRと判定したものの数。ISRは、その構成のターゲットでClangが割り込みハンドラの属性（ARM・RISC-V・x86・MSP430・AVRのinterrupt、AVRのsignal、M68kのinterrupt）として受け付けたものがあるか、関数のClangの名前がlcm.tomlの[embedded]のisr_names（*だけを特殊文字とするパターン）のどれかに合う関数。判定はEの値によらない（Eが利用不可・未解決の関数も判定する）。判定がunknownの関数、ヘッダーで翻訳単位により判定が違う関数、コンパイルされるか分からない関数（unmatched_function）があれば、その理由でunknown。構成がファイルを解析も読みもしないとき、エラーでEが出ないときはFUNCTION_COUNTのEと同じ。構成ごと、Eだけ（ADR-068） |
| ISR_COMPLEXITY | ISR複雑度 | E | points | function | compile_commands; 任意: isr_names | P3 | ISRと判定した関数（判定はISR_COUNTと同じ）の、その構成のE_COMPLEXITYの値と可用性（Eが利用不可でも、ISRなら根拠を持つ）。ISRでなければnot_applicable。関数の宣言（定義では本体の前まで）に書かれた属性をClangが知らない・そのターゲットでは無視したと警告した（-Wunknown-attributes・-Wignored-attributes）関数はunknown/unsupported_language_extension、ヘッダーの関数で読んだ翻訳単位により判定が違えばunknown/translation_unit_dependent、一つの翻訳単位が同じ定義を複数回読み、読み込みにより判定が違えばunknown/inclusion_dependent（ADR-083）。判定の根拠（attribute・nameと詳細）をスナップショットに持つ。構成ごと、Eだけ（ADR-068） |
| VOLATILE_ACCESS_COUNT | volatile参照数 | E | count | function | compile_commands | P3 | 関数本体の評価される式（STATE_MUTATION_COUNTと同じ木。評価しない式の中は除き、文式の中とマクロ由来を含む）のアクセスのうち、対象の型がvolatile修飾されているものの数。アクセスは、値の読み出し（左辺値から値への変換）、単純代入の左辺への書き込み、複合代入の左辺と++・--の対象への読み書き（演算子1つで1アクセス）。volatileな構造体のmemberを含む。アクセスの列挙（位置・種類・マクロ）をスナップショットに持つ。構成ごと、Eだけ（ADR-065） |
| REGISTER_ACCESS_COUNT | レジスタ操作数 | E | count | function | compile_commands; 任意: register_types, register_variables | P3 | 関数本体の評価される式のアクセス（VOLATILE_ACCESS_COUNTと同じ）のうち、対象がレジスタであるものの数（volatileかどうかは問わない）。対象から、メンバー参照の左辺、添字のポインタ・配列の側、単項*の被演算子、型がポインタの+・-のポインタの側を、括弧とキャストを外してたどった先が整数の定数式なら固定アドレス（((T *) BASE)->member、*(volatile uint32_t *)0x40021000、((volatile uint32_t *)0x4000)[i]、*((volatile uint32_t *)0x4000 + 1)。アドレス0も含む）。lcm.tomlの[embedded]のregister_types（isr_namesと同じパターン）に合う名前の型（typedefの連なりのtypedef名か、構造体・共用体のタグ名。->の左辺ではポインタが指す型）のオブジェクトをたどる途中で通るもの、register_variablesに合う名前の変数にたどり着くものもレジスタ（既定の登録はない。GPIO_TypeDef *gpio = GPIOA; gpio->ODR = 1;、extern volatile uint32_t PORTA;）。登録がなければ、ポインタの変数・memberを通したアクセス、リンカやコンパイラ固有の配置で置いた変数は数えない。どの規則（address・type・variable）とパターンで当たったかを列挙に持つ。構成ごと、Eだけ（ADR-065、ADR-071） |
| BIT_FIELD_COUNT | ビットフィールド数 | E | count | record | compile_commands | P3 | その構成でClangが読んだstruct/unionの定義の、ビットフィールドのFieldDeclの数。名前のないビットフィールド（unsigned : 3; や : 0）も数える。匿名の入れ子の中のビットフィールドは入れ子のrecordに属する。構成ごと、Eだけ（ADR-064） |
| BITWISE_EXPRESSION_COUNT | ビット演算式数 | E | count | function | compile_commands | P3 | 関数本体の、ビットAND・ビットOR・ビットXORと左シフト・右シフトの二項演算子、それらの複合代入、単項のビットNOT（~）の数（STATE_MUTATION_COUNTと同じ木。評価しない式の中は除く。マクロ由来も数える）。論理演算子（論理AND・論理OR・論理NOT）とアドレス取得の&は数えない。構成ごと、Eだけ（ADR-064） |
| FIXED_WIDTH_TYPE_RATIO | 固定幅型比率 | E | ratio | file | compile_commands | P3 | そのファイルに書かれた整数型の宣言（変数・関数の仮引数・struct/unionのmember。配列は要素型。_Bool・enum・ポインタは除き、charは含む）のうち、書かれた型のtypedefの連鎖にint8_t〜uint64_tの8つの名前のどれかがあるものの割合。整数型の宣言が0ならnot_applicable。構成ごと、Eだけ（ADR-064） |
| HEAP_API_COUNT | heap API使用数 | I | count | function | compile_commands; 任意: heap_apis | P3 | その関数の呼び出し（ADR-046の辺。呼び出し先の名前で見る。マクロは展開後の名前。関数ポインタを通す呼び出しは数えない）のうち、呼び出し先が標準のmalloc・calloc・realloc・free・aligned_allocか、lcm.tomlの[embedded]のheap_apisにある名前のものの数（呼び出し箇所の数）。プロジェクトが同じ名前の関数を定義していても数える。可用性はFAN_OUTと同じ（ADR-067） |
| RECURSIVE_CALL_COUNT | 再帰呼び出し数 | I | count | function | compile_commands | P3 | この関数から、構成の呼び出しグラフで同じ強連結成分の関数（自分を含む）への直接の呼び出しの数（呼び出し箇所の数）。直接再帰と間接再帰を含み、成分に入らない関数は0。関数ポインタを通した呼び出しは数えない（ADR-066） |
| BLOCKING_CALL_COUNT | ブロッキング呼び出し数 | I | count | function | compile_commands, blocking_apis | P3 | その関数の呼び出し（ADR-046の辺。呼び出し先の名前で見る。マクロは展開後の名前。関数ポインタを通す呼び出しは数えない）のうち、呼び出し先がlcm.tomlの[embedded]のblocking_apisにある名前のものの数（呼び出し箇所の数）。既定の一覧はなく、可用性はFAN_OUTと同じで、blocking_apisがなければ値が数になる関数でnot_available/missing_api_list、空の配列は0（ADR-067） |
| CALL_CHAIN_DEPTH | コールチェーン深度 | I | depth | function | compile_commands | P4 | この関数から、構成の呼び出しグラフ（ADR-046の辺。functionの辺で解析した関数をたどり、externalの行き先は葉）をたどる経路のうち、最も長いものの辺の数。呼び出しのない関数は0、ライブラリ関数を呼ぶだけの関数は1。たどり着く関数（自分を含む）のどれかがambiguousの辺を持てばunknown/ambiguous_call_target、再帰の強連結成分（RECURSIVE_CALL_COUNTと同じ）に入ればunknown/recursive_call_path、関数ポインタを通して呼べばunknown/indirect_call_path（この順）。E_COMPLEXITYが利用不可ならその可用性と理由、構成に不完全な翻訳単位があればunknown/incomplete_call_graphが先（ADR-075） |
| REALTIME_PATH_DEPTH | リアルタイム経路深度 | EMB | depth | function | compile_commands; 任意: isr_names | P4 | ISRと判定した関数（判定はISR_COUNTと同じ）の、その構成のCALL_CHAIN_DEPTHの値と可用性（ISRから到達する経路の長さを、ISRの関数の値として持つ）。ISRでなければnot_applicable、判定が決められなければISR_COMPLEXITYと同じ理由（ADR-075） |

## 9. コンパイラ・リンカ・実行証跡

| ID | 指標 | スコープ | 単位 | entity | 入力 | フェーズ | 追加証跡 |
|---|---|---|---|---|---|---|---|
| STACK_ALLOCATION_ESTIMATE | 推定スタック量 | EXT | bytes | function | compile_commands, stack_usage | P4 | 関数自身のスタックフレームの大きさ（呼び先を含めない）の推定。コンパイラの`-fstack-usage`が書く`.su`（`[[profiles]]`の`stack_usage`・`--stack-usage`）の、その構成の行から読む。`static`と`dynamic,bounded`はその数（推定値）、`dynamic`（上限なし）はunknown/unbounded_dynamic_stack。その構成に`stack_usage`の指定がない、または指定したが関数に対応する行がなければnot_available/missing_evidence。関数のE_COMPLEXITYが利用できない構成はE_COMPLEXITYと同じ可用性と理由。ヘッダーの関数は、同じ構成の複数の`.su`の行がすべて同じ値なら値、違えばunknown/translation_unit_dependent（一つの`.su`の中で違えばunknown/inclusion_dependent。ADR-083）。値は証跡の入力（`evidence_inputs`）を指す（ADR-074） |
| STACK_PATH_ESTIMATE | 推定経路スタック量 | EXT | bytes | function | compile_commands, stack_usage | P4 | 関数自身のスタックフレーム（STACK_ALLOCATION_ESTIMATE）と、構成の呼び出しグラフ（CALL_CHAIN_DEPTHと同じ）のfunctionの辺の呼び出し先それぞれのSTACK_PATH_ESTIMATEのうち最大のものの和。呼び出しのない関数は自分のフレーム。推定値で、`evidence_inputs`はたどり着く関数（自分を含む）の値の証跡の入力の和集合。自分のSTACK_ALLOCATION_ESTIMATEが利用不可ならその可用性と理由。次にCALL_CHAIN_DEPTHと同じ規則のunknown/incomplete_call_graph、ambiguous_call_target、recursive_call_path、indirect_call_path。次に、たどり着く関数（自分を含む）のどれかがexternalの辺を持てばunknown/external_call_path。次に、たどり着く関数のどれかのSTACK_ALLOCATION_ESTIMATEが利用不可なら、unknown/unbounded_dynamic_stack、not_available/missing_evidence、それ以外の理由のunknown/incomplete_stack_evidenceの順で当たる最初のもの。割り込みの入れ子による重なりは含めない（ADR-078） |
| STACK_ALLOCATION_MEASURED | 測定スタック量 | EXT | bytes | — | — | P4 | 実行時計測 |
| RECURSIVE_CALL_FEASIBLE | 再帰実行可能性 | EXT/I | boolean | — | — | P4 | コールグラフ |
| BINARY_SIZE | バイナリサイズ | EXT | bytes | artifact | compile_commands, artifacts | P4 | TEXT_SIZE + DATA_SIZE。ファイルの中身から実機に置かれる量で、ELFファイル自体の大きさではない。測定値（`measured`）で証跡の入力を指す（ADR-079） |
| TEXT_SIZE | text領域サイズ | EXT | bytes | artifact | compile_commands, artifacts | P4 | リンク後のELF（`[[profiles]]`の`artifacts`・`--artifact`）の`SHF_ALLOC`のセクションのうち、`SHT_NOBITS`でなく、`SHF_EXECINSTR`が付くか`SHF_WRITE`が付かないものの大きさの和（読み取り専用データを含む）。名前は使わない。測定値（`measured`）で証跡の入力を指す（ADR-079） |
| BSS_SIZE | BSS領域サイズ | EXT | bytes | artifact | compile_commands, artifacts | P4 | リンク後のELFの`SHF_ALLOC`のセクションのうち、`SHT_NOBITS`のものの大きさの和（ADR-079） |
| DATA_SIZE | data領域サイズ | EXT | bytes | artifact | compile_commands, artifacts | P4 | リンク後のELFの`SHF_ALLOC`のセクションのうち、`SHT_NOBITS`でなく、`SHF_WRITE`が付き`SHF_EXECINSTR`が付かないものの大きさの和（ADR-079） |
| COVERAGE_LINES | 行カバレッジ | EXT | ratio | file/function | compile_commands, coverage | P4 | 実行行数 / 計測した行の数。LCOVのトレースファイル（`[[profiles]]`の`coverage`・`--coverage`）の、その構成の`DA`のある行が分母、回数が1以上の行が分子。関数は開始から本体の終わりまでの行、ファイルは全行。E（関数はE_COMPLEXITY、ファイルはFUNCTION_COUNT）が利用できない構成は同じ可用性と理由、`coverage`の指定がないか範囲に`DA`がなければnot_available/missing_evidence。測定値（`measured`）で証跡の入力を指す（ADR-077） |
| COVERAGE_BRANCHES | 分岐カバレッジ | EXT | ratio | file/function | compile_commands, coverage | P4 | 通った分岐の数 / 分岐の数。`BRDA`の枝（行・ブロック・位置・枝）のうち`U`の付かないものが分母、回数が1以上のものが分子。範囲と可用性はCOVERAGE_LINESと同じ。範囲に`DA`があり枝がなければ、ファイルに`BRDA`が一つもないときnot_available/missing_evidence、あるときnot_applicable（ADR-077） |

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

## 11. 式・集約ポリシー

式の規範的定義は[設計決定記録](decisions.md)とする。ここに記載する各IDの集約分類は
実装者が個別に判断しない。

| 集約分類 | 対象ID | 集約方法 |
|---|---|---|
| unique-source additive | LOC, BLOC, CLOC, SLOC, STATEMENT_COUNT, FUNCTION_COUNT, PUBLIC_API_COUNT, RECORD_TYPE_COUNT, S_BRANCH_COUNT, S_LOOP_COUNT, S_CONDITION_COUNT, S_TOTAL, P_COMPLEXITY, PP_BRANCH_COUNT, PP_ELIF_COUNT, PP_ACTIVE_BRANCH_COUNT, M_REFERENCE_COUNT, M_CONTROL_CONTRIBUTION, M_EXPRESSION_CONTRIBUTION, M_STATEMENT_CONTRIBUTION, M_CONTINUATION_CONTRIBUTION, M_UNRESOLVED_EXPANSION_COUNT, M_SIDE_EFFECT_COUNT, M_MULTIPLE_EVALUATION_COUNT, ISR_COUNT, VOLATILE_ACCESS_COUNT, REGISTER_ACCESS_COUNT, BIT_FIELD_COUNT, BITWISE_EXPRESSION_COUNT, HEAP_API_COUNT, BLOCKING_CALL_COUNT | ソース所有者単位でsum。重複するtranslation-unit viewは含めない |
| function distribution | S_COMPLEXITY, E_COMPLEXITY, E_SOURCE, E_MACRO_BODY, E_BUILTIN_OR_GENERATED, E_UNRESOLVED, E_CONDITIONAL_ACTIVE_COUNT, D_COMPLEXITY, NESTING_DEPTH, COGNITIVE_COMPLEXITY, PARAMETER_COUNT, LOCAL_VARIABLE_COUNT, GLOBAL_ACCESS_COUNT, STATE_MUTATION_COUNT, RETURN_COUNT, CONTINUATION_COUNT, EXIT_POINT_COUNT, POINTER_DEREFERENCE_COUNT, FAN_IN, FAN_OUT, RECURSIVE_CALL_COUNT, HALSTEAD_VOLUME, MAINTAINABILITY_INDEX, ISR_COMPLEXITY, FUNCTION_LOC | 対象関数の値からsum/min/max/mean/median/p90/p95を計算（median/p90/p95は最近順位、ADR-040。top-Nは作らない） |
| type distribution | TYPE_MEMBER_COUNT | 対象recordの値からsum/min/max/mean/median/p90/p95を計算（median/p90/p95は最近順位、ADR-040。top-Nは作らない） |
| variable distribution | VARIABLE_FUNCTION_COUNT, VARIABLE_FILE_COUNT, VARIABLE_WRITER_FILE_COUNT | 対象の変数の定義の値からsum/min/max/mean/median/p90/p95を計算（median/p90/p95は最近順位、ADR-040。top-Nは作らない） |
| macro distribution | M_PARAMETER_COUNT, M_EXPANSION_TOKENS | 対象マクロ定義の値からsum/min/max/mean/median/p90/p95を計算（ADR-031、ADR-040。和は総量ではなく定義ごとの値の和。top-Nは作らない） |
| defined max/mean | S_MAX, S_AVERAGE, MAX_FUNCTION_LOC, AVG_FUNCTION_LOC | MAXは underlying function max、AVERAGEはunderlying function countとsumから再計算 |
| profile statistic | E_MAX, E_MIN, E_AVERAGE, E_RANGE, E_CONFIG_COUNT, D_POSITIVE_COUNT, D_NEGATIVE_COUNT | 同じsource/entityのprofile値集合から計算。group化後もprofile dimensionを先に保持し、明示指定時のみprofile横断統計 |
| ratios | D_MACRO_SHARE, D_CONDITION_SHARE, PP_DIRECTIVE_DENSITY, PP_CONDITIONAL_RATIO, STATIC_FUNCTION_RATIO, FIXED_WIDTH_TYPE_RATIO, COVERAGE_LINES, COVERAGE_BRANCHES, M_SOURCE_EXPANSION_RATIO, MACRO_TRACE_COVERAGE | numerator/denominatorを合算後に再計算。各metricは内部countを保存。`lcm report`は実装済みの`D_MACRO_SHARE`・`D_CONDITION_SHARE`・`PP_DIRECTIVE_DENSITY`・`PP_CONDITIONAL_RATIO`・`STATIC_FUNCTION_RATIO`・`FIXED_WIDTH_TYPE_RATIO`・`M_SOURCE_EXPANSION_RATIO`・`MACRO_TRACE_COVERAGE`・`COVERAGE_LINES`・`COVERAGE_BRANCHES`の値の`numerator`・`denominator`の和から`ratio`を出し、分母の和が0ならnull（ADR-040） |
| graph-derived | INCLUDE_COUNT, RECURSIVE_INCLUDE_COUNT, INCLUDE_FAN_OUT, INCLUDE_FAN_IN, EXTERNAL_SYMBOL_COUNT, HEADER_COUPLING, DATA_COUPLING, CONTROL_COUPLING, MACRO_COUPLING, CIRCULAR_INCLUDE_COUNT, CIRCULAR_DEPENDENCY_COUNT, TYPE_FAN_IN, TYPE_FAN_OUT, TYPE_CYCLE_COUNT | group graphを再構築し、unique nodes/edges/SCCを再計数。ファイル値のsumは禁止 |
| distinct set | PP_DEPENDENCY_COUNT, PP_UNDEFINED_MACRO_COUNT, M_DEFINITION_COUNT, M_REDEFINITION_COUNT, M_UNUSED_COUNT, PP_VARIANT_COUNT | 対象group内の一意識別子・条件ベクトル/profileをdistinct計数 |
| extrema | STACK_ALLOCATION_ESTIMATE, STACK_PATH_ESTIMATE, PP_DEPTH, M_EXPANSION_DEPTH, CALL_CHAIN_DEPTH, REALTIME_PATH_DEPTH, TYPE_NESTING_DEPTH, TYPE_POINTER_INDIRECTION_MAX, TYPE_ARRAY_DIMENSION_MAX | group内のmax/min。異なるbuild profileは分離 |
| boolean/evidence | RECURSIVE_CALL_FEASIBLE | true/false/unknown件数と一意対象数。算術平均禁止 |
| artifact size | STACK_ALLOCATION_MEASURED | 一意artifact/profileごとに計数。異なるprofileのサイズを暗黙に合算しない |
| diagnostic | finding（ADR-069。metric IDは作らない） | `lcm findings`の`counts`（ADR-070）: 構成・ルールID・severity別count（ADR-024でまとめた後のunique finding count）、除外済み・失敗に数える件数。調べていないファイルは0件と数えず`unexamined`に数える |
| no group aggregate | BINARY_SIZE, TEXT_SIZE, BSS_SIZE, DATA_SIZE | `aggregation_policy=none`; 要求時は明示エラー。指標に必要な根拠が欠落、または意味のあるgroup operationが定義されない値。成果物のサイズは、一つの構成の複数の成果物が別々に書き込むものか同じものの別の形か分からず、和に意味がない（ADR-079） |

`S_COMPLEXITY`や`E_COMPLEXITY`のgroup sumは関数の点数の合計であり、
グループ全体の制御フローグラフのMcCabe複雑度を意味しない。
比率は子要素比率の算術平均を取らない。
`E_CONDITIONAL_ACTIVE_COUNT`は属性カウントとして集計し、Eの起源内訳へ加算しない。
`COVERAGE_LINES/BRANCHES`はcovered/total件数、`M_SOURCE_EXPANSION_RATIO`はexpanded/source token数、
`D_MACRO_SHARE`・`D_CONDITION_SHARE`はE_MACRO_BODY・E_CONDITIONAL_ACTIVE_COUNT/E_COMPLEXITY、`PP_DIRECTIVE_DENSITY`はdirective/SLOC、`PP_CONDITIONAL_RATIO`は条件付き行/SLOC、`STATIC_FUNCTION_RATIO`は内部リンケージの関数の定義数/関数の定義数を保存して再計算する。

各metric IDは上表のちょうど一つの集約分類に属する。

`lcm report`は、まとめ方の決まっていない分類（profile statistic、distinct set、graph-derived、内部countのないratio）の指標を、
値を持つentityそのものの単位（`entity_kinds`）でだけ、保存した値・可用性・理由のまま1行にする（`stat`は`sum`、ADR-094）。
表の「group内で数える・group graphを再構築する」は、それより粗い単位の定義で、`lcm report`では`unsupported_aggregation`
（`CIRCULAR_DEPENDENCY_COUNT`は`--group-by module`だけ、ADR-057）。
`MACRO_TRACE_COVERAGE`はresolved/unresolved点数を保存して再計算する。

`UNKNOWN`/`UNRESOLVED`/`NOT_APPLICABLE`はそれぞれ別状態であり、0として集約しない。
`E_SOURCE + E_MACRO_BODY + E_BUILTIN_OR_GENERATED + E_UNRESOLVED = E_COMPLEXITY`を同一profile・entity内の不変条件とする。
`E_CONDITIONAL_ACTIVE_COUNT`はこの和に含まれない。
