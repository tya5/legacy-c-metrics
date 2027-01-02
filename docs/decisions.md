# 設計決定記録

文書番号: LCM-ADR-001
状態: Accepted (MVP scope)

## ADR-001: 展開前S-complexityと条件付きコンパイル

### 決定

Sはビルド構成に依存しない、元ソースに物理的に記述された制御構造の複雑度とする。
`#if/#elif/#else`の全アームをソース上の別々の記述として走査し、各テキスト上の構造を一度だけ数える。
どのアームがビルドで有効かはSに影響させず、Pに条件構造、Eに有効な構成別構造を記録する。

Sは展開後複雑度や実行可能な経路数ではなく、ソースに記述された複雑度の在庫値である。
相互排他的アームの複雑度を同じ関数の実行可能複雑度として解釈してはならない。

### 関数同定

- 関数定義の物理的な開始位置、正規化シグネチャ、条件分岐パスをsource-function IDの基礎とする。
- 共通の関数本体内にある条件分岐は、全アームのテキスト上の制御構造を関数Sへ一度ずつ含める。
- 互いに排他的なアーム内に別々に記述された関数定義は、同じ関数名であっても異なるsource-functionとして保持する。
- プリプロセッサ境界で関数構文が分断され、S関数範囲を一意に決められない場合、該当関数Sはunknownとする。ファイル全体の字句カウントは別途保持できる。
- 関数名だけによる統合や対応付けはしない。
- 条件グループの各アームを通った状態で、同じ本体`{`に合流する関数の宣言部が、先頭側の識別子（括弧や記号を含まない単語）だけで異なり、その識別子が宣言部の残りより前に閉じた条件グループの中にあり、残りの宣言部（戻り値型・名前・引数）が完全に一致する場合は、その識別子を除いた共通の宣言部の先頭を関数の開始位置とする（2026-12-25追加。例: `#ifndef X` 内の`PACK_STRUCT_END`の直後の関数）。名前・引数・本体は確定しており、Sの計数は変わらない。それ以外の、アームによって開始位置が異なる場合は従来どおり範囲を確定できないものとして扱う。（2026-12-25: この項はADR-025のR3で一般化して置き換えた）
- 宣言部の前にあり、`;`や`}`で区切られていない素性不明の識別子（マクロ展開しないため意味は確かめない）は宣言部の一部とする。このため、直前の関数を閉じる引数なしマクロ（例: Checkの`END_TEST`）が次の関数と`;`なしで続く場合、その行は次の関数の範囲（FUNCTION_LOC）に含まれる（2026-12-25追加）。

### パーサー規則

- 条件付きコンパイルをchoiceノードとして保持するdirective-awareトークン解析を使う。
- 各アームを独立に解析可能なら全アームを数える。
- C構文が複数アームを組み合わせて初めて成立する場合、確実に対応できる共通制御構造だけ数え、曖昧な範囲をunknownとして記録する。
- Sの正確性を損なう「適当なアーム選択」は行わない。

### 例

```c
void update(void) {
#if TARGET_A
    if (a) { run_a(); }
#else
    if (b) { run_b(); }
#endif
}
```

この関数のSにはソース上の両方の`if`を数える。Pには条件分岐を記録する。
EはTARGET_A構成では`if (a)`、それ以外の構成では`if (b)`のみを数える。

## ADR-002: 展開後複雑度の起源と条件選択

### 決定

構文の起源とプリプロセッサによる有効化理由を直交属性として保持する。
`conditional`をEの加算内訳カテゴリにしない。

各E複雑度ポイントには次を保持する。

```text
spelling_origin:
  source_file
  macro_replacement
  builtin_or_generated
  unresolved

activation:
  unconditional
  selected_conditional_arm
  condition_unknown

macro_expansion_stack[]
source_range
```

### 加算規則

- 制御構造を導入する判定トークンのspelling locationで起源を分類する。
- `source_file`は`E_SOURCE`、`macro_replacement`は`E_MACRO_BODY`へ計数する。
- `builtin_or_generated`は`E_BUILTIN_OR_GENERATED`、`unresolved`は`E_UNRESOLVED`へ計数し、どちらも常にE合計へ含める（2026-12-19明確化: 旧記述の「合計に含むかを信頼度フラグで明示」は下記の合計式・カタログ不変条件と矛盾するため削除）。
- ソース上のマクロ呼び出し引数に記述された判定トークンは`source_file`とする。展開スタックは別途保持する。
- `activation=selected_conditional_arm`は属性であり、複雑度へ追加計上しない。
- ASTの各判定点はE合計へ最大一度だけ加える。

```text
E_TOTAL = E_SOURCE + E_MACRO_BODY + E_BUILTIN_OR_GENERATED + E_UNRESOLVED
```

ここで`E_UNRESOLVED`は標準品質ゲートでは0を要求可能にし、非0なら解析完全性を示すwarningを出す。
`E_CONDITIONAL_ACTIVE_COUNT`は別指標として出し、E_TOTALへ加算しない。

### 追跡率

```text
macro_trace_coverage =
  resolved_macro_origin_points
  / (resolved_macro_origin_points + unresolved_macro_origin_points)
```

分母が0ならnullとする。non-macro由来点を分母へ含めない。

各関数の基準点`1`も必ず一つの起源へ帰属させる。基準点の起源は関数本体の開き波括弧`{`のspelling locationで決め、解決できなければ`E_UNRESOLVED`へ置く（2026-12-24: 関数名は`##`連結でscratch bufferに置かれることがあり、同じマクロ生成関数の分類が名前の作り方で変わるため、`{`を基準にする）。
基準点のactivationは関数定義の位置で決める。関数定義そのものが選択された条件アームの中にあれば、基準点も`selected_conditional_arm`として`E_CONDITIONAL_ACTIVE_COUNT`に数える（2026-12-24明確化）。
ファイルの多重読み込みを防ぐinclude guard（ファイルの最初のトークンが`#ifndef X`または`#if !defined X`で始まり、それに対応する`#endif`の後にトークンがなく、Clangがそのファイルの制御マクロ（controlling macro）と認める条件グループ）は、activationの判定では条件アームとみなさない。ガードの中の点は、ほかの条件アームの中になければ`unconditional`とする（2026-12-26明確化。ADR-024でヘッダーを解析するようになり、ガードのためにヘッダー関数の全点が`E_CONDITIONAL_ACTIVE_COUNT`に入っていた）。ファイル全体を囲んでいても、制御マクロでない条件（例: `#if LWIP_TCP`）は従来どおり条件アームとする。Pの計数（`PP_BRANCH_COUNT`等）は変えない。

### 検証例

```c
void update(void) {
    if (common()) {}
#if TARGET_A
    if (a) {}
#else
    for (int i = 0; i < n; ++i) {}
#endif
}
```

期待値:

| 指標 | 値 |
|---|---:|
| S_COMPLEXITY | 4 |
| P_COMPLEXITY | 2 |
| TARGET_AのE_COMPLEXITY | 3 |
| TARGET_AのE_CONDITIONAL_ACTIVE_COUNT | 1 |
| TARGET_AのD_COMPLEXITY | -1 |
| TARGET_BのE_COMPLEXITY | 3 |
| TARGET_BのE_CONDITIONAL_ACTIVE_COUNT | 1 |

`S_COMPLEXITY`は全アームに記述された`if`二つと`for`一つを含む。Eは選択されたアームだけを含む。

関数定義そのものが条件分岐内に重複している場合、各定義は開始位置・正規化シグネチャ・条件パスで別source-functionとする。
条件構文により関数範囲を解析できない場合、該当関数Sはunknownとし、別関数との統合を推定しない。

マクロ起源の検証例:

```c
#define CHECK(p) if (!(p)) return 0
int check(int x) {
#if ENABLE_EXTRA
    if (x > 5) return 1;
#endif
    CHECK(x);
    return 0;
}
```

`ENABLE_EXTRA=1`の場合、`E_COMPLEXITY=3`、`E_SOURCE=2`（関数基準点と直接記述if）、`E_MACRO_BODY=1`、`E_UNRESOLVED=0`、`E_CONDITIONAL_ACTIVE_COUNT=1`とする。
`E_CONDITIONAL_ACTIVE_COUNT`は内訳合計に加えない。マクロ展開元が追跡可能な制御点は`macro_trace_coverage=1.0`とする。

## ADR-003: MVPのフロントエンドとC標準

### 決定

- ASTとプリプロセッサの唯一の意味解釈フロントエンドはClang/LLVMとする。
- MVPで使用するClangはLLVM 18.1.8に固定する。後続の18.1.xパッチはセキュリティ/バグ修正としてCI検証後に更新できる。別majorはunsupported。
- MVPで受け入れる言語モードは`c89`、`c99`、`c11`、`c17`および対応する`gnu89`、`gnu99`、`gnu11`、`gnu17`とする。
- C23、C++、独自ベンダー拡張の意味保証はMVP対象外。
- `compile_commands.json`を第一のビルド入力とする。明示的な`lcm.toml` profileは補助入力とする。
- Clang/Clang-clコマンドは対応対象。GCC等のコマンドはClangへ安全に変換できる既知フラグ範囲に限りbest-effortで受け付け、GCC本体との意味同等性は保証しない。
- 未対応フラグ、ターゲット、属性、組み込み関数は黙って無視せず、具体的なdiagnosticとして報告する。解析結果に影響する不明フラグがある場合、該当profileをincompleteとする。
- MVP/1.0ホスト配布対象はWindows x86_64、Linux x86_64、macOS x86_64/arm64とする。解析ターゲットはClangのtarget/backendと利用者提供sysrootが揃う場合のARM Cortex-M/AArch64を優先する。
- LLVM/Clangはビルド時に単一のmajor versionへ固定し、そのmajorのみを公式CIで検証する。製品マトリクスにない他majorはunsupportedとする。

### 非対象

- IAR/Keil等の独自フロントエンドの完全互換
- Clangが解釈できない独自組み込み型/pragmaの意味解析
- コンパイラが出力する全フラグの自動翻訳
- 記載したhost OS/architecture以外のMVP保証（例: Windows ARM64、Linux arm64）

## ADR-004: 計数式と統計量

### LCM Branch Complexity v1

プロジェクト固有式として`LCM-BC-v1`を定義する。標準McCabe実装との数値一致は主張しない。

```text
BC = 1
   + if文数
   + for/while/do文数
   + switch内case/defaultラベル数
   + 三項演算子数
   + &&/||演算子数
```

- `else`自体は加点しない。
- `goto`、`break`、`continue`、`return`は分岐点として加点しない。別のカウント指標として保持する。
- switchに属する`case`と`default`ラベルを各1点とする。
- マクロ内の同一物理記述はSで一度、各ビルドで展開された実効構造はEで構成ごとに計数する。
- 関数Sにはマクロ呼び出しを展開せず、その関数本体に直接書かれた制御構造だけを数える。マクロ定義内の制御構造はM指標とE起源追跡で扱う。

### Eの評価文脈

- Eは実効構造を数える。言語規則で評価しない式（固定サイズを求める`sizeof`の通常の式オペランド、`_Alignof`、`_Generic`の制御式と非選択肢など）、および実行時評価を持たない`case`の値式・静的初期化子は加点しない。`case`ラベル自身と後続の文は従来どおり扱う。
- 通常の評価文脈にある判定点は、定数畳み込みや実行時の到達可能性では除外しない。例えば`if (0)`の`if`や自動変数の初期化子に書かれた三項も数える。
- 明示的な可変長配列の境界式は、評価する宣言・式に一度だけ帰属させる。長さが整数定数式の次元は加点せず、`typedef`の使用側や関数の先行宣言では評価済みの境界を再計数しない。
- 評価するかどうかが規格上任意、または解析が未対応の場合、その関数で確認できた点は残すが、評価範囲が不確定なため厳密なE/Dには使わない。これは点の存在は確認できたが起源が不明な場合とは別である。別の関数や独立したS/P、Clangと前処理の成否は、評価範囲が不確定という理由だけでは変えない。
- この段階の実装は内部のAST観測点と評価範囲を扱う。既存のC ABI・内部JSONの形と版・PP/AST/profileの状態契約は変更せず、E/D指標の公開を意味しない。

### P-complexity v1

```text
P = 1
  + #if/#ifdef/#ifndefの開始ディレクティブ数
  + #elif数
  + 各#if/#elif式の&&/||演算子数
```

`#else/#endif`は加点しない。条件式が存在しない`#ifdef/#ifndef`の式演算子数は0。

### LCM Cognitive Complexity v1

本指標を`LCM-COG-v1`とし、外部製品のCognitive Complexityとの数値互換性を主張しない。

- `if`、`else if`、`for`、`while`、`do`、`switch`それぞれに`1 + 制御ネスト深度`を加算。
- `else`（`else if`のelse部分を除く）に1を加算。
- 一つの条件式内の連続した論理演算子列は、演算子種が直前から変化するたびに1を加算。最初の論理演算子列も1。
- goto等の非構造的ジャンプは別カウンターとし、LCM-COGには加算しない。

### Halstead・Maintainability Index

`HALSTEAD_VOLUME`はISO Cトークン列から演算子・オペランドを分類し、次で計算する。

```text
N1 = 演算子総出現数       n1 = 異なる演算子数
N2 = オペランド総出現数   n2 = 異なるオペランド数
N = N1 + N2                n = n1 + n2
Volume = N * log2(n)
```

演算子はCの演算子・代入・インクリメント・比較・論理・ビット演算トークン、メンバー/添字/関数呼び出し演算子、`sizeof`、`_Alignof`とする。制御キーワード、型キーワード、宣言キーワードは演算子に含めない。
オペランドは識別子、列挙定数、数値・文字・文字列リテラルとする。識別子はspelling単位でdistinct判定し、リテラルは型と正規化値でdistinct判定する。コメント、空白、プリプロセッサディレクティブはSのHalstead値に含めない。マクロ展開後値はEとして別計算する。
`n=0`はnullとする。

`MAINTAINABILITY_INDEX_V1`はLCM固定式とし、他製品との同等性は主張しない。

```text
MI = clamp(0, 100,
     100 * (171 - 5.2*ln(Volume) - 0.23*BC - 16.2*ln(SLOC)) / 171)
```

`Volume<=0`または`SLOC<=0`の場合null。実装は倍精度を保持し、表示時のみ小数点以下2桁へ丸める。

### 統計・丸め

- percentilesはnearest-rank: `rank=ceil(p*n)`、1始まり、入力値を昇順に並べる。
- カウント・複雑度は整数。mean/ratio/indexは倍精度で保存し、表示時のみ丸める。
- 空集合の統計と分母0の比率はnull。
- unknown、unresolved、not_applicableを0として扱わない。
- 計数式変更時にformula versionを上げ、異なるformula versionは標準比較を拒否する。

### 基本行・関数カウント

- 物理行はLFで区切り、CRLFをLFとして正規化する。末尾改行の有無で空の追加行を作らない。
- 空白文字だけの行はblank。コメントのみの行はcomment-only。コードトークンが一つでもある行はSLOCに含める。コードとコメントの混在行はSLOCへ一度だけ含める。
- 行の分類はトークンが覆う物理行で決める。複数行にまたがるブロックコメントは、覆う全行をコメント行にする（コメント内の空白だけの行もblankではなくコメント行）。複数行にまたがるコードトークン（行継続を含む文字列リテラル等）は覆う全行をコード行にする。blankはどのトークンにも覆われず空白文字だけの行。
- 改行はLFとCRLFだけ。単独のCRは改行ではなく行内の空白として扱う。空ファイルのLOCは0。プリプロセッサディレクティブのトークンはコードトークンとする。（2026-12-19明確化）
- `LOC`は物理行数、`BLOC=LOC-blank_lines`、`CLOC`はコメントを含む行数、`SLOC`はコードトークンを含む行数。これらは排他的分類ではなく、合計一致を要求しない。
- 関数LOCは関数の開始宣言トークンから対応する終端`}`までの物理行範囲のinclusive行数。マクロ展開後LOCは別のE値。
- `STATEMENT_COUNT`は明示された非implicit Clang statementノードの数。ただし`CompoundStmt`とimplicit nodeを除外する。
- ファイル/リポジトリ関数数はsource-function IDでdistinct。翻訳単位の展開後関数数はtranslation-unit/profileごとのdistinct。
- `RETURN_COUNT`等の関数指標は関数ごとのsource rangeに帰属する。マクロ定義中の文はM/Eに帰属し、呼び出し元関数のSへ加算しない。

### 集約ポリシー

| 指標型 | group集約 |
|---|---|
| 原始カウント、LOC、複雑度ポイント | sum。関数値の分布としてmin/max/mean/median/p90/p95も許可 |
| `_MAX`、深度、worst値 | max。定義に従いminも可。sumは禁止 |
| `_AVERAGE`、ratio、density、coverage | 原始分子・分母から再計算。子比率の単純平均は禁止 |
| `*_COUNT`、診断件数 | 件数のsum。重複IDはdistinct件数を別フィールドにする |
| boolean/feasibility | true/false/unknown件数。算術平均・sumは禁止 |
| グラフ依存・循環・fan-in/out | 集約グラフを構築して再計数。ノード値の単純sumは禁止 |
| スタック/バイナリサイズ/カバレッジ | profile/artifactを分け、証拠単位に再計算。異なるprofileをsumしない |
| 診断のseverity/ルールID | ルール・severity別件数と一意issue数 |
| 根拠を定義できない指標 | `none`。集約要求をエラーにする |

全メトリクスIDごとの具体的なpolicyはMetric Catalogへ記載する。

## ADR-005: MVP範囲・配布・ライセンス

### 決定

- 1.0の必須機能はS/P/E/Dの基礎解析、`compile_commands.json`、マクロ起源追跡と未解決率、ディレクトリ/モジュール/profile集計、fast/verified/full差分、JSON/SQLite/CSV/SARIF、CI終了コードとする。
- 1.0ホスト対応はWindows x86_64、Linux x86_64、macOS x86_64/arm64とし、各ホストでネイティブCLIとClang解析エンジンを配布・検証する。
- MISRA/CERT完全準拠、独自コンパイラフロントエンド、実行時測定、上記以外のhost architectureは1.0の保証範囲外。
- 商用コンパイラやライセンスサーバーは実行時依存にしない。`compile_commands.json`のコマンド文字列は入力データとして読むだけで、そのcompiler executableを暗黙に起動しない。
- 有償のbuild environment/SDK/compilerが利用できなくても、ソースファイルを走査し計算可能な指標を返すcapability-based partial analysisを必須にする。
- ビルド構成・SDK・ヘッダーがない場合でも、source metrics S、directive metrics P、ソース上のmacro定義/参照等を解析する。ビルド構成が必要なE値や展開依存M値は`not_available`とする。
- 利用者がprofile、define、include、target/sysrootを提供し、Clangが対象ソースを解釈できる場合に限り、ライセンス不要のClang frontendでEを解析する。欠落header、非対応flag、拡張がある場合は影響するmetric/profileだけをpartial/incompleteとし、unknownを0にしない。
- 不足要件があっても他の独立ファイル・指標の解析を続ける。`--require-complete`が指定されていない限り、部分結果を保存・出力する。
- `analysis_status`は`complete`、`partial`、`not_analyzed`のいずれか。値ごとに`availability`と`unavailable_reason`を持つ。
- ~~ソースリポジトリはライセンス決定までprivateとし、製品バイナリ・ソースを第三者へ配布しない。~~ ADR-013で改訂: リポジトリは公開。ライセンスはADR-014でMIT。
- ~~OSS/商用ライセンスの選択はプロダクトオーナー/法務判断として保留し、公開・顧客配布のリリースゲートにする。~~ ADR-014でMITに決定。
- LLVM/Clangおよび全依存についてSBOMとライセンス/再配布条件を監査する。監査承認まではLLVM同梱バイナリを配布しない。
- 通常解析はオフライン動作を基本とし、PR API連携以外の外部送信をしない。PR連携でもソース全文は外へ送らない。

この決定は実装作業を進めるための暫定製品範囲である。ライセンスはADR-014で決定した。

## ADR-006: 部分解析と能力ベース結果

### 解析層

| 層 | 必要な入力 | 利用可能な結果 |
|---|---|---|
| source-only | ソース/ヘッダーの実ファイル | LOC、S、directive P、macro definition/reference等の字句メトリクス |
| profile analysis | `lcm.toml`または`compile_commands.json`、Clang互換flags、利用可能headers/sysroot | 上記に加え、profileで解決可能なEと展開メトリクス |
| evidence import | 任意のコンパイラ/リンカ/coverage出力 | 対応アダプターで解析可能なEXT指標 |

### 必須動作

- 解析可能なファイル・metricは、別ファイルや別metricの失敗に関わらず出力する。
- missing profileはEを0にせず`not_available/missing_build_profile`とする。
- missing header、unknown define、unsupported flag/extensionは影響範囲と理由を出す。
- missing licensed toolを理由にその実行を試みたり、解析全体を失敗させたりしない。
- ソースのみから有効ビルド構成やE値を推測しない。
- source-only解析の字句規則はGNU C17（`gnu17`）に固定する。profileがないため言語モードを推測せず、常にこの規則で字句解析する。profile解析ではprofileの言語モードを使う。（2026-12-19追加）
- 任意の`--require-complete`は指定profile/metric全体がcompleteでない場合に非0終了する。通常モードはpartial結果を保存し、warning付きで終了する。
- `--require-complete`は引数を取らない。必須範囲はそのコマンドが解析対象としたもの全体（選択されたファイル、指定されたprofile、出力するmetric）とする。その中に`not_available`または`unknown`の値が一つでもあるか、`analysis_status`がcompleteでないファイルがあれば未完了とし、スナップショットの`status`が`partial`になる条件と同じ判定を使う。`not_applicable`（選択されなかった条件アーム等）は正しい結果であり未完了に含めない。あるprofileのデータベースにエントリが無いファイル（`not_available/missing_build_profile`）は、そのprofileではビルドされないファイルであり、必須範囲の外とする（profile統計の集合規則（FR-030）と同じ）。値は`missing_build_profile`のまま出力する。警告だけの診断は未完了にしない（2026-12-25、C6の実装時に確定）。未完了ならSQLiteへ公開せず、`status=error`の封筒で終了30とする（2026-12-25追加）。
- JSON/SQLiteにmetricごとのavailabilityを保存する。レポートはunknown/not_availableを明示し、ゼロ表示へ変換しない。

### 可用性理由のenum

```text
missing_build_profile
missing_header
missing_sysroot
unsupported_compiler_flag
unsupported_language_extension
ambiguous_source_range
unproven_source_structure
unresolved_effective_structure
unmatched_function
translation_unit_dependent
frontend_error
analysis_limit_exceeded
missing_external_evidence
tool_not_installed
not_applicable
```

関数範囲は確定したが、`S_COMPLEXITY`の文法やアーム間のトークンの役割を証明できない場合は
`unknown/unproven_source_structure`、S独自の状態数・フレーム予算を超えた場合は
`unknown/analysis_limit_exceeded`とする。当該値以外を無効にせず、位置付きの警告
（`source_complexity_unproven_syntax`、`source_complexity_varying_role`、
`source_complexity_state_limit`、`source_complexity_frame_limit`）で区別する。
標準Cを含む未対応構文を言語拡張とせず、確定した関数範囲を曖昧とは扱わない。
この理由enumの追加でスナップショットの版を上げ、CLI封筒v1は維持する。

### ホストOSの保証

MVPの公式CI・配布ターゲット:

```text
Windows x86_64
Linux x86_64
macOS x86_64
macOS arm64
```

公式サポートOSバージョンは各製品リリースのsupport matrixに明記する。

## ADR-007: AIエージェント連携はCLI契約とSkillで行う

### 決定

- AIエージェント連携は、shellから呼ぶ`lcm` CLIの出力契約（[AIエージェント連携仕様](agent-integration.md)）と同梱Skillで提供する。MCP serverは実装しない。
- 製品はLLM APIを呼ばない。AIの利用は利用者側エージェントが`lcm`の出力を読む形に限り、メトリクス算出・分類・ソース位置対応には関与しない（NFR-002）。
- stdoutは1コマンド1つのバージョン付きJSON封筒、stderrはログとする。`status`（`complete`/`partial`/`error`）を必須とし、終了コードは連携仕様 §2.3に統一する。
- 拡張はコンパイル時に登録するbuilt-in実装に限る（2026-12-29、ADR-088で置き換え。最初の版にあったバージョン付き内部インターフェースと宣言型derived metricは作らない）。任意native pluginの読み込みと任意コード評価はしない。外部plugin transport/sandboxは必要になった時点で別ADRで決める。

### 理由

MCP serverやplugin hostは、決定的なCLI契約に対して追加の状態とセキュリティ境界を持ち込む。
shell CLIはCI・人間・エージェントで同じ契約を共有でき、3 OSで同じcontract testを実行できる。

## ADR-008: struct/unionデータ構造メトリクス

### 決定

- struct/union定義を型entity（`entity_kind=record`）とし、カタログ§7.1の複数指標で計測する。単一の総合Data Structure Complexity Scoreは定義しない。
- union固有の選択肢数は別指標にしない。`TYPE_MEMBER_COUNT`をrecord種別（struct/union）で分けて集計すれば得られるため。
- entity IDはrecord定義の物理位置と条件分岐パスで決める（ADR-001の関数同定と同じ規則）。typedef aliasは同じrecord entityへの別名として記録し（記録する範囲はADR-082）、別entityにしない。匿名入れ子aggregateは親のmemberかつ独立entityとする。
- Sは全条件アームに記述されたmemberを一度ずつ数え、EはClang ASTでprofileに有効なmemberを数える。
- 型依存グラフの辺は、値で持つもの（配列を含む）とポインタで持つものの両方を引き、種類は記録しない（ADR-062）。`TYPE_NESTING_DEPTH`は値で持つmemberだけを辿る。
- size/alignment/member offsetはprofileのClang target layoutから`clang_record_layout`証跡として出力する。商用コンパイラのABIとの一致は、別途検証しない限り主張しない。profile・header不足でlayoutを決定できない場合は`not_available`と理由を返し、推定しない。
- 異なるprofileのlayout値を暗黙に比較・集約しない。
- 対象外: enumの形状指標、ABIを確認できない場合のlayout推定。

## ADR-009: 永続stage cache

### 決定

- 中間結果キャッシュは新しいRustクレート`lcm-cache`が持ち、スナップショットの正本を持つ`lcm-storage`と分離する。キャッシュの追い出し・削除はスナップショットに影響しない。
- キャッシュ単位はC ABI（ADR-010）の1呼び出し結果とする。stageは次の二つ。
  - `source`: source-only解析結果（S、P、字句M）。キー = ソース内容ハッシュ、エンジン版、式バージョン集合、スキーマ版
  - `effective`: profile解析結果（E、展開M、型グラフ等）。キー = ソース内容ハッシュ、プリプロセッサが実際に読んだ全ファイルの(パス, 内容ハッシュ)集合、正規化build profileハッシュ、エンジン版、式バージョン集合、スキーマ版
- Clang ASTやトークン列などエンジン内部表現はキャッシュしない。ABIを越えて安定に直列化できず、内部表現の版管理が新たな互換性境界になるため。集約などRust側の計算は再実行する。
- 依存を考慮した無効化は、`effective`キーに読み込みファイル集合のハッシュを含めることで行う。header・マクロ定義・profile・toolchain・式・スキーマのどれが変わってもキーが変わる。
- 格納: OSのユーザーキャッシュディレクトリ（macOS `~/Library/Caches/lcm`、Linux `$XDG_CACHE_HOME/lcm`、Windows `%LOCALAPPDATA%\lcm\cache`）に、内容アドレス（SHA-256）の不変artifactファイルとSQLite索引を置く。artifactは一時ファイルへ書いてからrenameで公開する。
- 既定上限2 GiB、最終アクセス時刻によるLRU。`--cache-max-size`、`--cache-dir`、`--no-cache`、`lcm cache info|verify|clean`を提供する。
- 読み出し時にchecksumとスキーマ版を検証する。不一致・破損は`cache_corrupt`または`cache_stale` diagnostic付きのmissとして再解析し、正本として返さない。
- （ADR-056で改める: 値ごとの証跡は付けず、結果に翻訳単位の再利用・再解析の件数を出す）再利用した値には`cache_status=hit`とcache keyを証跡として付ける（FR-025）。cache有無で値・availability・解析diagnosticsが一致すること（NFR-008）をテストで保証する。`cache_corrupt`／`cache_stale`はキャッシュ運用診断であり、解析diagnosticsには含めない。
- remote cacheとネットワーク送信は持たない。

## ADR-010: C ABI v1

### 決定

Rust/C++境界は次のC ABIだけとする（基本設計書・パッケージ構成の旧記述`lcm_analyze(profile_json, sources_json, ...)`と`lcm_analyze_file(engine_json, snapshot_json)`の不一致をこれに統一）。

```c
#define LCM_ABI_VERSION 1u

typedef struct lcm_status {
    int32_t code;          /* 0 = 成功 */
    const char *message;   /* 静的寿命。解放しない */
} lcm_status;

uint32_t lcm_abi_version(void);
lcm_status lcm_analyze_file(const char *request_json, char **result_json);
void lcm_free_string(char *value);
```

- 1回の`lcm_analyze_file`は1翻訳単位（1ソースファイル × 1ビルドプロファイル、またはprofileなしのsource-only解析）を解析する。並列化とスナップショットの組み立てはRustが行う（基本設計書 §8）。
- `request_json`/`result_json`はバージョン付きJSONスキーマで定義する。`result_json`はメトリクス値・診断・ソース位置対応を含み、所有権は`lcm_free_string`でC++側へ返す。
- 詳細な診断は`result_json`に含め、`lcm_status.message`は概要のみとする。
- C++例外はABI境界を越えさせず、非0の`code`へ変換する。
- ブリッジは起動時に`lcm_abi_version()`とビルド時の`LCM_ABI_VERSION`を比較し、不一致なら解析せずエラーにする。
- ABIの変更は`LCM_ABI_VERSION`を上げる。互換性は約束しない（ADR-098）。

### 要求・結果の形式

`request_json`/`result_json`の形は`schemas/engine-request.schema.json`・`schemas/engine-result.schema.json`が定め、形を変えるたびに`request_version`/`result_version`を上げる。現在の要求は`source_only`と`profile`（ADR-016）の2つ。旧`source_snapshot`・`profile_trace`・再生用の要求はADR-016で削除した。

## ADR-011: 外部証跡アダプターの配置

### 決定

- リンカマップ、コールグラフ、カバレッジ、実行時測定、コンパイラスタック情報、SARIF importのアダプターはRustクレート`lcm-evidence`に置く。これらはClang AST・プリプロセッサ・ソース位置対応ではないため、C++エンジンの責務（パッケージ構成 §4）に含めない。
- Clang診断はC++エンジンが解析中に取得し、`result_json`の証跡として返す。
- Evidence型は`lcm-core`、Evidence Ledgerの保存は`lcm-storage`が持つ。
- 旧記述のC++`lcm_evidence`コンポーネント（`evidence_store.cpp`、C++ツリー内の`evidence_schema.rs`）は廃止する。

## ADR-012: C++エンジンのビルドとLLVMの入手

### 決定

- C++エンジンはCMakeプロジェクト（`cpp/`）で、C ABI（ADR-010）だけを公開する静的ライブラリ`lcm_engine`としてビルドし、`lcm`にリンクする（ADR-037）。Rustが呼ぶのはC ABIだけで、Clang/LLVMのAPIを直接使わない。リンクするライブラリは、CMakeが`lcm_engine`の依存をターゲットからたどって書き出すリンク行（`lcm_engine_link.txt`）で決め、`lcm-cpp-bridge`のbuild scriptがそれをフルパスで渡す。
- `lcm-cpp-bridge`のbuild scriptがCMakeを呼び、`lcm_engine`をビルドする。`cargo build`/`cargo test`以外の手順を要求しない。
- CMakeは`find_package(Clang 18.1.8 EXACT CONFIG)`でLLVM/Clangを探す。LLVMの場所は`CMAKE_PREFIX_PATH`で与える。
- C++はC++17、ジェネレータはNinjaとする。JSONの読み書きはLLVM Supportの`llvm::json`を使い、追加のC++依存を持たない。
- 開発機（macOS）はHomebrewの`llvm@18`（18.1.8）、`cmake`、`ninja`を使う。
- CIのテストは4ホストともconda-forgeの`clangdev`/`llvmdev` 18.1.8、`cmake`、`ninja`をmicromambaで入れる。4ホストで同じ入手経路・同じ版を使うため。Windowsの公式LLVM配布はClangのC++ライブラリ（LibTooling等）を含まないため使わない。リリースのビルドは、CIで無改変のLLVM 18.1.8を静的にビルドして使う（`tests/ci/build-release-llvm.sh`、ADR-037）。
- テスト実行時に`PATH`、`DYLD_LIBRARY_PATH`、`LD_LIBRARY_PATH`等の環境変数を設定しない。エンジンは`lcm`に入っているので、実行時に探す仕組みはない。開発・CIのテストで使うLLVMが共有の`libLLVM`のとき（Homebrew・conda-forge）だけ、そのlibディレクトリへのrpathが付く（リリースにはない）。
- Clangの組み込みヘッダーは、ビルド時に`cpp/tools/embed_headers.cpp`がC++のソースに書き出して実行ファイルに埋め込み、実行時は仮想ファイルシステム（`/lcm-builtin/clang/18`、Windowsは`C:\lcm-builtin\clang\18`）からClangに見せる（ADR-037）。
- 配布物のリンク方式・依存・SBOMはADR-037に従う。

## ADR-013: ソースリポジトリの公開

### 決定（2026-12-19、プロダクトオーナー決定）

- `tya5/legacy-c-metrics`を公開リポジトリにする。ADR-005の「ライセンス決定までprivate」を改訂する。
- 公開ライセンスはADR-014でMITとした。
- 製品バイナリ（LLVM同梱物を含む）は、ADR-005の依存ライセンス監査が承認されるまで配布しない。GitHub Releasesにバイナリを置かない。
- 公開リポジトリには資格情報、顧客ソース、非公開のログを含めない。テストfixtureは自作のCソースに限る。

## ADR-014: ライセンス

### 決定（2026-12-19、プロダクトオーナー決定）

- 本リポジトリのソースはMIT Licenseとする（ルートの`LICENSE`、Cargoの`license = "MIT"`）。
- 製品バイナリの配布はADR-005のとおり、LLVM/Clangを含む全依存のSBOMとライセンス/再配布条件の監査承認後とする。MITはこの監査を不要にしない。
- 新しい依存を追加するときは、MITのソースと一緒に配布できるライセンスであることを確認する。

## ADR-015: 100万物理LOCを扱う解析・保存経路

### 決定

- NFR-003の規模は、解析対象に含めたCソースとヘッダーの物理LOCを、正規化したパスごとに一度だけ合計して測る（物理行の定義はADR-004）。翻訳単位数、ビルド構成数、結果レコード数は別に記録する。展開後の行数や複数構成の合算で代用しない。
- 全パスを一度にコマンドライン引数へ展開せず、1回の解析で同じ入力集合を指定できるようにする。対象範囲を暗黙に狭めず、入力や結果を黙って分割・切り捨てない。CLIの具体的な入口・形式は実装時にCLI仕様へ記載する。
- ADR-010のC ABIは変更しない。Rustが同時処理中のジョブ数と保存待ちの結果数を制限し、保存が遅いときはジョブ投入を抑える。C++は翻訳単位をまたいでASTを保持しない。ジョブ数の既定値はコア数だけでなくメモリ実測も根拠にする。
- 結果は`lcm-storage`がSQLiteへ順次書き込み、完結した`complete`または`partial`スナップショットだけを原子的に公開する。順序のために全結果をメモリに蓄積せず、公開後の読み出しで安定順に整列する。公開前に`--require-complete`を判定し、必須条件の未達または解析・保存の致命的な失敗で未確定のスナップショットを公開・出力しない（ADR-005/006、FR-035）。
- JSONレポートは確定済み結果を順次エンコードし、結果全体のメモリ上の複製を作らない。ADR-007の単一JSON封筒は維持し、結果を分割する別の出力形式は作らない。stdoutへの書き込みが失敗した場合は終了40とし、第二の封筒を追記しない。`--summary`などは出力を絞る機能であり、保存対象を減らす手段ではない。
- M2は永続stage cacheに依存しない初回実行で評価し、source-onlyの早期基準と複数構成を含む解析を区別する。合格閾値はベンチマーク仕様と実測に基づいて別途決める（[テスト戦略 §8](testing.md#8-大規模ベンチマーク)、[Issue #11](https://github.com/tya5/legacy-c-metrics/issues/11)）。

### 理由

解析単位の境界を維持したまま、全入力の引数展開、同時に生存するClang AST、全結果のメモリ滞留という別々の制約に対処する。分散実行、ASTキャッシュ、新たなストレージは導入しない。

## ADR-016: ビルド構成付き解析の公開経路（E/D）

### 決定（2026-12-23、Issue #34の設計案を置き換える）

**入力**

- `lcm analyze --compile-commands [NAME=]PATH`でビルド構成を与える。複数回指定でき、1つの`compile_commands.json`が1つのビルド構成になる。`NAME`がbuild profile ID（`[A-Za-z0-9._-]+`、実行内で一意）で、省略時はファイルの親ディレクトリ名。
- 位置引数のFILEを指定した場合はその翻訳単位だけ、省略した場合は各構成の全エントリを解析する。展開前（S/P）はファイルごとに一度だけ計算し、構成数分重複させない。
- エントリは`arguments`または`command`を受け付ける。`command`はPOSIXシェルの規則で分割する。`argv[0]`のコンパイラは起動しない（ADR-005）。
- コンパイル引数はClangのドライバでClangの解析引数へ変換する。Clangが解釈できない引数は`unsupported_compiler_flag`とし、その構成・ファイルのE/Dだけを利用不可にする（ADR-003）。
- `--system-include DIR`（複数可、全構成に適用）で、利用者がシステムヘッダーの場所を明示できる。

**ファイルの読み方**

- Clangは実ファイルシステムからソースとヘッダーを読む。閉じた仮想ファイルシステム、依存ファイルの事前列挙、ファイル捕捉は使わない。
- ヘッダーの探索先は次だけとする: コマンドのインクルード指定（`-I`、`-isystem`、`-iquote`、`-idirafter`、`-include`）、コマンドの`--sysroot`/`-isysroot`配下の標準ディレクトリ、`--system-include`、ClangのビルトインヘッダーRESOURCE_DIR。解析ホストの既定システムディレクトリ（`/usr/include`等）は探さない（sysroot指定がなければ`-nostdlibinc`相当）。構成をホストから推測しないため（ADR-006）。
- 見つからないヘッダーは`missing_header`とし、そのファイル・構成のE/Dを利用不可にする。S/Pと他のファイル・構成は解析を続ける。
- それ以外のClangのエラー（`#error`、構文エラー、Clangが解釈できない処理系独自の構文等）が1つでもあれば、ASTに復旧用ノードが入りE値を信頼できないため、その翻訳単位・構成のE/Dをすべて`frontend_error`で利用不可にし、Clangのメッセージと位置を診断として出す。警告はE/Dに影響しない。
- 読んだ全ファイルの（パス、SHA-256）を構成・ファイルごとに記録し、`dependency_hash`として出力する（FR-019、ADR-009の入力）。
- `__DATE__`/`__TIME__`等の時刻・環境依存の組み込みマクロに特別な処理をしない。複雑度の計数はその値に依存しない。

**値**

- 関数ごとに`E_COMPLEXITY`、`E_SOURCE`、`E_MACRO_BODY`、`E_BUILTIN_OR_GENERATED`、`E_UNRESOLVED`、`E_CONDITIONAL_ACTIVE_COUNT`、`D_COMPLEXITY`を構成IDつきで出す（ADR-002の規則）。
- S関数とE関数の対応はC++エンジンが関数定義の物理位置で決める。対応が取れたE値はそのS関数のレコードに付ける。
- S関数が構成のプリプロセスで除外されたアームにある場合、その構成のE/Dは`not_applicable`とする。除外を確認できないのに対応するE関数がない場合は`unknown/unmatched_function`とする。
- S関数に対応しないE関数（マクロ展開で生成された関数等）は、`origin: "effective_only"`の関数レコードとしてE値だけを出す。S/Dは出さない。
- E値が確定できない場合（評価範囲が未確定等）は`unknown/unresolved_effective_structure`とし、推定値を出さない。
- `D_COMPLEXITY = E_COMPLEXITY − S_COMPLEXITY`は両方がavailableのときだけ計算する。

**出力**

- スナップショットに`profiles`（ID、利用者が指定した`compile_commands`のパス（POSIX区切り）、エントリ数）を追加し、各ファイルに構成ごとの`{build_profile_id, analysis_status, command_hash, dependency_hash}`を持たせる。スナップショットのスキーマ版を上げる。
- 構成をまたぐ統計（E_MAX、E_RANGE等）は集約（G1）で扱い、本決定には含めない。

**削除するもの**

- 閉じた再生・制限付きプロファイル・ファイル捕捉・明示VFSのための内部経路（エンジンのrequest v3/v4・result v7、`profile_trace`のVFS、`internal_replay`、CLIの`profile_input`）は公開経路に置き換えて削除する。二重経路を残さない。

## ADR-017: SQLiteスナップショット保存の最初の形

### 決定（2026-12-24）

- `lcm analyze ... --db PATH`で、解析結果のスナップショットをSQLiteファイルへ追加保存する。PATHがなければ作る。stdoutのJSON封筒は`--db`の有無で変えない。
- `lcm-storage`クレートが保存を担う。SQLiteは`rusqlite`（`bundled`機能、SQLite本体はパブリックドメイン）で同梱し、ホストのSQLiteに依存しない。
- スキーマの版は`PRAGMA user_version`で管理する。ツールの版と違う版のファイルは、古くても新しくても開かず、終了コード40で拒否する（1.0より前は移行しない。ADR-081）。
- 1回の`analyze`は1つのトランザクションで1スナップショットを書き、完了したときだけコミットする（ADR-015の原子的公開）。保存に失敗したら終了コード40とし、stdoutに結果の封筒を出さない。
- 最初の版のテーブルは、基本設計書 §6に沿って次だけとする: `snapshot`（ID、スナップショットのスキーマ版、ツール版、作成時刻UTC）、`build_profile`、`source_file`（パス、入力ハッシュ、解析状態）、`function_record`（ファイル、関数の順番、名前、範囲）、`metric_value`（entity_kind、entity_id、build_profile_id、metric_id、scope、value、numerator、denominator、formula_version、availability、unavailable_reason。scopeは複数スコープを持つmetricの値を元の形に戻すために要る）。カタログ・集約・証跡・マクロ対応のテーブルは、それを使う機能で追加する。
- 作成時刻はスナップショットの識別のための記録で、メトリクス値の決定性（NFR-001）には含めない。
- スキーマ版2（2026-12-24追加）: ファイルごとのビルド構成の記録（`file_profile`: source_file、build_profile_id、analysis_status、command_hash、dependency_hash）と、関数レコードの`origin`（`source`/`effective_only`）を保存する。スナップショットのJSONにある事実は、SQLiteからも同じ値で読み戻せるようにする。
- スキーマ版3（2026-12-25追加、ADR-022）: `function_record.effective_name`（TEXT、null可）を加える。
- スキーマ版4（2026-12-25追加、ADR-023）: `snapshot`に、使った設定ファイルのパス・SHA-256と`excluded_file_count`を加える。
- スキーマ版5（2026-12-25追加、Issue #57。着地順で版4から付け直した）: 解析結果を届いた順にSQLiteへ書き、確定後に入力順で読み戻してJSONを書き出すため（ADR-015）、`source_file.ordinal`（入力順、スナップショット内で一意）と、`metric_value`から属するファイル・関数レコードへの参照を加える。`metric_value.value`は型を変換しない列とし、整数と実数（`3`と`3.0`）を区別して保存・読み戻しする。診断も`diagnostic`表に保存し、封筒の`diagnostics`はそこから読み戻す（版3までは診断を保存しておらず、上の「JSONの事実はSQLiteから読み戻せる」を満たしていなかった）。--dbを指定しない解析は、SQLiteの一時データベースを同じ経路で使い、終了時に消す。
- スキーマ版6（2026-12-25追加、ADR-024）: `file_profile.translation_units`（そのファイルを読んだ翻訳単位）を加える。
- スキーマ版7（2026-12-25追加、ADR-026）: マクロ定義の表`macro_definition`を加える。
- スキーマ版8（2026-12-26追加、ADR-035）: includeのディレクティブの表`include_directive`（構成、書かれたファイル、ディレクティブの位置、解決先のノードIDと種類）を加える。
- スキーマ版9（2026-12-26追加、ADR-025のR3）: `function_record.name`をnull可にする（アームごとに名前が違う関数。表を作り直し、IDは保つ）。
- スキーマ版10（2026-12-26追加、ADR-025・Issue #72）: 1つのファイルの中で関数のID・マクロ定義のIDを一意にする索引を加える。
- 版5の補足（2026-12-25、S7のレビューによる）:
  - 順序: 入力の検査（パス、`duplicate_source_path`等の終了10）をすべて終えてから、データベースを開き（失敗は終了40）、それから解析を始める。大規模解析を最後まで走らせてから入力や保存先の誤りで失敗しないため。解析・品質ゲート・書き込みの失敗はその後に起こる。
  - `--db`のファイルはWALモードで書く。長い`analyze`の書き込み中も、`lcm report`等の読み手は直前に確定したスナップショットを読める。読み手がいてもページキャッシュの書き出しが止まらないので、書き手のメモリが出力量で増えない（ADR-015）。
  - `lcm-storage`がファイルを開く経路は一つにする。版の検査は`analyze`でも`report`でも同じで、版ごとの読み分けは持たない。

## ADR-018: 展開前Sの走査は計数に必要な構造だけを確定する

### 決定（2026-12-24、実プロジェクト検証V0の結果による）

lwIP 2.2.1とFreeRTOS-Kernel 11.3.0の検証で、関数の64%・82%のSが`unproven_source_structure`になった。主因はインラインアセンブリ、typedef名を型とする宣言、式中の型名（キャスト・`sizeof`）で、いずれもLCM-BC-v1の計数に関係しない。また、条件付きメンバーを持つ構造体で状態数の上限を超え、ファイルの残り全体の関数が失われた。

- 展開前の走査が確定するのは、LCM-BC-v1とADR-004の計数に必要な構造だけとする: `if`/`else`/`for`/`while`/`do`/`switch`の範囲と本体、`switch`に属する`case`/`default`、`?`、`&&`/`||`、`return`、ネスト深度を決める本体の入れ子。
- それ以外の文（宣言、式文、キャスト、`sizeof`、`asm`/`__asm`/`__asm__`文、typedef名を含む型）は、同じ括弧深さの`;`まで、または対応の取れた`{}`/`()`までの不透明なトークン列として扱い、文法を確かめない。不透明な列の中の`?`と`&&`/`||`は数える。GNUのラベルアドレス`&&label`は従来どおり論理演算子として数えない。
- `#if`グループの各アームが、括弧の深さを変えず、制御構造の見出しや本体を途中で切らない場合は、状態を分けずにアームを順に数える（ADR-001の「各アームを一度ずつ」）。状態を分けるのは、アームによって構造が変わる場合だけとする。関数本体の外にある`#if`グループでは状態を分けない。
- `unproven_source_structure`にするのは、制御構造の見出し・本体の範囲を決められない場合（関数内で括弧が対応しない、アーム間で構造が食い違い表せない、`;`のないマクロ呼び出しのために制御構造の本体を決められない等）に限る。状態数の上限を超えた場合の`analysis_limit_exceeded`は、その関数だけに適用し、後続の関数を失わない。
- ADR-001の「推定しない」原則は変えない。確定できない範囲は従来どおりunknownにする。
- 補足（2026-12-26、Issue #70・S14の原因分析による）:
  - 関数本体の中の`#define`・`#undef`は、ほかの指令と同じく構造ではない（走査は読み飛ばす）。
  - 成り立たないアームの組合せ: 走査はグループ間の条件の相関を知らないので、どの翻訳単位にもない組合せの状態も作る。字句として構造が成り立たない状態（`if`のない`else`、何も閉じない閉じ括弧、関数の`}`の後のトークン、制御構造の見出しの`(`の欠落、`while`のない`do`の本体、`switch`の外の`case`・`default`、見出しの中の`;`など）は、関数の範囲を作る組合せではない（ADR-025 R2）ので捨てる。関数の最後の`}`で開いたままの状態も捨てる。ただし、捨てた後に残った状態が、関数の中のすべてのアームを読んでいなければ（どの残った状態も入らなかったアームがあれば）`unproven_source_structure`とする。マクロの展開で構文が成り立つ書き方（`if unlikely(x)`のような見出し、マクロが出す`}`や`else`）は、そのアームを読む状態がすべて捨てられることで分かり、そのアームを数えずに値を出すことはない（各アームを一度ずつ数える、ADR-001）。残った状態がなければ従来どおりunprovenとする。`;`のないマクロ呼び出しのように構造を証明できない失敗は、捨てずにunprovenのままとする。
  - 文の位置の`NAME(args) { … }`（識別子と対応の取れた`()`の直後に`{`が続く形。マクロ以外では書けない）は、`NAME(args)`を不透明な列、`{ … }`を複合文として読む。中の制御構造は通常どおり数え、マクロ自体はSの点にならず、ネスト深度も増やさない。そのブロックの直後の`else`はそのブロックに付く（`if`と同じ形として範囲だけを決め、点にしない）。マクロが隠す分岐・ループは展開前の字句にないのでSに入らない（ほかのマクロと同じ）。そのため、この形の中の`NESTING_DEPTH`はEの値より小さくなり得る。名前（`FOREACH`など）からの推測はしない。
  - マクロ呼び出しの括弧の中に制御構造がある場合（`LWIP_ERROR(…, do { … } while (0))`など）は、引数がマクロの本体のどこに置かれるか分からず入れ子と`return`の意味を決められないので、従来どおり`unproven_source_structure`とする。
  - 捨てた組合せは値に影響させない（2026-12-26、S15の質問から）: `NESTING_DEPTH`、文数、`COGNITIVE_COMPLEXITY`の点など、組合せによって違いうる値は、関数の最後まで残った組合せだけから決める。後で捨てる組合せが途中で読んだ深さや文を残さない。例: `#if A`の`if (x) {`と`#if !A`の`if (y) {`に続く共通の`if (z)`は、両方の見出しを取る組合せが閉じずに捨てられるので、深さは3ではなく2。

## ADR-019: 実プロジェクト検証V1を受けたE評価と関数対応の調整

### 決定（2026-12-25、lwIP 2.2.1・FreeRTOS-Kernel 11.3.0の構成付き検証V1による）

- 構成付き解析はClangの組み込み関数（`__builtin_va_start`、`__builtin_bzero`、`__builtin_constant_p`等）を、通常のコンパイルと同じく登録してから構文解析する。登録漏れによる`frontend_error`は不具合であり、Eを失う理由にしない。
- Eの評価文脈（ADR-004）で、次は分岐点を含まない要素として評価済みとみなし、0点として通過させる: インラインアセンブリ文（`asm`/`__asm__`、オペランドを含む）、`offsetof`、ブロックスコープの構造体・共用体・列挙型の宣言。これらを理由に`unresolved_effective_structure`にしない。中に式を持つ場合（`asm`の入出力オペランド等）は、その式に`?`や`&&`/`||`があれば通常どおり数える。
- S関数とE関数の対応（ADR-016）は、関数名のトークンと本体の`{`/`}`がファイル上の同じ物理位置に書かれていれば成立する。戻り値の型や引数リストの中でマクロが展開されていても（例: stdboolの`bool`）、それだけで対応を不成立にしない。関数名または本体の波括弧がマクロ展開で生じる場合は、従来どおり対応させず`effective_only`とする。
- 展開前の走査が状態数の上限やあいまいな範囲でファイルの関数境界を確定できなかった場合、そのファイルの`FUNCTION_COUNT`・`S_TOTAL`等のファイル集計は0ではなくunknownとし、理由を付ける（ADR-006）。

### 補足（2026-12-25、E5の実装時に確定）

- 組み込み関数の呼び出しは通常の関数呼び出しとして扱い、引数の式は評価されるものとして数える。Clangが引数を評価しない組み込み関数として定義しているもの（`__builtin_constant_p`、`__builtin_object_size`等。Clangの組み込み関数表の属性`u`）は、その引数を`sizeof`の式オペランドと同じ「言語規則で評価しない式」（ADR-004）として扱い、加点しない。
- `va_arg`（`__builtin_va_arg`）とGNUのラベルアドレス`&&label`も分岐点を含まない要素として0点で通過させる。`va_arg`の第1引数の式は通常どおり評価し、型の中の可変長配列の大きさは他の型と同じく検査する。`asm goto`のラベルも同様に0点とする。GNUの計算型`goto *式`はADR-004の`goto`と同じく分岐点として加点せず、ジャンプ先の式は通常どおり評価して数える。

### 補足（2026-12-27、Issue #76: GNUの文式）

- 文式`({ … })`は、中の複合文を通常の文として評価する。これを理由に`unresolved_effective_structure`にしない。中の制御構造・`?`・`&&`/`||`はEの点に通常どおり数え、起源（`E_SOURCE`・`E_MACRO_BODY`等、M_*_CONTRIBUTION）は他の点と同じく各トークンの位置で決める。文式そのものは点にならない。
- 中の文は`STATEMENT_COUNT`のEに数える（ADR-030の列挙のとおり。文式の最後の式文も式文として数える）。
- 深さ（`NESTING_DEPTH`のE、`COGNITIVE_COMPLEXITY`のEの入れ子）: 文式の中の制御構造は、その文式を含む文の深さより1つ深いとする（文式が`while`の条件にあれば、その`while`の本体と同じ深さ）。文式は関数の中の小さな本体として扱う。
- 値が変わるのは、今まで文式のために`unknown/unresolved_effective_structure`だった関数だけで、利用可能だった関数の値は変わらない（文式を含まないため）。式の版は上げない。

## ADR-020: 複数構成の実プロジェクト検証V2を受けた調整

### 決定（2026-12-25、FreeRTOS-Kernel 11.3.0のPOSIX構成とARM Cortex-M4F構成による検証V2）

- 属性（`__attribute__((...))`、`__declspec(...)`、`[[...]]`）は、関数・引数・変数・型のどれに付いていても宣言の性質として扱う。分岐点を含まないので0点とし、`unresolved_effective_structure`の理由にしない（例: `naked`、`weak`、`used`、`section`、`interrupt`、`aligned`、`cleanup`）。属性の引数は実行時に評価されない（定数式または名前の参照）ので数えない。
- 同じファイルの`effective_only`関数で、関数名のトークンと本体の`{`/`}`がファイル上の同じ物理位置に書かれているものは、構成をまたいで一つの関数レコード（同じID）とする（ADR-019の対応付けと同じ基準）。関数名か本体の波括弧がマクロ展開で生じる関数は、従来どおり構成ごとに別のレコードとする。
- 束ねた`effective_only`関数の、各構成でのEは次のとおり。
  - ファイルを解析できた構成でその関数が現れない場合は`not_applicable`（その構成ではコンパイルされない。source関数の選択されなかったアームと同じ）。
  - ファイルのEが得られない構成（missing_header等）では、その理由を付ける。
  - データベースにファイルのエントリが無い構成は`not_available/missing_build_profile`。
  - profile統計（FR-030）はsource関数と同じ集合規則で計算する。
- `--system-include [NAME=]DIR`: 名前付きはその名前の構成だけに、名前なしは全構成に適用する（`--compile-commands [NAME=]PATH`と同じ形）。クロス構成にホストのlibcヘッダーを混ぜないため。
- マクロ本体の`do { ... } while (0)`も、ADR-004どおりループとして1点とする。マクロ本体由来の点は`E_MACRO_BODY`に分かれるので、利用者は区別できる。変更しない。

## ADR-021: 集計G1（`lcm report`）の入力・欠損の扱い・worst profile

### 決定（2026-12-25）

- 集計は保存済みスナップショットから行う: `lcm report --db PATH [--snapshot ID] --group-by LEVEL --metric ID,... [--stats sum,min,max,mean] [--worst-profile]`。`--snapshot`を省略すると、そのDBで最後に公開されたスナップショットを使う。解析は再実行しない。出力はFR-036の封筒で、各行は[集計仕様 §9](aggregation.md#9-出力モデル)の形（group、metric_id、stats、evidence）とする。
- G1の集計単位（LEVEL）は`function`、`file`、`directory`、`repository`。`module`（`lcm.toml`が必要）、比率の再計算、median/p90/p95/top-NはG2で扱う。G1で要求されたら、未対応を示すエラー封筒を返す（推測で代用しない）。
- 集約方法は[メトリクスカタログ §11](metric-catalog.md#11-式集約ポリシー)の分類に従う。G1で扱うのは`unique-source additive`（sum）、`function distribution`（sum/min/max/mean）、`defined max/mean`（基になる関数の値から再計算）の3分類だけとし、それ以外の指標を要求されたらエラーとする。
- 対象集合と欠損:
  - `not_applicable`の値と、profileのデータベースにエントリが無いファイルの`missing_build_profile`は対象集合から外す（ADR-006、FR-030と同じ集合規則）。
  - 残った集合に`not_available`または`unknown`の値が一つでもあれば、そのグループの統計値はすべてunavailableとし、集合の中で最初に現れた値の可用性と理由を付ける。欠けた値を除いた合計や最大値を、確定値として出さない（ADR-019と同じ考え方）。
  - `evidence`には、対象集合のmeasured件数とunknown/not_available件数を必ず出す。どれだけ測れたかは、ここで分かる。
  - 対象集合が空なら、sum/min/max/meanはnull（not_applicable）とし、0にしない（集計仕様 §4.2）。
- ビルド構成とscope: 各行は常にscopeとprofileで分かれる（集計仕様 §5）。指標のscopeは一つに決まり、E/D由来の指標は常にprofileごとの行に分けるので、`--group-by`には集計単位だけを書く（`build-profile`・`scope`は受け付けない）。S/Pの値はprofile数だけ重複して加算しない。
- 補足（2026-12-25、C7の実装時に確定）:
  - `directory`の集計は累積とする。ファイルはその上位のすべてのディレクトリ（ルートは`.`）に属する。`repository`は全体を一つのグループとし、pathはnull。
  - 値は、その値のentityと同じかより粗い単位のグループにだけ属する。ファイル単位の値は`function`グループに現れない。
  - `--stats`の既定はsum,min,max,mean。`--stats`が効くのはfunction distributionの指標だけで、additiveの指標は常にsum、defined max/meanの指標は定義どおりの統計を出す。
  - `worst_profile`は、グループの各profile行に統計ごとに付ける。
  - G1は推定値を扱わないので、`evidence`は`measured_count`、`unknown_count`、`not_available_count`、`excluded_count`（not_applicableとmissing_build_profileの件数）とする。
- 補足（2026-12-26、C15で見つかった二重計上の修正）: 同じ指標の値が一つのファイルの中で複数の粗さのentityにある場合（例: `PP_BRANCH_COUNT`・`PP_ELIF_COUNT`・`P_COMPLEXITY`・`PP_ACTIVE_BRANCH_COUNT`・`M_UNRESOLVED_EXPANSION_COUNT`はファイルと関数の両方。関数の値はファイルの値の部分集合）、`file`・`directory`・`repository`のグループにはそのファイルで最も粗いentityの値だけを入れる。ファイルの値があればファイルの値、なければ関数の値。マクロ定義の値は、ファイル・関数の値がない指標（マクロ定義だけの指標）のときだけ入れる（ADR-031）。`function`グループは関数の値、`macro`グループはマクロ定義の値だけを使う。
- `--worst-profile`: E/D由来の指標について、グループと統計ごとに、値が最大のprofileを`worst_profile: {metric_id, stat, value, build_profile_id}`として行に付ける。同じ値ならprofileの指定順で先のものとする。その統計値がunavailableなprofileがあるグループでは、worst_profileもunavailableとする。

## ADR-022: 関数の同一性は本体の波括弧の物理位置で決める

### 決定（2026-12-25、E9のV2再測定による）

- 背景: S5以降、展開前の走査は`static portTASK_FUNCTION( prvIdleTask, pvParameters ) {`を、名前`portTASK_FUNCTION`のsource関数として見つける。Clangはその同じ定義を`prvIdleTask`と呼ぶ。名前のトークン位置が違うので、ADR-019の規則では対応せず、同じ関数が二つのレコードになっていた（source側のEはunmatched_function、effective_only側にE）。
- 一つのファイルの中で、本体の`{`と`}`の物理位置が同じ関数定義は一つしかない。そこで、S関数とE関数の対応（ADR-016/019）と、構成をまたぐ`effective_only`関数の束ね（ADR-020）は、どちらも「本体の`{`と`}`がどちらもファイル上に書かれていて、その物理位置が一致する」ことだけで成立するものとし、名前のトークン位置は条件にしない（ADR-019の第3項とADR-020の第2項をこれで置き換える）。本体の波括弧のどちらかがマクロ展開で生じる関数は、従来どおり構成ごとの`effective_only`とする。
- 関数レコードの`name`は従来どおりsource関数の名前（ファイル上の語）とする。対応したE関数の名前（Clangの名前）がそれと異なる場合は、レコードに`effective_name`として出す。関数をコンパイルする全構成で名前が同じときはその名前、構成によって異なるときはnullとし、警告の診断を出す。`effective_only`レコードの`name`は従来どおりClangの名前とする。構成をまたいで束ねた`effective_only`レコードで構成によってClangの名前が異なる場合は、構成の指定順で最初に現れた構成の名前とし、同じ警告の診断を出す（IDは波括弧の位置だけから作るので、名前によって変わらない）。

## ADR-023: 設定ファイル`lcm.toml`（M2の範囲）

### 決定（2026-12-25）

- `lcm analyze`は、`--config PATH`で指定したファイル、または指定が無ければ`--root`直下の`lcm.toml`（あれば）を読む。どちらも無ければ従来どおりCLIの指定だけで動く。
- M2で受け付けるキーは次だけとする。未知のキー、型の違う値、廃止したキーは、エラー封筒（`invalid_config`、終了10、details: path・key）で拒否する（推測して読み飛ばさない）。

```toml
[analysis]
exclude = ["third_party/**", "build/**"]  # --root相対のPOSIX形式のglob。対象ファイルから除く
require_complete = false                   # --require-completeと同じ

[[profiles]]
name = "host"                              # --compile-commandsのNAMEと同じ規則
compile_commands = "build/compile_commands.json"   # 設定ファイルの場所からの相対パス
system_include = ["/opt/sdk/include"]      # その構成だけの--system-include
```

- CLIで同じ項目を指定した場合はCLIが優先し、項目ごとに丸ごと置き換える（`--compile-commands`を一つでも指定したら`[[profiles]]`は使わない。マージしない）。
- `exclude`で外したファイルは、どの入力モード（位置引数、`--source-list`、`--compile-commands`）でも対象から外し、スナップショットに含めない。外したファイルの数は封筒の`result`に出す。
- スナップショットには、使った設定ファイルの`--root`相対パスとSHA-256を記録する（再現性のため。ファイルを使わなかったときはnull）。
- 品質プロファイル・閾値・計数プロファイル（M3）と、モジュール規則（G2、集計仕様 §8）はM2では受け付けない。使う機能を作るときに、その機能と一緒にキーを加える。
- リポジトリに`lcm.toml.example`を置き、M2で受け付ける全キーを説明する。
- 補足（2026-12-25、C8のレビューによる）:
  - `exclude`のglobで使える特殊文字は`*`・`?`（一つのパス要素の中）と、要素全体の`**`（0個以上の要素）だけとする。`[`・`]`・`{`・`}`を含むパターンは、黙って文字どおりに照合せず`invalid_config`で拒否する。
  - `exclude`は`--root`相対の字句的に正規化したパスで照合し、ファイルの存在やroot内かの検査より前に適用する（まだ生成されていない除外ファイルがデータベースに載っていても失敗しない）。
  - `[[profiles]]`の`compile_commands`は、スナップショットの`profiles[].compile_commands`に設定ファイルに書かれた文字列のまま記録する（ADR-016の「利用者が指定したパス」。カレントディレクトリや絶対パスで記録を変えない）。
  - 同じ`name`の`[[profiles]]`が二つあれば`invalid_config`（key: `profiles[i].name`）とする。

## ADR-024: 翻訳単位が読んだプロジェクト内ヘッダーを解析対象に含める

### 決定（2026-12-25）

- 背景: `--compile-commands`で解析すると、スナップショットのファイルは`compile_commands.json`のエントリ（`.c`）だけになり、プロジェクト内のヘッダーは展開前（S/P）にも展開後（E）にも現れなかった（V1/V2のlwIP・FreeRTOSで確認）。要求はCソースとヘッダーの両方を展開前に解析することで（FR-001）、マクロ定義の多くはヘッダーにある。
- ビルド構成付きの解析（`--compile-commands`または`lcm.toml`の`[[profiles]]`）では、解析する翻訳単位のどれかが読んだファイルのうち、`--root`の下にあるものを解析対象に加える（読んだファイルはADR-016の`dependency_hash`の入力と同じ集合）。`--root`の外（システムヘッダー、sysroot、Clangの組み込みヘッダー）は加えない。`exclude`（ADR-023）は加えたファイルにも適用する。拡張子やディレクトリ走査では選ばない。source-onlyの解析は従来どおり利用者が指定したファイルだけを対象にする。
- 加えたファイルはエントリのファイルと同じく、S/Pをファイルごとに一度だけ計算する。
- 構成ごとのエントリは、そのファイルを読んだ翻訳単位の（`--root`相対の）パスの一覧と`analysis_status`を持つ。`command_hash`と`dependency_hash`は翻訳単位のものなので、ヘッダーには持たせない。ある構成のどの翻訳単位もそのファイルを読まなかった場合、その構成のE/Dは`not_available/missing_build_profile`とする（データベースにエントリが無い`.c`と同じ。ADR-021の集合規則で除外される）。
- ヘッダーに書かれた関数（本体の`{`と`}`がどちらもそのヘッダー上にある関数。ADR-022）のEは、構成ごとに、その関数をコンパイルした翻訳単位の結果から決める。
  - コンパイルした全翻訳単位でEの値（`E_COMPLEXITY`と起源内訳、`E_CONDITIONAL_ACTIVE_COUNT`）がすべて一致すれば、その値を構成の値とする。
  - 翻訳単位によって値が違えば、その構成のEを`unknown/translation_unit_dependent`とし、違う値を出した翻訳単位を示す警告の診断を出す。推定や代表値の選択はしない（FR「同一ヘッダーを複数翻訳単位が使用する場合、同じ指標を暗黙に二重計上しない」）。翻訳単位ごとの値を見る利用単位のビューは別Issueとする。
  - コンパイルした翻訳単位のどれかでEが利用不可（`frontend_error`等）なら、一致を確認できないので、その理由で利用不可とする。
  - ヘッダーを読んだ全翻訳単位で関数が除外されたアームにあれば`not_applicable`とする（ADR-016）。
- `effective_only`の関数の束ね（ADR-020/022）も、翻訳単位をまたいで同じ規則で行う。
- 解析規模（NFR-003、ADR-015）の物理LOCには、加えたヘッダーも正規化パスごとに一度だけ数える。
- 補足（2026-12-25、E12の質問への回答）:
  - ファイルの構成ごとの扱いは、入力に指定したかどうかではなく構成ごとに次の順で決める: その構成で解析する翻訳単位ならTUのエントリ、そうでなくその構成で解析した翻訳単位のどれかが読んでいればヘッダーのエントリ（上の規則）、どれも読んでいなければ`missing_build_profile`。位置引数に書いたヘッダーや、ほかの`.c`に`#include`される`.c`も同じ規則に従う。
  - 本体の波括弧がマクロ展開から来る定義（`effective_only`）がヘッダーの中で展開される場合、一つの構成の中では（ファイルのパス、定義を生む展開の開始位置、Clangの名前）が同じものを一つのレコードにまとめ、値は上の翻訳単位の規則で決める。構成をまたいでは束ねない（ADR-022のまま）。
  - 一致の判定には、Eの値に加えて`MACRO_TRACE_COVERAGE`の分子・分母と、ファイルの`M_UNRESOLVED_EXPANSION_COUNT`も同じ規則で使う。ある翻訳単位で利用不可なら、ほかの翻訳単位の値が食い違っていても、翻訳単位の順で最初の利用不可の理由を使う。
  - 診断のまとめ（2026-12-26、E13）: 一つの構成の中で、警告（severity warning）のうち、code・message・位置が同じで、位置がそれを報告した翻訳単位自身のファイルの外（ヘッダー等）にあるものは、入力順で最初の翻訳単位の診断として1件だけ残す。診断の`path`（報告した解析ファイル）と位置の意味は変えない。エラーは、その翻訳単位の結果を利用不可にした理由なので、翻訳単位ごとに残す。

## ADR-025: 展開前の関数範囲を本体の波括弧の対で決める（lwIPの曖昧範囲の解消）

### 決定（2026-12-25、S8の調査による）

- 背景: lwIP 2.2.1では、展開前Sの`ambiguous_source_range`が468件あった（`.c` 145件・22ファイル、`.h` 323件・155ファイル）。原因は7種類で、多くは一つの原因の後ろで同じファイルの関数が次々に失われる連鎖だった。E側で`effective_only`になる78件はすべて`.c`の曖昧範囲の中にある。FreeRTOSの`.c`は0件、ヘッダーは23中12ファイルがR1の原因で曖昧。
- R1 リンケージ指定: トップレベルの`extern`＋文字列リテラル＋`{`（`extern "C" {`）は関数本体ではない。その`{`と対応する`}`は関数の外の透明な括弧として扱い、括弧の深さを変えない。中の宣言・関数定義はトップレベルのものとして走査する。`{`と`}`が別々の条件グループ（`#ifdef __cplusplus`）にあってもよい。
- R2 本体の波括弧の対: 関数の候補を本体の`{`ではなく（`{`、`}`）の対で持つ（ADR-022の同一性と同じ軸）。
  - 条件グループのアームの組み合わせのうち、波括弧の対応が取れない状態（`}`が余る、ファイルの終わりで本体が閉じない、括弧が合わない）は、Cの翻訳単位として成立しないので、ほかに成立する状態があれば捨てる。これは構成の推定ではない。波括弧の対応というCの文法上の事実だけで、展開前の字句から決定的に決まる。どの構成が選ばれるかは決めない。
  - 捨てた状態だけが通るアームの範囲（成立する状態のどの経路にも現れないアーム）は、その範囲だけを`ambiguous_source_range`として出す。同じファイルのほかの関数には影響させない。
  - 同じ`{`がアームによって別々の`}`に対応する場合は、（`{`、`}`）の対ごとに別のsource関数とする。範囲が重なってもよい（アームごとに別の定義があるときに全アームを数えるのと同じ）。Sは従来どおり範囲の全トークンを数え、範囲の中で波括弧の入れ子が合わなければその関数のSを`unknown/unproven_source_structure`とする（範囲は確定）。
  - 関数のIDに使う条件分岐の経路は、閉じる`}`の位置の経路とする。IDには、頭の開始位置・署名・この経路に加えて、本体の`{`と`}`の物理位置を入れる（2026-12-26、Issue #72。ADR-022の同一性は両方の位置で決まり、`{`か`}`の一方だけが違う候補の組に同じIDが付くと、集計で値が失われるため）。一つのファイルの中で関数のID・マクロ定義のIDは一意とし、重複はスナップショットを書く所とSQLiteの制約で内部エラーとする。
  - すべての状態が成立しない場合、マクロ展開から来る波括弧（ADR-022）、状態数の上限は従来どおりとする。
- R3 アームごとに違う頭: 同じ本体`{`に合流する関数の頭がアームごとに違い、各アームの頭がそれぞれ単独で関数定義の頭の形（指定子・戻り値型・名前・引数リスト）をしている場合は、一つの関数とする。開始位置はどのアームの頭よりも前の、最初のトークンとする。これはADR-001「関数同定」の、先頭の識別子だけが違う場合の例外を一般化して置き換える。
  - 名前が全アームで同じならその名前。違う場合は`name`をnullとし、各アームの名前を示す警告の診断を出す（名前は`effective_name`で構成ごとに分かる。ADR-022）。
  - 引数リストがアームによって違う、または条件グループが引数リストの中にある場合、`PARAMETER_COUNT`は`unknown/ambiguous_source_range`とする。Sは範囲の全トークンから数える。
  - IDの署名は、全アームの頭のトークンを、ディレクティブを除いて出現順に並べたものとする。
- R4 頭の前のマクロ呼び出し: 宣言部の前の素性不明の識別子を宣言部に含める規則（ADR-001、`END_TEST`）を、`;`や`}`で区切られていない括弧付きの呼び出し（例: `LWIP_MEMPOOL_DECLARE(...)`）にも広げる。
- 採らないもの: `#if 0`を偽として扱うこと（条件を評価しない原則のまま。R2の「捨てた状態だけが通るアーム」で足りる）。アームの中で括弧が余る形（lwIP `ipv6cp.c`の`));`）は救わず、R2の規則でその範囲だけ曖昧にする。
- 補足（2026-12-26、S10のレビューによる）:
  - 各アームに頭と`{`があり`}`が共通の形（`{`が違い`}`が同じ）も、対ごとに別のsource関数とする（R2）。一つの`{`に頭が合流する形だけがR3の対象。
  - 状態を捨てるのは、同じアームの中にほかに成立する状態があるときだけとする。アームの状態がすべて成立しない場合（`ipv6cp.c`の`));`）は、従来の回復（その文だけを曖昧にして続ける）とし、確定していた関数を失わない。
  - 捨てた状態だけが通るアームは、中に関数の頭がなくても`ambiguous_source_range`とする（アームの途中で捨てた状態に頭があったかを見落とさないため）。
  - 構成ごとの対応（ADR-016）: 対ごとに、その対を作る状態が頭から`}`までに通るアームの組（`#else`のない`#if`の、書かれていない偽の側を含む）を持つ。構成でどの組も選ばれなければ、その対はその構成の関数ではなく`not_applicable`とする。頭・`{`・`}`の位置が除外されたアームにあるかだけでは決まらない（lwIP `ip4.c`の`ip4_output_if`: `IP_OPTIONS_SEND`が1の構成では（824、854）の対は、3つの位置がどれも有効でも作られない）。
  - 範囲の中で条件グループが閉じていない対のSの扱いは、下のS12の補足（Issue #65）で決めた。
- 補足（2026-12-26、S12のレビューとIssue #65）:
  - R3の開始位置: ADR-001の例外の形（各アームの頭が先頭側の識別子（括弧や記号を含まない単語）だけで違い、その識別子が頭の残りより前に閉じた条件グループの中にあり、残りの頭（戻り値型・名前・引数）が全アームで同じ）は、R3でも従来どおり、その識別子を除いた共通の頭の先頭を開始位置とし、IDの署名もその範囲のトークンとする。R3はこの例外を残したまま、名前・引数・戻り値型が違う形へ広げるもので、置き換えるものではない（lwIP `init.c`の`lwip_init`、`pppos.c`の`pppos_input`の範囲とIDは変わらない）。「どのアームの頭よりも前の最初のトークン」は、それ以外の形に使う。
  - Issue #65（範囲が条件グループを切る対のS）: 対を作る状態の条件（S10の補足の、対ごとのアームの組）に現れる条件グループは、その条件が使うアームのトークンだけを範囲の中から数え、ほかのアームのトークンは数えない（そのアームは別の対の範囲に属する）。範囲が切るグループ（範囲の中で始まるか終わるが、両方ではない）はこれに当たる。範囲の中で始まって終わるグループでも、対の条件に現れれば同じとする（下の例の825〜840行）。対の条件に現れないグループは、Sの原則どおり全アームを数える。対を作る状態がグループの全アームを通るなら、結果として全アームを数える。（S13の実装で、初めの文言「範囲の中で始まって終わるグループは全アーム」と例の矛盾を、この形に直した。）こうして選んだトークンで波括弧の入れ子が合わなければ、従来どおり`unknown/unproven_source_structure`とする。例: lwIP `ip4.c`の`ip4_output_if`の（824、854）の対は、825行の`#if IP_OPTIONS_SEND`の書かれていない偽の側を通るので826〜839行を数えず、848〜853行のグループは全アームを数える。（824、827）の対は範囲の全トークン（真のアーム）を数える。
- 補足（2026-12-31、Issue #114。0.5.0の試用で見つかった）:
  - 背景: lwIP `lcp.c`の`lcp_resetci`（658〜771行）が、658→1818、658→2305の偽の範囲の関数としても出て、`FUNCTION_LOC`が`available`のまま、警告なしに出た。同じ条件の二つのグループの片方に`{`、もう片方に`}`がある形が3組あり、R2はアームをグループごとに独立に組み合わせるので、「前のグループは真、後のグループは偽」のような組み合わせで全体の波括弧が釣り合い、偽の対ができた。R2の前提「波括弧の釣り合う組み合わせはCの翻訳単位として成立する」は、同じ条件のグループで違うアームを選ぶ組み合わせには成り立たない。間でマクロが変わらなければ、同じ式は同じ値になるからである。
  - 規則: 条件のディレクティブの種類と字句の列が同じグループ（`#elif`・`#else`を含め、グループの全ディレクティブが同じもの）が、間に`#define`・`#undef`・`#include`系・`#pragma`のない所で続くとき、状態は前のグループと同じアームを選ぶ。条件の値は決めない（どのアームかは今までどおり両方を組み合わせる）。選んだアームの違う状態は、合流しても許す組み合わせが増えも減りもしないときだけ合流させる（違う条件が一つだけなら、許すアームの和にする。二つ以上違えば合流させない）。状態の数の上限は変えない。
    - 選択を捨てる時: 状態が`#define`・`#undef`・`#include`系・`#pragma`を通ったら、その状態の選択を全部捨てる。次の同じ条件のグループが別のアームの中にあって通らなくても、古い選択を後のグループまで持ち越さない。
    - 許すアームが、そのグループの選び方の全部（`#else`がなければ「どれも選ばない」も含む）になった条件は、制約がないので持たない。持ち続けると、入れ子の条件（`#if A`の中の`#if B`）が続くだけで状態が倍々に増え、前は読めたファイルが上限に達する。
  - 結び付けないもの: 条件に`__LINE__`・`__COUNTER__`が直接書かれたグループ（同じ式でも値が違い得る）。`#ifdef M`と`#if defined(M)`、`#ifdef M`と`#ifndef M`のように、字句の違う同値・否定の条件（字句の同一だけを見る）。マクロを通して`__LINE__`などに展開される条件は、展開しないと分からないので見ない。文書に知られた限界として書く。
  - 条件の違うグループの組み合わせで、一つの`{`に複数の`}`が付くときは、R2のとおり対ごとに別の関数とする（アームごとに本当に別の定義があり得るため）。
  - 採らないもの: 一つの`{`に複数の`}`がある対の値を、すべて`unknown`にする案。存在しない関数が残り、本物の関数の値も失うため。
- 実装はR1、R2、R3/R4の順に別の変更とする。既存のgolden値（`tests/fixtures/c/functions/ambiguous.c`等）はこのADRから手で導き直す。

## ADR-026: マクロ定義エンティティ（最初の形）

### 決定（2026-12-26、Issue #55、ロードマップP1「マクロ定義・参照・展開追跡」）

- エンティティ: 解析対象のファイル（ADR-024でヘッダーを含む）に書かれた`#define`ディレクティブ一つを、マクロ定義一つとする。全条件アームの`#define`を含み、同名の再定義も別の定義とする（`M_DEFINITION_COUNT`と同じ集合）。IDは（ファイルのroot相対パス、マクロ名トークンの物理位置[行,列]）。構成をまたいで同じ位置の定義は同じエンティティとする（ADR-022と同じ考え方）。
- レコード: 各ファイルに`macros`配列を持たせ、各要素は`id`、`name`、`kind`（`object_like`/`function_like`）、`source_range`（`#`からディレクティブの終わりまで。行継続を含む）、`values`を持つ。値の`entity_kind`は`macro`。定義の列挙は展開前の走査で行い、構成に依存しない。
- エンティティを作らないもの: コマンドライン（`-D`）、組み込み、`--root`の外のファイルで定義されたマクロ。それらへの参照はどの定義にも数えない。
- `M_PARAMETER_COUNT`（構成なし）: function-likeマクロの仮引数の数。`...`と`name...`は1つと数える。object-likeは`not_applicable`。
- `M_REFERENCE_COUNT`（構成ごと）: その構成の翻訳単位でClangがこの定義を展開した呼び出しのうち、呼び出しの名前トークンが解析対象のファイルに書かれている位置の、異なる数。
  - `#if`/`#elif`の式の中の展開を含む。`defined`、`#ifdef`/`#ifndef`、`#undef`は展開ではないので含めない。
  - 別のマクロの置換リストに書かれた参照は、外側のマクロが何回展開されても、その書かれた位置で1回と数える（展開前の記述の数）。同じ位置が複数の翻訳単位で展開されても1回。
  - 定義のファイルをその構成のどの翻訳単位も読まなければ`not_available/missing_build_profile`。読んだ全翻訳単位で定義が除外されたアームにあれば`not_applicable`。定義のファイルを読んだ翻訳単位のどれかでプリプロセスが完了しなければ、翻訳単位の順で最初の理由で利用不可とする（ADR-024と同じ）。それ以外は0を含む件数。
- Issue #55の定義ごとのビュー（構成ごと）:
  - `M_UNRESOLVED_EXPANSION_COUNT`: この定義の展開のうち、展開元・展開先のソース位置の対応を確定できないものの数。数え方は`M_REFERENCE_COUNT`と同じく、解析対象ファイル上の呼び出し位置ごとに1回。
  - `MACRO_TRACE_COVERAGE`: 分子は、その構成の関数のE点（ADR-002）のうち、起源が`macro_replacement`で、spelling locationがこの定義の置換リストの中にある点の数。分母は分子に、起源が`unresolved`で、Clangが最も内側の展開をこの定義の展開と示す点の数を足したもの。展開元の定義を示せない未解決点は、どの定義にも帰属させず、関数・ファイルのビュー（従来の値）にだけ残す。点は関数の同一性（ADR-022/024）ごとに一度だけ数える。分母0はnull（ADR-002）。
- 保存: スナップショットのスキーマ版とSQLiteの版を上げ、マクロ定義の表を加え、`metric_value`からマクロ定義を参照できるようにする。
- `lcm report`（ADR-021）は、この決定の時点ではマクロ定義の値を集計しない（マクロ単位の集計は別Issue）。
- 補足（2026-12-26、E14の質問への回答）:
  - 保存: 定義の構成に依存しない部分（id、name、kind、source_range、`M_PARAMETER_COUNT`）はファイルと一緒に書く。構成ごとの3値（`M_REFERENCE_COUNT`、定義ごとの`M_UNRESOLVED_EXPANSION_COUNT`・`MACRO_TRACE_COVERAGE`）は、あとの翻訳単位がそのファイルを読んで参照を足すことがあるので、全翻訳単位の解析後、公開前の同じトランザクションでまとめて書く。持つのは定義ごとの参照位置の集合と件数だけとし、出力レコードは持たない（ADR-015）。
  - 同じ関数の定義Dへの寄与（分子の点・帰属した未解決点）が、その関数をコンパイルした翻訳単位によって違う場合は、ADR-024のEと同じ規則で、Dの`MACRO_TRACE_COVERAGE`をその構成で`unknown/translation_unit_dependent`とする。翻訳単位をまたいだ和集合や代表値は使わない。
  - `exclude`したファイルは解析対象ではないので、そこに書かれた参照は数えず、そこにある関数の点も数えない。可否の規則（`missing_build_profile`、`not_applicable`、最初の利用不可の理由）は構成ごとの3値すべてに同じく適用する。関数の点は、その関数のEを決める翻訳単位（ADR-024）から取る。
- 補足（2026-12-26、E14の実装で決めた細部）: マクロ定義の値は`scope`を`M`、`entity_kind`を`macro`とする。名前のない`#define`はエンティティにしない（`M_DEFINITION_COUNT`と同じ集合）。仮引数リストが閉じていない定義の`M_PARAMETER_COUNT`は`unknown/unproven_source_structure`。関数の点は、その翻訳単位で関数のEが`available`のときだけ数える。`--require-complete`（ADR-006）はマクロ定義の値も判定に含める。`lcm report`でマクロ定義にだけ値があるmetric（`M_REFERENCE_COUNT`、`M_PARAMETER_COUNT`）を指定すると`unsupported_aggregation`とする（Issue #62まで）。
- この決定に含めないもの: `M_EXPANSION_TOKENS`、`M_EXPANSION_DEPTH`、`M_*_CONTRIBUTION`、`M_SOURCE_EXPANSION_RATIO`（次の決定で、展開ごとの帰属と一緒に決める）、`PP_UNDEFINED_MACRO_COUNT`、`M_REDEFINITION_COUNT`・`M_UNUSED_COUNT`等のP2指標。

## ADR-027: 構成ごとのプリプロセッサ指標（`PP_ACTIVE_BRANCH_COUNT`、`PP_UNDEFINED_MACRO_COUNT`）

### 決定（2026-12-26、ロードマップP1）

- `PP_ACTIVE_BRANCH_COUNT`（P/E、構成ごと、ファイルと関数）: 条件グループのアーム（`#if`/`#ifdef`/`#ifndef`/`#elif`/`#else`が始める範囲）のうち、その構成のどれかの翻訳単位で選ばれたアームの、異なる数（アームの開始ディレクティブの物理位置で数える）。選ばれなかったアームの中にあるグループは評価されないので、そのアームは数えない。include guardも`PP_BRANCH_COUNT`と同じく数える（Pの計数はADR-002の明確化で変えていない）。関数の値は関数の物理範囲（ADR-004）の中で始まるアームだけを数える（`PP_BRANCH_COUNT`の関数値と同じ範囲規則）。
  - 翻訳単位やインクルードごとに選ばれ方が違っても、構成の中で一度でも選ばれたアームを数える（その構成で生きているコードの範囲を表す指標のため。ADR-024の一致規則は使わない）。
  - 可否: その構成のどの翻訳単位もファイルを読まなければ`not_available/missing_build_profile`。ファイルを読んだ翻訳単位のどれかでプリプロセスが完了しなければ、翻訳単位の順で最初の理由で利用不可とする。関数が全翻訳単位で除外されたアームにあれば、その関数の値は`not_applicable`。
- `PP_UNDEFINED_MACRO_COUNT`（P/M、構成ごと、ファイル）: そのファイルの`#if`/`#elif`の式のうち、その構成で評価された式に現れ、評価の時点でマクロとして定義されていなかった識別子（Cの規則で0として評価されるもの）の、異なる名前の数。`defined`の被演算子と`__has_`で始まる組み込み演算子は含めない（`PP_DEPENDENCY_COUNT`と同じ除外）。翻訳単位をまたいで名前の和集合を取る。可否は`PP_ACTIVE_BRANCH_COUNT`と同じ。
  - 展開の中で未定義の識別子（関数名かもしれない）は、マクロとして使われたかを決められないので数えない。
- `lcm report`の集計は、各metricの集約区分（カタログ）に対する既存の扱い（ADR-021）に従う。
- 補足（2026-12-26、E15のレビューによる）:
  - 「評価された」は、Cの短絡評価を含めて実際に値が使われたことを意味する。`defined(X) && X`でXが未定義のとき、右辺は評価されないので数えない（この形は未定義を避ける定型であり、数えると利用者に誤った信号を出す）。判定はClang自身の評価結果（`-Wundef`が対象とする識別子と同じ集合）から取り、式の評価器を作り直さない。この取得のために利用者のコマンドの診断の扱い（`-Werror`等によるエラーへの格上げ、既存の警告の出方、`frontend_error`の判定）を変えてはならない。
  - 構成ごとの値の`scope`は、`PP_ACTIVE_BRANCH_COUNT`を`E`、`PP_UNDEFINED_MACRO_COUNT`を`M`とする（構成のない`P`の値と区別するため）。翻訳単位として解析される`.c`は自分の翻訳単位の値だけを使う（ADR-024の役割）。関数の値はsource関数にだけ付ける。マクロ呼び出しの引数の中の識別子は数えない。

## ADR-028: 並列解析のジョブ数（NFR-004、Issue #59）

### 決定（2026-12-26、C12の実測による）

- `lcm analyze --jobs N`（N≥1）で、翻訳単位×構成のジョブを同時にN個まで走らせる。保存を待つ結果の上限（ADR-015、S7）は別に持つ。出力はNとジョブの完了順にかかわらずバイト単位で同一とする（NFR-004）。
- 既定値は、参照環境（Apple M1、8 GiB）の100万LOCベンチマーク（2構成）でメモリ閾値256 MiB（テスト戦略 §8）を守れる最大の値とする。2026-12-26の実測は次のとおりで、閾値を守れるのは1だけなので、既定値は1とする。

| `--jobs` | 実時間（2構成） | ピークRSS |
|---|---|---|
| 1 | 138 s | 184 MiB |
| 2 | 74〜78 s | 249〜285 MiB |
| 4 | 37〜50 s | 271〜323 MiB |
| 8 | 37.5 s | 336 MiB |

- 1ジョブ増えるごとに約35〜50 MiB（Clangの翻訳単位1つ分）増える。並列の効果は高性能コア数（M1では4）までほぼ線形。
- 1ジョブのときの基準のメモリが122 MiB（S7）から184 MiBに増えた原因はIssue #63で調べる。減らしたあと、同じ規則で既定値を引き上げる（閾値は動かさない）。

- 改定（2026-12-26、C13・Issue #63）: ヘッダーの一致状態が値ごとに翻訳単位のパスの文字列を持っていた（設計からの逸脱。1M LOCで117万本・56 MiB）のを、入力順の序数に直した。直した後の実測（他の作業と同時、RSSは±20 MiBぶれる）は次のとおりで、閾値を繰り返し守れたのは2までなので、既定値を2とする。残る増加の大半はエンジンの1呼び出しの作業メモリで、Issue #66で減らしたあと同じ規則で見直す。

| `--jobs` | 実時間（2構成） | ピークRSS |
|---|---|---|
| 1 | 136〜172 s | 133〜153 MiB |
| 2 | 72〜83 s | 219〜235 MiB（5回） |
| 4 | 43〜56 s | 233〜266 MiB（4回中2回が256 MiB超） |

- 補足（2026-12-26、C12の実装で決めた細部）: Nは正の整数とし、0・負数・数でない値は`usage_error`（終了10）。`lcm.toml`にジョブ数のキーは設けない（出力に影響しない実行時の設定で、スナップショットに記録する設定ではないため。ADR-023の対象外）。入力の順に依存する処理（ヘッダーの一致判定、翻訳単位の順で最初の理由、警告を残す最初の翻訳単位、マクロの参照集計、構成間のS/P一致の検査）は、結果をジョブの順に受け取る側だけで行い、ワーカーはエンジンを呼ぶだけとする。配布はまだ受け取っていない結果から2N個先までに限る。
- 改定（2026-12-26、E18・Issue #66のあと）: エンジンの1呼び出しの作業メモリを減らした（最大の翻訳単位で102→38 MiB）あとの実測（main＋E17＋E18、各3回、`rust-slot`で専有）は次のとおりで、どの値も閾値を大きく下回る。閾値を守れる値のうち最大の8は、ワーカー8本に保存のスレッドが加わって参照環境のコア数（8）を超え、6より遅い。そこで規則を「閾値を守れる値のうち、実時間が最短の値」に改め、既定値を6とする。出力はどの回も同じバイト数（541,706,098 B）。

| `--jobs` | 実時間（2構成） | ピークRSS |
|---|---|---|
| 1 | 148 s | 99 MiB |
| 2 | 80 s | 110 MiB |
| 4 | 39.9〜42.0 s | 130〜133 MiB |
| 6 | 34.5〜34.8 s | 143〜149 MiB |
| 8 | 44.7〜49.2 s | 135〜162 MiB |
- 改定（2026-12-29、ADR-072のC37・C38のあと。Issue #11 comment 8164368930）: ファイルをまたぐ台帳の観測と待つファイルの結果を解析の作業用の表に移したあとの実測（seed-1、2構成、`--no-cache`、各5回、`rust-slot`の1つを持って1回ずつ）は次のとおりで、測ったどの値も閾値を守る。判定は回ごとのぶれ（同じ値で最大30 MiB）があるので5回の最大で行う。規則（閾値を守れる値のうち実時間が最短）により既定値は6のまま。8は2026-12-26の測定で6より遅く（参照環境のコア数を超える）、今回は測っていない。1ジョブ増えるごとに約15 MiB増え、その大半は実行中のエンジンの呼び出しの作業メモリで、順番待ちの窓の結果は1ジョブあたり1〜2 MiB（キャッシュの結果の大きさからの見積もり）。窓を大きさで縛る仕組みは足さない。

| `--jobs` | 実時間（2構成） | ピークRSS（5回の最大） |
|---|---|---|
| 1 | 277〜289 s | 137 MiB |
| 2 | 159〜167 s | 160 MiB |
| 4 | 94〜105 s | 178 MiB |
| 6 | 87〜99 s | 210 MiB |

- 改定（2026-12-30、ADR-097のE45）: エンジンを子プロセスで動かすようにしたあとの、親と子の合計の実測（数え方はADR-097の補足、条件は[テスト戦略 §8](testing.md#8-大規模ベンチマーク)）は次のとおり。閾値を守れる値のうち実時間が最短なのは2なので、既定値を6から2に下げる。1は、2が閾値を守り、2より速くならないので、1回だけ測った。

| `--jobs` | 回数 | 実時間（2構成） | 単純なRSSの合計（最大） | 補正後（最大） |
|---|---|---|---|---|
| 1 | 1 | 278 s | 133 MiB | 133 MiB |
| 2 | 5 | 156〜161 s | 289 MiB | 246 MiB |
| 3 | 5 | 116〜123 s | 368 MiB | 283 MiB |
| 4 | 5 | 100〜109 s | 456 MiB | 328 MiB |
| 6 | 5 | 95〜102 s | 600 MiB | 387 MiB |

## ADR-029: マクロ定義ごとの展開サイズ・ネスト・展開比率・制御寄与

### 決定（2026-12-26、ロードマップP1「マクロ定義・参照・展開追跡」、ADR-026の続き）

- 値はマクロ定義エンティティ（ADR-026）に構成ごとに付ける（`scope`は`M`、`entity_kind`は`macro`）。関数・ファイルには付けない（ファイル等への集計はIssue #62）。
- ソース呼び出し: 定義Dの展開のうち、マクロ名トークンが解析対象ファイルの通常のテキストに書かれているもの。別のマクロの実引数の中に書かれた呼び出しと、`#if`/`#elif`の式の中の呼び出しを含む。`#define`の置換リストに書かれた呼び出しは含めない（その展開は外側のマクロの引数で変わり、外側のマクロの展開結果に含まれる）。位置はマクロ名トークンの物理位置で、`M_REFERENCE_COUNT`と同じく位置ごとに1回と数える。
- `M_EXPANSION_TOKENS`（count）: Dのソース呼び出しの位置ごとに、その呼び出しが最終的に生成したトークン数（再走査と、入れ子のマクロ・実引数の展開をすべて終えた後、呼び出しを置き換えたトークンの数）を足したもの。空に展開されれば0。`#`は1トークン、`##`で連結した結果は1トークン。トークンはClangのトークン列から数え、展開を作り直さない。
- `M_SOURCE_EXPANSION_RATIO`（ratio）: 分子は`M_EXPANSION_TOKENS`、分母は同じソース呼び出しの書かれたトークン数（object-likeは名前の1、function-likeは名前から閉じ括弧までの前処理トークン数）の和。ソース呼び出しがなければ分母0でnull（ADR-002）。
- `M_EXPANSION_DEPTH`（depth）: Dのソース呼び出しの展開ネストの最大。Dの展開を1とし、ある展開の結果を作るあいだに行われた展開（置換リストの再走査と実引数の展開）をその1つ深い段とする。例: `#define A 1`のAは1、`#define B A`のBは2、`#define F(x) x`で`F(A)`と書けばFは2。空に展開されるマクロも1段と数える。ソース呼び出しがなければ0。
- `M_CONTROL_CONTRIBUTION`（count）: ADR-026の`MACRO_TRACE_COVERAGE`の分子と同じ点の数（その構成の関数のE点のうち、起源が`macro_replacement`でspelling locationがDの置換リストの中にある点。関数の同一性ごとに一度、関数のEが`available`の翻訳単位から、翻訳単位で違えば`unknown/translation_unit_dependent`）。展開位置ではなくspellingで帰属させるので、どの定義にも二重に数えない。
- 一致規則: 同じソース呼び出し位置の展開が、その構成の中で（翻訳単位をまたいで、または同じ翻訳単位の別のインクルードで）違うトークン数またはネストになれば、Dの`M_EXPANSION_TOKENS`・`M_SOURCE_EXPANSION_RATIO`・`M_EXPANSION_DEPTH`をその構成で`unknown/translation_unit_dependent`とする。和集合や代表値は使わない（ADR-024と同じ）。
- 可否: `M_REFERENCE_COUNT`の規則（ADR-026: `missing_build_profile`、`not_applicable`、翻訳単位の順で最初の利用不可の理由、`exclude`したファイルの呼び出しは数えない）をトークン数・比率・ネストに、`MACRO_TRACE_COVERAGE`の規則を`M_CONTROL_CONTRIBUTION`に適用する。`--require-complete`はこれらも判定に含める。
- メモリ（ADR-015、Issue #63）: 定義ごとに持つのは、ソース呼び出し位置ごとの（トークン数、書かれたトークン数、ネスト）だけとし、トークンや展開の記録は持たない。保存は`M_REFERENCE_COUNT`と同じく全翻訳単位の後、公開前に書く。
- 集計: 実引数の中の呼び出しは外側の定義の`M_EXPANSION_TOKENS`にも含まれるので、定義をまたいだ和は展開トークンの総数ではない。`lcm report`での扱い（カタログの集約区分の見直しを含む）はIssue #62で決め、それまでは`unsupported_aggregation`とする。
- 補足（2026-12-26、E16の質問への回答）:
  - `#if`/`#elif`の式の中の呼び出しは、`M_EXPANSION_TOKENS`・`M_SOURCE_EXPANSION_RATIO`・`M_EXPANSION_DEPTH`のソース呼び出しに含めない（3指標は「コードに展開された量」を表し、式の展開はコードにならない。式の評価器が読むトークンはClangのトークン列に出ない）。`M_REFERENCE_COUNT`は従来どおり含める。`#if`でしか使われないマクロはソース呼び出しなし（トークン数0、ネスト0、比率null）となる。
  - トークン数は、パーサーに渡る最終トークンのうち、位置の展開の連鎖（本体の展開と実引数の展開）にその呼び出しを含むものの数とする。`#define F(x) x x`で`F(A)`ならAは2。実引数がClangに展開されない場合（`#x`、`x##y`、使われない仮引数）はAの展開がないので、Aのソース呼び出しにならない。置換リストに書かれた実引数のために同じ書かれた位置が一つの展開の中で複数回展開され、結果が違えば、一致規則で`unknown/translation_unit_dependent`とする。
  - ソース呼び出しの判定: 名前トークンのspellingが解析対象ファイルにあり、どの`#define`の置換リストの中にもないもの。書かれたトークン数は、名前1、括弧2、各実引数の未展開のトークン数、実際に書かれたカンマの数の和（可変引数を省略したときにClangが足す空の実引数にはカンマを数えない）。
  - ネストの親: 呼び出しZの名前が、展開中のfunction-like呼び出しの実引数の範囲にあればその呼び出し（事前展開）、それ以外はZの名前トークンを含む展開（再走査）。深さは各ソース呼び出しから見た子孫の最大の段（`F(G(A))`のFは3）。
- この決定に含めないもの: `M_EXPRESSION_CONTRIBUTION`と`M_STATEMENT_CONTRIBUTION`（どのClangノードを式・文と数えるかを、Eの`STATEMENT_COUNT`と一緒に決める。Issue #64）。

## ADR-030: 文数（`STATEMENT_COUNT`）とマクロの式・文の寄与

### 決定（2026-12-26、Issue #64、ロードマップP1の残り）

- 文の集合（「基本行・関数カウント」の`STATEMENT_COUNT`の一文を明確化する）: Cの文法上の文。数えるのは、宣言文（一つの宣言で1。`int a, b;`も1）、式文、`if`、`switch`、`while`、`do`、`for`、`goto`、`continue`、`break`、`return`、`asm`文。数えないのは、複合文`{ }`そのもの（中の文は数える）、空文`;`、ラベル・`case`・`default`そのもの（後ろの文は数える）、`else`。Clangでは、`Expr`でない`Stmt`のうち`CompoundStmt`・`NullStmt`・`LabelStmt`・`CaseStmt`・`DefaultStmt`・`AttributedStmt`を除いたものと、文の位置（複合文の直下、制御文・ラベルの本体）に置かれた`Expr`（式文）にあたる。
- 値は関数ごとに付け、関数本体の中の文を数える。ファイル等は`lcm report`の和（`unique_source_additive`）で求める。
- E（構成ごと）: その構成の関数の展開後ASTから数える。マクロから来た文も数える。可否は関数のE（ADR-016、ADR-024の一致規則）と同じ。
- S（構成なし）: 展開前のトークンから、全条件アームの記述を数える（Sの原則）。マクロ呼び出しは展開せず、識別子・関数呼び出しとして読む。`CHECK(x);`は式文1、`;`のないマクロ呼び出しの行は文にならない。構造体・共用体・列挙の本体と初期化子の波括弧の中は文ではない。文法をたどれない範囲では`unknown/unproven_source_structure`。
- `M_STATEMENT_CONTRIBUTION`（M/E、マクロ定義ごと、構成ごと）: その構成の関数のEの`STATEMENT_COUNT`に数えた文のうち、最初のトークンのspelling locationがその定義の置換リストの中にあるものの数。
- `M_EXPRESSION_CONTRIBUTION`（M/E、マクロ定義ごと、構成ごと）: その構成の関数本体にある演算子の式のうち、演算子のトークンのspelling locationがその定義の置換リストの中にあるものの数。演算子の式とトークンは次のとおり: 単項演算子（`UnaryOperator`、演算子の位置）、二項・複合代入演算子（`BinaryOperator`、演算子の位置）、条件演算子（`?`の位置）、関数呼び出し（`CallExpr`、閉じ括弧の位置）、添字（`]`の位置）、メンバー参照（`.`・`->`の位置）、明示的なキャスト（`CStyleCastExpr`、開き括弧の位置）、`sizeof`・`_Alignof`（演算子の位置）。暗黙のキャストなどimplicitなノードは数えない。
- 寄与の2つは`M_CONTROL_CONTRIBUTION`（ADR-029）と同じ規則による。関数の同一性ごとに一度数え、関数のEが`available`の翻訳単位から数える。翻訳単位で違えば`unknown/translation_unit_dependent`。可否も同じで、`lcm report`では`unsupported_aggregation`とする（Issue #62まで）。
- 補足（2026-12-26、E17の質問への回答）:
  - `for`の初期化部が宣言（`for (int i = 0; ...)`）なら宣言文1、式（`for (i = 0; ...)`）なら文の位置ではないので0。条件部と増分部の式も文ではない。Sも同じ規則で数える。
  - `sizeof`・`_Alignof`にはGNUの`__alignof__`を含める。ほかの型特性演算子は数えない。`UnaryOperator`には`__extension__`・`__real`・`__imag`も含める。
  - 関数本体に書かれたものはすべて数える（`sizeof`の被演算子、選ばれない`_Generic`の枝など、評価されない部分を含む）。無名の構造体・共用体のメンバーに対してClangが入れる暗黙の`MemberExpr`は、演算子のトークンがないので数えない。
  - カタログの`catalog_status`は指標ごとに一つなので、`STATEMENT_COUNT`はEとSの変更を同じ着地の組で入れ、mainが片方だけを出す状態を作らない。
- 補足（2026-12-26、E17の実装で決めた細部）: Eの`STATEMENT_COUNT`はADR-024の一致の集合に加える（翻訳単位で展開後の本体が違うことを示すので、`MACRO_TRACE_COVERAGE`と同じく、文数だけが違っても関数のEの値すべてを`unknown/translation_unit_dependent`とする）。定義ごとの3つの寄与（制御・文・式）は、それぞれ別に一致を判定する。
- 補足（2026-12-26、S11の実装で決めた細部）: Sは本体の走査（ADR-018）で数え、宣言文・式文・`goto`/`continue`/`break`/`return`/`asm`は終わりの`;`で、`if`/`switch`/`while`/`do`/`for`はキーワードで1と数える（`do`の`while (...);`は数えない）。展開前の字句では型名を知らないので、`for`の初期化部は、型のキーワードで始まるとき、または「名前 名前」「名前 `*` 名前」で始まるときを宣言とする。条件アームによって同じ`;`が文の終わりにも空文にもなるときは、どれかのアームで文の終わりなら1と数える（Sは全アームの記述を数える）。`;`のないマクロ呼び出しの後ろに文が続くときは、合わせて一つの文になる（区別する手がかりがない）。
- この決定に含めないもの: 関数外（大域の初期化子など）の式と文、Halstead等の演算子・被演算子の数（P2）。

## ADR-031: マクロ定義の値の集計（`lcm report`、Issue #62）

### 決定（2026-12-26）

- マクロ定義の値（`entity_kind`が`macro`、ADR-026/029/030）は、定義が書かれたファイルに属し、ADR-021の規則（値はそのentityと同じかより粗い単位のグループにだけ属する）で`file`・`directory`・`repository`のグループに集まる。`function`グループには現れない。
- 集計単位に`macro`を加える（`--group-by macro`）。各行は定義一つ（`function`と同じく、そのentityの値をそのまま出す）。
- 集約分類（メトリクスカタログ §11を改める）:
  - `M_REFERENCE_COUNT`、`M_CONTROL_CONTRIBUTION`、`M_STATEMENT_CONTRIBUTION`、`M_EXPRESSION_CONTRIBUTION`: unique-source additive（sum）のまま。参照は定義ごとに異なる書かれた位置、寄与はspellingで一つの定義にだけ帰属するので、和は重複しない。
  - `M_EXPANSION_TOKENS`と`M_PARAMETER_COUNT`: 新しい分類macro distribution（対象の定義の値からsum/min/max/mean）へ移す。`M_EXPANSION_TOKENS`は実引数の中の呼び出しが外側の定義にも含まれる（ADR-029）ので、和は展開トークンの総数ではなく、定義ごとの値の和である。仮引数の数の和にも総量の意味はない。
  - `M_EXPANSION_DEPTH`（extrema）: グループ内の定義の最大値（max）。G1で扱う分類にextrema（max/min）を加える。
  - `M_SOURCE_EXPANSION_RATIO`と定義ごとの`MACRO_TRACE_COVERAGE`（ratios）: 比率の再計算はG2のまま（ADR-021）。G1で要求されたら従来どおり未対応のエラーとする。
- 関数・ファイルと定義の両方に値がある指標（`M_UNRESOLVED_EXPANSION_COUNT`、`MACRO_TRACE_COVERAGE`）は、`file`・`directory`・`repository`のグループでは従来どおり関数・ファイルの値だけを使い、定義の値は`macro`のグループにだけ出す（同じ点や展開を二重に数えないため）。
- 欠損・対象集合・`evidence`・profileの行の分け方・`--worst-profile`は、ADR-021と同じ規則による。
- これにより、ADR-026/029/030の「`lcm report`では`unsupported_aggregation`（Issue #62まで）」は、この決定の範囲で解除する。

## ADR-032: マクロの品質指標（P2: 再定義・未使用・多重評価・副作用疑い）

### 決定（2026-12-26、ロードマップP2「マクロ再定義、未使用マクロ、副作用・多重評価疑い」）

- `M_MULTIPLE_EVALUATION_COUNT`（M、マクロ定義ごと、構成なし）: function-likeマクロの仮引数（`__VA_ARGS__`を含む）のうち、置換リストの中で2回以上展開される位置に現れるものの数。`#`と`##`の被演算子として現れる位置は展開されないので数えない。object-likeは`not_applicable`。展開前の走査で決まり、`M_PARAMETER_COUNT`と同じく仮引数リストが閉じていなければ`unknown/unproven_source_structure`。
- `M_SIDE_EFFECT_COUNT`（M、マクロ定義ごと、構成ごと）: その定義のソース呼び出し（ADR-029の補足の集合。`#if`の中を除く）の位置のうち、2回以上展開される仮引数に対応する実引数の未展開のトークンに、代入・複合代入・`++`・`--`、または関数呼び出しの形（識別子の直後の`(`。マクロ呼び出しを含む）があるものの数。位置ごとに1回、一致規則・可否は`M_EXPANSION_TOKENS`と同じ。
- `M_REDEFINITION_COUNT`（M、ファイル、構成ごと）: そのファイルに書かれた`#define`のうち、その構成のどれかの翻訳単位で処理された時点で、同じ名前の別の定義が有効で、置換リストが同一でなかったもの（Clangの同一性判定。`-Wmacro-redefined`の対象と同じ）の、異なる位置の数。同一の再定義（Cで許される）は数えない。可否は`PP_ACTIVE_BRANCH_COUNT`と同じ。
- `M_UNUSED_COUNT`（M、ファイル、構成ごと）: そのファイルのマクロ定義のうち、その構成で`M_REFERENCE_COUNT`が`available`で0、かつ`defined`・`#ifdef`・`#ifndef`のどれでも調べられなかったもの（Clangがその定義を指すと示した検査がない）の数。include guardは`#ifndef`で調べられるので未使用にならない。その構成で`not_applicable`の定義は数えない。対象の定義のどれかの`M_REFERENCE_COUNT`が利用不可なら、最初のその理由で利用不可とする。
- 集計（ADR-031）: `M_MULTIPLE_EVALUATION_COUNT`と`M_SIDE_EFFECT_COUNT`はunique-source additive（定義をファイルへsum）。`M_REDEFINITION_COUNT`と`M_UNUSED_COUNT`はdistinct setで、G1では従来どおり未対応のエラーとする。
- 補足（2026-12-26、E19の質問への回答）:
  - include guardの`#ifndef`は、評価の時点で定義がまだないので、検査がその定義を指さない。そこで、Clangがそのファイルのinclude guardと認めた制御マクロ（ADR-002の明確化と同じ判定）の定義は、調べられたものとする。名前だけで後ろの定義へ結び付けることはしない（`#ifndef N`／`#define N 1`の既定値の形は、参照されなければ未使用）。
  - `#elifdef`・`#elifndef`も`#ifdef`・`#ifndef`と同じ種類の検査とする。
  - 関数呼び出しの形は、識別子トークンの直後（空白を挟んでよい）が`(`であるもの。キーワード（`sizeof`など）は識別子ではない。2回以上展開されるかは、その呼び出しでClangが使った定義の置換リストで判定する。
- この決定に含めないもの: マクロ以外のP2指標（認知複雑度、状態変更、ポインタ参照など）、副作用の型による判定（`volatile`アクセス等、P3）。

## ADR-033: 保存済みスナップショットの比較（差分の最初の形、`lcm compare`）

### 決定（2026-12-26、ロードマップP2「スナップショット比較」、FR-026、差分解析仕様 §6）

- `lcm compare --db PATH --base ID --head ID [--metric ID,...]`: 同じDBに保存された二つのスナップショットの値を比べ、差分の行を出す。解析は再実行しない。差分の入力（patch、Git範囲、PR）、影響範囲、fast/verifiedとキャッシュは、この上に後で作る（FR-023/025/027/028）。二つとも完全解析の結果なので、これは`full`の比較部分にあたる。
- 照合（FR-024）: 二つのスナップショットで、値の式のバージョン（`formula_version`）、カタログ・スキーマのバージョンが違えば、`base_snapshot_mismatch`（終了32）とする。`--allow-incompatible`があれば実行し、違いを`incompatible_base`警告として結果に残す。ソースのハッシュや構成の違いは比較の対象そのものなので、エラーにしない。
- 対応付け: entityはIDで対応させる（関数はADR-022/025の同一性、ファイルはルート相対パス、マクロ定義はADR-026のID）。値はmetric・scope・build profile IDが同じもの同士を比べる。対応しないものは`added`（headだけ）・`removed`（baseだけ）とし、値をnullにする。関数の移動や名前の変更は推測しない。同じファイルに同じ名前の`added`と`removed`の関数があれば、両方に`ambiguous: true`と、相手の候補のIDの一覧を付ける（差分解析仕様 §6）。
- 行: 値または可用性が変わったものと、`added`・`removed`だけを出す（変わらない値は出さない）。各行は`metric_id`、`scope`、`entity`、`source`（パス）、`symbol`（関数名・マクロ名。なければnull）、`entity_id`、`build_profile_id`、`base_value`、`head_value`、`delta`（両方が数値のときhead−base。比率は値の差）、`delta_type`（`modified`・`added`・`removed`・`availability_changed`）、`base_formula_version`、`head_formula_version`、`source_range`（headの範囲、`removed`ならbaseの範囲）、`cache_status`（この比較では常に`none`）。どちらかの値が利用不可なら`delta`はnullとし、両側の可用性と理由を付ける。
- 出力: FR-036の封筒。行の順はentityの安定順（パス、entityの種類、ID、metric、profile）で、出力はバイト単位で決定的とする（NFR-004）。行は二つのスナップショットを順に読み合わせて流し出し、全体をメモリに持たない（ADR-015。`lcm report`と同じ考え方）。
- 補足（2026-12-26、C16のレビューによる）:
  - 照合: カタログの版はスナップショットに記録しておらず、指標の定義の変更は値の式の版（`formula_version`）で表すので、比べるのはスナップショットのスキーマ版と、比べるmetricの式の版だけとする。片側にしかないmetricは版の違いではなく`added`・`removed`とする。
  - 位置だけが違うエンティティの対応（ロードマップP2の完了条件「位置だけではなくスコープを比較できる」）: IDで対応しなかった関数・マクロ定義のうち、同じファイルで、関数はIDの署名（トークン列）が、マクロ定義は名前が同じものが、baseとheadにそれぞれちょうど一つずつあれば、同じエンティティとして対応させる。IDの残り（開始位置、条件の経路の位置）は行の挿入・削除で動くだけなので、対応の根拠にしない。値は通常どおり比べ、変わらなければ行を出さない。対応させた行は`entity_id`・`source_range`をheadのものとし、`moved: true`とbaseの`base_entity_id`・`base_source_range`を付ける。一意でなければ従来どおり`added`・`removed`と`ambiguous`・`candidates`とする。名前・署名が変わったものの対応（改名の推測）はしない。
  - マクロ定義のIDは位置だけなので（ADR-026）、行の挿入で別の定義が同じIDに載ることがある。そこでマクロ定義は、IDと名前の両方が同じときだけIDで対応させ、IDが同じで名前が違えば別のエンティティとして上の位置だけの対応にかける（C17）。関数のIDは署名を含むので、IDだけで対応させる。`ambiguous`の`candidates`には、位置だけの対応で対応済みのものを含めない。
  - 関数の対応の順（2026-12-26、E23。関数のIDに本体の波括弧の位置が入り、本体の行数が変わるだけでIDが変わるため）: (1) IDが同じもの。(2) 残りのうち、IDから`{`と`}`の位置を除いた部分（パス、頭の開始位置、署名、条件の経路）が同じで、baseとheadにそれぞれちょうど一つずつあるもの。(3) 残りのうち、同じファイルで署名が同じものが、それぞれちょうど一つずつあるもの。どれにも当たらなければ`added`・`removed`とする。`lcm gate --base`も同じ対応を使う。
  - 署名のない`effective_only`の関数（IDが波括弧の位置だけ、ADR-022）は、IDだけで対応させ、(2)・(3)にかけない（E23。従来はIDの署名の位置にあるパスを署名として読み、別の生成関数を同じものと対応させていた）。
  - IDが違うまま対応させた行（(2)と(3)、マクロ定義の名前での対応）は、`base_entity_id`と`base_source_range`を持つ。`moved: true`は、そのうち開始位置（関数は頭の開始位置、マクロ定義は名前の位置）がbaseとheadで違うものだけに付ける。本体を編集しただけの関数を「移動した」とは言わないためで、上のC16の補足の`moved`の付け方をこれで改める。
- この決定に含めないもの: 差分の集計（ファイル・ディレクトリ等への集約）、品質ゲート、SARIF/CSV（M3の別の決定）、別DB同士の比較。

## ADR-034: C23の`#elifdef`・`#elifndef`（展開前の走査、Issue #69）

### 決定（2026-12-26）

- 展開前の走査（S/P）は、`#elifdef X`を`#elif defined(X)`、`#elifndef X`を`#elif !defined(X)`と同じ条件アームとして読む。`unsupported_pp_conditional`にはしない。Clang 18（Eの側）はC23のディレクティブとして処理しており、ADR-032の補足もこれらを`#ifdef`・`#ifndef`と同じ種類の検査としている。
- 指標への当てはめ: `PP_ELIF_COUNT`に1件ずつ数える。`P_COMPLEXITY`（LCM-PC-v1）では`#elif`として1点、式の`&&`/`||`はないので0（`#ifdef`/`#ifndef`と同じ）。`PP_BRANCH_COUNT`（グループの開始ディレクティブ）には数えない。`PP_DEPENDENCY_COUNT`ではXを`#ifdef`/`#ifndef`の対象名と同じく数える。`PP_DEPTH`、条件アーム（ADR-025・ADR-027）、`PP_ACTIVE_BRANCH_COUNT`のアームは`#elif`と同じ。
- 名前のない`#elifdef`・`#elifndef`、名前の後に余分なトークンがあるものは、`#ifdef`・`#ifndef`の同じ誤りと同じ扱いとする。
- この決定に含めないもの: C23のほかのディレクティブ（`#embed`、`#warning`の扱いの変更など）。

## ADR-035: includeの依存グラフとinclude指標（P2、FR-015、`dependencies`）

### 決定（2026-12-26、ロードマップP2「include依存、循環include」、完了条件「依存グラフを保存できる」の最初の部分）

- 辺の観測（Eの側、構成ごと）: 解析対象ファイル（ADR-024）に書かれた`#include`・`#include_next`のディレクティブのうち、その構成のどれかの翻訳単位でClangが処理したもの（選ばれなかったアームの中は処理されない）を、ClangのInclusionDirectiveの通知で記録する。記録は（書かれたファイル、ディレクティブの`#`の物理位置、Clangが解決したファイル）とする。include guard等でファイルに入らなかった場合も、ディレクティブは処理されているので記録する。同じ位置のディレクティブは翻訳単位をまたいで1つとし、解決先が翻訳単位で違えば両方の辺を持つ。
- ノード: ルートの中のファイルはルート相対パス（解析対象でも`exclude`したものでも）。ルートの外のファイルは、ディレクティブに書かれた名前を区切りごと（`<stdio.h>`、`"port.h"`）IDにした外部ノードとし、絶対パスは保存も出力もしない（ホストに依存しない決定的な出力、NFR-004）。外部ノードは葉として扱い、その中のincludeはたどらない（解析対象でないので記録もない）。同じ名前の別のファイルは一つの外部ノードになる。
- 値（I、ファイル、構成ごと。解析対象ファイルだけに付ける）:
  - `INCLUDE_COUNT`: そのファイルの、記録したディレクティブの異なる位置の数。
  - `INCLUDE_FAN_OUT`: そのファイルから直接の辺がある異なるノード（外部ノードを含む）の数。
  - `RECURSIVE_INCLUDE_COUNT`: そのファイルから辺をたどって到達する、自分以外の異なるノードの数（解析対象ファイルの先だけたどる）。
  - `INCLUDE_FAN_IN`: そのファイルへ直接の辺を持つ、異なる解析対象ファイルの数。
  - `CIRCULAR_INCLUDE_COUNT`: そのファイルが、その構成のグラフで、2つ以上の解析対象ファイルからなる強連結成分に属するか、自分への辺を持てば1、そうでなければ0。翻訳単位ごとの辺を合わせた構成のグラフで判定するので、一つの翻訳単位では閉じない循環も数える（ファイル間の依存の構造を表すため）。
  - カタログの定義文はこの決定に合わせて直す（`INCLUDE_FAN_OUT`は直接、`RECURSIVE_INCLUDE_COUNT`は推移的）。
- 可否: `PP_ACTIVE_BRANCH_COUNT`と同じ（その構成でファイルを読んだ翻訳単位がなければ`missing_build_profile`、読んだ翻訳単位のどれかが失敗していれば翻訳単位の順で最初の理由）。グラフを使う値（`RECURSIVE_INCLUDE_COUNT`・`INCLUDE_FAN_IN`・`CIRCULAR_INCLUDE_COUNT`）は、構成の中の翻訳単位がどれか失敗していれば、グラフが欠けるのでその理由で利用不可とする。
- 保存: グラフそのものを保存する。スナップショットのJSONでは各ファイルに`includes`（構成ID、ディレクティブの位置、解決先のノードIDと種類`file`/`external`の列。構成ID・位置・解決先の順）を置き、SQLiteには同じ内容の表`include_directive`を加える（スキーマの版を上げる。ADR-017）。値はこの記録から計算する。
- 集計（ADR-021、カタログ§11のgraph-derived）: ファイルの値の和は禁止。グループのグラフを組み直す集計は別の決定とし、それまで`lcm report`では`unsupported_aggregation`とする。
- この決定に含めないもの: シンボル依存・結合系（`EXTERNAL_SYMBOL_COUNT`、`*_COUPLING`）、モジュール循環（`CIRCULAR_DEPENDENCY_COUNT`）、展開前（S）のinclude数、差分解析でのinclude逆参照（FR-024以降）、`#embed`・`__has_include`（ファイルを読み込むディレクティブではない、または辺を作らない）。

## ADR-036: 品質ゲートの最初の形（`lcm gate`、閾値・除外・SARIF）

### 決定（2026-12-26、M3「閾値・除外・品質プロファイル」「ゲート終了コード」「SARIF」、M3完了条件の「閾値超過時にCIが失敗」「誤検出除外に根拠と期限を保持」「SARIF診断が元ソースへ戻せる」）

- `lcm gate --db PATH --config PATH [--snapshot ID] [--base ID] [--allow-incompatible] [--format json|sarif]`: 保存済みのスナップショット（既定はDBの最後のもの）の値を、設定ファイルの規則で検査する。解析は再実行しない（`lcm report`・`lcm compare`と同じく、解析とゲートを分ける）。
- 設定（ADR-023に、ゲートを作るこの決定でキーを加える。未知のキー・型違いは従来どおり`invalid_config`。`lcm analyze`はこれらのキーを受け付けて使わない）:

```toml
[[gate.rules]]
metric = "S_COMPLEXITY"     # カタログのimplementedで数値のmetric
entity = "function"         # function / file / macro。そのmetricが値を持つentityでなければinvalid_config
max = 15                    # 値 > max が違反
profile = "host"            # 省略可。省略すれば全構成（構成のない値を含む）

[[gate.exceptions]]
path = "src/legacy/parser.c"   # ルート相対の完全一致
symbol = "parse_line"          # 関数名・マクロ名。fileのentityの規則には書かない
metric = "S_COMPLEXITY"
reason = "移植元の構造を保つ。#123で分割予定"   # 必須、空不可
expires = "2027-03-31"         # 必須。この日（UTC）を過ぎたら適用しない
```

- 違反: 規則のmetric・entity・構成に当たる値のうち、`available`で`max`を超えるもの。利用不可の値は違反にせず、規則ごとの`unchecked`の件数として出す（完全性は`--require-complete`の役目で、ここでは推測しない）。
- 除外: 違反の（パス、symbol、metric）が除外に一致すれば、その違反は除外済みとして結果に残し、失敗の数に入れない。位置ではなく名前で一致させる（行がずれても除外が外れないため）。期限切れの除外は適用せず警告`gate_exception_expired`、どの違反にも当たらなかった除外は警告`gate_exception_unused`を出す。判定に使った日付を`result.evaluated_on`に出す。
- 新しい違反だけで落とす（`--base ID`、既存のレガシーコードに導入するため）: baseのスナップショットの値とADR-033の対応（IDと、補足の位置だけが違うエンティティの対応）で突き合わせ、各違反を`new`（baseに対応する値がないか、baseでは違反でない）、`worsened`（baseでも違反で、値が増えた）、`existing`（baseでも違反で、値が増えていない）に分ける。`--base`のときは`new`と`worsened`だけを失敗に数える。版の照合はADR-033と同じ（終了32、`--allow-incompatible`）。
- 終了: 失敗に数える違反が1件以上なら30、なければ0。設定やオプションの誤りは10、DBの失敗は40（FR-036）。
- JSON（既定）: FR-036の封筒。`result`は`snapshot_id`、`base_snapshot_id`、`evaluated_on`、規則ごとの集計（規則、`checked`・`unchecked`・`violations`・`failing`の件数）、違反の行（`metric_id`、`entity`、`source`、`symbol`、`entity_id`、`build_profile_id`、`value`、`max`、`base_value`、`status`（`new`・`worsened`・`existing`。`--base`がなければnull）、`exception`（適用した除外の`reason`と`expires`。なければnull）、`source_range`）。行の順は`lcm compare`と同じ安定順で、出力はバイト単位で決定的とする。ファイルごとに読んで書き出し、全体をメモリに持たない（ADR-015）。
- SARIF（`--format sarif`）: SARIF 2.1.0の1つの`run`。`tool.driver.name`は`lcm`、規則ごとに`reportingDescriptor`（`id`は`METRIC/entity`、例`S_COMPLEXITY/function`）。違反ごとに`result`を出し、`locations`は`uriBaseId: "SRCROOT"`とルート相対のパス、`region`はそのentityの`source_range`（展開前の元ソースの位置。ADR-022の関数範囲、マクロ定義の位置。ファイルのentityは`region`なし）とする。`message.text`はmetric・値・`max`・構成。`--base`のときは`baselineState`を`new`→`new`、`worsened`→`updated`、`existing`→`unchanged`とする。除外した違反は`suppressions`（`kind: "external"`、`justification`に`reason`）を付けて出す。失敗に数える違反の`level`は`error`、それ以外は`note`。エラー（終了10・32・40）は`--format`にかかわらずFR-036のエラー封筒とする。
- 補足（2026-12-26、C18の質問への回答）: metricが値を持つentityの種類はカタログが持つ。`catalog.json`の`implemented`の各metricに`entity_kinds`（`file`・`function`・`macro`の配列、この順）を加え、`lcm catalog`とカタログのスキーマ、`docs/metric-catalog.md`の表の列（`planned`は`—`）にも出す。値は各metricを決めたADRから決め、解析の出力から写さない。fixtureの解析結果がカタログの宣言した（metric、entity）の組だけを出し、宣言した組がどれかのfixtureに現れることを契約テストで確かめる。`lcm gate`の規則の検証はこの`entity_kinds`を読む。
- 補足（2026-12-26、C18のレビューによる）:
  - 規則は1つ以上必要で、同じ（metric、entity）を検査する規則が重なれば（構成を省いた規則は全構成を覆う）`invalid_config`。同じ（path、symbol、metric）の除外の重複も`invalid_config`。`symbol`のない除外はfileのentityの違反だけに当たる。名前がnullの関数（ADR-025のR3）にはどの除外も当たらない（Issue #71で決めるまで）。
  - 違反の行には`scope`も出す（同じmetricがSとEで同じentityに付くため）。`unchecked`は`not_available`と`unknown`の値で、`not_applicable`は数えない。
  - SARIFの`region`は行だけ（`startLine`・`endLine`）とし、列は出さない。値の位置の列はADR-004のバイト位置で、SARIFの列の種類（UTF-16またはコードポイント）に正しく変換するにはソースが要る。ASCIIでない行（日本語のコメントなど）で位置がずれた列を出さないため。
  - 公式のSARIFスキーマはリポジトリに入れない（OASISのファイルに再配布の許諾の記述がない）。SARIFの形は必須の構造を確かめるテストで守り、公式スキーマでの検証はリポジトリの外で行う。
  - `entity_kinds`の値の根拠: ADR-026・ADR-031の「関数・ファイルのビュー」という書き方は不正確で、`MACRO_TRACE_COVERAGE`は関数とマクロ定義、`M_UNRESOLVED_EXPANSION_COUNT`はファイルとマクロ定義に値を持つ（ADR-002・ADR-026の定義どおり）。
- 補足（2026-12-27、Issue #71の決定）: 名前がnullの関数（ADR-025のR3。アームごとに頭部が違う名前を付ける）は、アームの名前のどれかで除外できるようにする。関数レコードに`arm_names`（そのアームの頭部が付ける異なる名前を、読む順に並べた配列。`name`がnullのときだけ2つ以上の名前を持ち、`name`があるときはnull）を加え、スナップショットのJSONとSQLiteに保存する（スキーマの版を上げる）。除外の`symbol`は、関数の`name`に一致するか、`name`がnullで`arm_names`のどれかに一致すれば当たる。SとEのどちらの値の違反にも同じ規則を使う（構成ごとのClangの名前では選ばない。Sの値には構成がないため）。違反の行の`symbol`はnullのままとし、`arm_names`も出す。SARIFのメッセージには、アームの名前を`/`でつないで示す。
- この決定に含めないもの: 品質プロファイル（FR-018の計数プロファイル・必須構成・未解決件数の許容値）、`min`や比率の下限、ディレクトリ・モジュールの集計値への閾値、差分入力（patch・PR）による範囲の限定（FR-023以降）、CSV・HTML出力、GitHub/GitLabの連携例。

## ADR-037: 配布はワンバイナリだけとする（リンク方式、SBOM、Windowsのランタイム）

### 決定（2026-12-26、プロダクトオーナー。ライセンス監査の草案 `docs/license-audit.md` §6-1・§6-3・§6-5への回答）

- 配布物は、ホストごとに`lcm`の実行ファイル1つとする（ワンバイナリ）。実行に要るのはOSに入っているものだけ（macOS: libSystem・libc++、Linux: glibc、Windows: OS同梱のDLL）。動的リンクの配布物は作らない。動的リンクを望む利用者はソースからビルドする（開発時の構成と同じ）。
- LLVM/Clangは静的にリンクする（監査§6-1のA）。`libLLVM`を使わないので、libxml2・LGPLの`libiconv`は配布物に入らない。zlib・zstdなど解析に使わないLLVMの任意の依存は外す。LLVMのソースは改変しない（ビルドの設定だけを変える）。
- エンジンは`lcm`に静的にリンクする（ADR-012の共有ライブラリ`lcm_engine`を改める）。開発時もリリースも同じ形とし、違いはLLVMの入手元とそのリンク（開発機はHomebrew・CIのテストはconda-forgeのまま、リリースは静的なLLVM）だけにする。実行ファイルから共有ライブラリを探す仕組み（rpath）はなくなる。
- Clangの組み込みヘッダー（`lib/clang/18/include`）は実行ファイルに埋め込み、Clangには仮想ファイルシステムで見せる。開発時も同じ（ビルド時の絶対パス`LCM_CLANG_RESOURCE_DIR`はなくなる。Issue #68）。
- C++のランタイム: Linuxは`libstdc++`・`libgcc`を静的にリンクする（GCCランタイム例外の対象）。glibcは動的のままとし、対応する最も古いglibcは実装で決めて記録する。macOSは`libc++`をOSのものを使う。Windowsは静的CRT（`/MT`、Rustは`crt-static`）とし、利用者に再頒布可能パッケージを求めない（監査§6-5の(iii)）。
- 静的なLLVMの入手: まずconda-forgeの`llvmdev`/`clangdev`の静的ライブラリで足りるかをホストごとに確かめ、足りないホスト（少なくとも静的CRTが要るWindows）だけ、CIで無改変のLLVM 18.1.8をビルドしてキャッシュする。ADR-012の「入手はconda-forge」は、リリースのビルドについてこの範囲で改める。
- SBOM: SPDX 2.3（JSON）を配布物ごとに1つ（監査§6-3）。載せるのは配布物に実際に入るものだけで、ビルド時だけのクレート（proc-macro・build script）、テストの依存、CMake・Ninja・コンパイラ等の開発ツールは載せない。`THIRD_PARTY_LICENSES`も同じ範囲とする。
- 監査の残り（§6-4の二重ライセンスの選択の記録、§6-6の更新の運用）と、リリース・タグの作成は、引き続きプロダクトオーナーの承認による。
- 補足（2026-12-26、E22の実装による。glibcはプロダクトオーナーの決定）:
  - Linuxの`libgcc_s.so.1`は動的のままとする。Rustの標準ライブラリがlinux-gnuでパニックの巻き戻しのために動的にリンクし、外すにはglibcごと静的にするしかないため。glibcのあるシステムには必ずある。`libstdc++`は静的にリンクする。
  - 対応する最も古いglibcは2.28とする（RHEL 8以降、Ubuntu 20.04以降、Debian 10以降）。Linuxのリリースは、glibc 2.28の環境（コンテナ）でLLVMと`lcm`をビルドし、依存の確認でglibcのシンボル版の最大が2.28以下であることを確かめる。
  - macOSの最低版は11.0とする（arm64・x86_64とも）。LLVMと`lcm`のビルドの両方に`MACOSX_DEPLOYMENT_TARGET=11.0`を与え、記録される最低版と実際にビルドした最低版を一致させる。
  - 静的なLLVMの入手: conda-forgeの`llvmdev`/`clangdev`は、4ホストとも条件を満たさない（linux/osxは`libLLVM`の共有ライブラリが前提で、4ホストともzlib・zstd・libxml2が必須。Windowsは`/MD`）。そのため、4ホストともCIで無改変のLLVM 18.1.8をビルドしてキャッシュする（`tests/ci/build-release-llvm.sh`）。開発とCIのテストは従来どおりconda-forge・Homebrewを使い、そのLLVMが共有の`libLLVM`のときだけ、その場所へのrpathが開発のビルドに付く（リリースにはない）。

## ADR-038: CSV出力（`lcm report`・`lcm compare`・`lcm gate`の`--format csv`）

### 決定（2026-12-26、M3「CSV/SARIF/HTML」、FR-008、FR-032）

- CSVを出すのは、行の表を結果に持つ三つのコマンド: `lcm report`・`lcm compare`は`--format json|csv`、`lcm gate`は`--format json|sarif|csv`（既定はどれもjson）。`lcm analyze`はCSVを出さない（スナップショットは入れ子の文書で、関数・ファイル・マクロ定義ごとの値の表は`lcm report --group-by function|file|macro`で出せるため）。
- 1行はJSONの行1つに対応する（reportはグループ・metric・scope・構成ごとの行、compareは差分の行、gateは違反の行）。行の順・値・決定性（バイト単位で同じ出力）・逐次の書き出し（全体をメモリに持たない、ADR-015）はJSONと同じ。gateのCSVは違反の行だけで、規則ごとの集計（`checked`・`unchecked`など）はJSON・SARIFで見る。
- 形式: RFC 4180。区切りはカンマ、改行はCRLF、文字コードはUTF-8でBOMなし。カンマ・二重引用符・CR・LFを含むフィールドだけを二重引用符で囲み、中の二重引用符は二つ重ねる。先頭に見出しの行を1行置く。
- 列: コマンドとオプションで決まり、データでは変わらない（行がなくても見出しの行は出す）。一部の行にしかないキー（compareの`moved`・`base_entity_id`・`base_source_range`・`ambiguous`・`candidates`など）も常に列を持ち、ない行では空にする。入れ子のオブジェクトは`_`で名前をつないだ列に展開する（例: `source_range`は`source_range_start_line`・`source_range_start_column`・`source_range_end_line`・`source_range_end_column`、reportの`group`・`evidence`・`stats`も同じ）。reportの`stats`は要求した統計の列だけを出す。`worst_profile`（`--worst-profile`のときだけ）は統計ごとに`worst_profile_<stat>_value`・`worst_profile_<stat>_build_profile_id`の列とする。値が数の並びでない配列（compareの`candidates`）は、その配列のJSONテキストを1つのフィールドにする。列の名前と順は、各コマンドのJSONスキーマのキーから上の規則で決め、`docs/agent-integration.md`に一覧で書く。
- 値: nullは空のフィールド。数はJSONの出力と同じ文字列（整数は整数、比率はJSONと同じ数の表記）、真偽値は`true`・`false`。利用不可の値は空にし、`availability`・`unavailable_reason`の列で状態と理由を示す（0に置き換えない、基本設計 §6）。
- 封筒と診断: CSVには封筒がない。`status`（complete・partial）は各行の`availability`と終了コードで判断する。警告（`diagnostics`、`incompatible_base`など）はstderrに人間向けに出し（機械処理の対象にしない、§2.1）、CSVには入れない。終了コードはJSONと同じ。エラー（終了10・32・40）は`--format`にかかわらずstdoutにFR-036のエラー封筒を出す（SARIFと同じ）。
- 補足（2026-12-26、C19の質問への回答）:
  - 列の順は行のJSONのキーの順（名前順）とし、入れ子のオブジェクトはその位置で展開する。位置（`source_range`・`base_source_range`）だけは`start_line`・`start_column`・`end_line`・`end_column`の順とする。
  - reportの`stats_entity_count`（集計した値の件数）はどの行にもあるので常に列を出す。統計の列は名前順で、要求していない統計やその指標の集約分類が持たない統計は空とする。
  - `worst_profile`は統計ごとに`value`・`build_profile_id`・`availability`・`unavailable_reason`の4列とする（利用不可の理由を落とさないため）。`metric_id`・`stat`は行の`metric_id`と列名に既にあるので出さない。
  - gateの`exception`は`exception_reason`・`exception_expires`に展開する。
- この決定に含めないもの: `lcm analyze`のCSV、HTML出力、BOM・区切り文字・改行の選択オプション、表計算ソフトの式として読まれる先頭文字（`=`・`+`・`-`・`@`）の書き換え（負の差分の`-`を壊すため。CSVはデータであり、表計算ソフトの安全化はしない）、gateの規則ごとの集計のCSV。

## ADR-039: 認知複雑度（`COGNITIVE_COMPLEXITY`、`LCM-COG-v1`のSとE）

### 決定（2026-12-26、ロードマップP2「認知複雑度」、FR-002、`LCM-COG-v1`）

- `COGNITIVE_COMPLEXITY`は関数のentityだけに値を持ち、scopeはS（展開前の字句、全アーム）とE（構成ごと、展開後のAST）。集約分類はfunction distribution。式の版は`LCM-COG-v1`。D（E−S）は作らない。
- 点（`LCM-COG-v1`をCの構造に当てはめる）:
  - `if`、`for`、`while`、`do`、`switch`: それぞれ`1 + 深さ`。深さは、その構造を囲む制御構造の本体（`if`・`else`・`for`・`while`・`do`・`switch`の本体）の数で、関数本体の直下の構造は0。
  - `else if`: `if`の部分に`1 + 深さ`。深さは連鎖の最初の`if`と同じで（`NESTING_DEPTH`の「else ifは同じ深さ」と同じ）、`else`の部分には点を付けない。連鎖の中の本体の中は、最初の`if`の本体と同じ深さとする。
  - `else`（`else if`でないもの）: 1（深さを加えない）。
  - 論理演算子: 一つの完全な式（制御構造の見出しの条件、`for`の見出しの各節、式文、`return`の式、初期化子など、`;`や見出しの`)`で終わる式）ごとに、`&&`・`||`をソースの順に並べ、最初の演算子に1、直前の演算子と種類が変わるたびに1を加える。括弧と`!`は列を切らない（`a && (b || c)`は2、`a && b && c`は1）。
  - 点にしないもの: `case`・`default`、`?:`、`goto`・`break`・`continue`・`return`、ラベル、関数呼び出し、再帰。`goto`等の別カウンター（`LCM-COG-v1`）はこの決定では作らない。
- S: 展開前の走査（ADR-018）の結果から数える。各アームを一度ずつ数え（ADR-001）、深さは走査の制御構造の入れ子による。`NAME(args) { … }`のブロックは点にならず深さも増やさない（ADR-018補足）。構造の深さがアームの組合せで違うとき（見出しだけが`#if`の中にある`if`の本体など）は、その構造を読む、残った組合せの中で最大の深さで数える（`NESTING_DEPTH`と同じ規則。ADR-018補足。2026-12-26、S15の質問への回答）。同じ`else`が、残った組合せによって`else if`の一部にも単なる`else`にもなるとき（`else`の直後の`if (…)`だけが`#if`の中にある形）は、単なる`else`と読む組合せがあるので1点とする。その`if`の点は別に数えるので、Sはどの構成のEよりも大きくなり得る（全アームを数えるSの性質）。論理演算子の列の「直前の演算子」がアームの組合せで変わり、同じ演算子の点が組合せによって違えば、その関数のSは`unknown/unproven_source_structure`とする（推定しない）。`S_COMPLEXITY`が利用不可の関数は、同じ可用性と理由とする。演算子の点が組合せで食い違ってSを`unknown`にした関数で`S_COMPLEXITY`が利用可能なものには、警告の診断`source_cognitive_varying_points`（関数の位置つき）を出す（2026-12-27、S15）。
- E: 構成ごとに、展開後のASTの関数本体から数える（`IfStmt`の`else`が`IfStmt`なら`else if`。論理演算子の列は`BinaryOperator`の`&&`・`||`を式の木の中順でたどった順で、`ParenExpr`と`!`は列を切らない）。マクロの本体から来た構造も数える（展開後の値）。`E_COMPLEXITY`が利用不可の関数は、同じ可用性と理由とする。ヘッダーの関数の翻訳単位間の扱いはADR-024による。
- マクロも`#if`もない関数では、SとEの値は同じでなければならない（契約テストで確かめる。`STATEMENT_COUNT`と同じ）。
- 規範例（手導出、マクロなし、S=E）:

```c
int f(int a, int b) {
  if (a && b || a) {   /* if 1+0、&&と||で2 → 3 */
    for (;;) {         /* 1+1 = 2 */
      if (b) break;    /* 1+2 = 3 */
    }
  } else if (b) {      /* else if 1+0 = 1 */
    return 1;
  } else {             /* else 1 */
    while (a) a--;     /* 1+1 = 2 */
  }
  return a ? 1 : 0;    /* ?: 0 */
}                      /* 合計 12 */
```

- この決定に含めないもの: `goto`等の別カウンター、Dの認知複雑度、ファイル・マクロ定義のentityの値、外部製品の値との互換。

## ADR-040: 集計G2（モジュール、median・p90・p95、比率の再計算）

### 決定（2026-12-26、M3「profile別・module別グルーピング」「関数・ファイル・ディレクトリ・リポジトリ集計」、集計仕様 §3・§4.2・§4.3・§8、ADR-021のG2の残り）

- モジュール: `lcm report --group-by module`は、`--config PATH`で指定した設定ファイル（`--group-by module`では必須。既定の場所を探さない）の`[[modules]]`でファイルをモジュールに分ける。キーは`id`（必須、空でない文字列、重複は`invalid_config`）と`paths`（必須、1つ以上、ルート相対のPOSIX形式のglob。書き方はADR-023の補足と同じ`*`・`?`・`**`だけ）。1つのファイルが2つ以上のモジュールに当たれば`invalid_config`（重複を許す設定は作らない）。どのモジュールにも当たらないファイルの値はどのモジュールのグループにも入れず、その件数を警告`module_unassigned_files`（件数と最初のパス）で出す。モジュールはディレクトリから推測しない（集計仕様 §3）。`lcm analyze`と`lcm gate`は`[[modules]]`を受け付けて使わない（ADR-023の未知キーの規則に、このキーを加える）。モジュールのグループの値の規則（どのentityの値が入るか、欠損、`evidence`、構成の行の分け方、`--worst-profile`）は`directory`と同じ（ADR-021・ADR-031）。
- 分布の統計に`median`・`p90`・`p95`を加える（function distributionとmacro distributionの指標、`--stats`で指定）。値は対象集合の値を昇順に並べたときの最近順位（nearest-rank）とする: `pN`は順位`ceil(N/100 × n)`の値、`median`は`p50`と同じ（順位`ceil(n/2)`）。どれも実在する値の一つで、補間しない。欠損と空集合の規則はADR-021と同じ（空集合ならnull）。
- 比率（集約分類ratios）: グループの値は`sum(分子) / sum(分母)`とし、子の比率の平均を使わない（集計仕様 §4.3）。分子・分母はスナップショットに保存したもの（ADR-017の`metric_value`の`numerator`・`denominator`）を使う。統計の名前は`ratio`で、ほかの統計は受け付けない（`--stats`の指定にかかわらず`ratio`だけを出す。additiveが常に`sum`なのと同じ）。`evidence`には、対象集合の分子の和`numerator_sum`と分母の和`denominator_sum`を加える。分母の和が0ならnull（`not_applicable`）。値に分子・分母が保存されていない比率の指標は、`unsupported_aggregation`のまま（推測で再計算しない）。
- これにより、ADR-021とADR-031の「比率の再計算、median/p90/p95はG2で未対応のエラー」と「`module`はG2」は、この決定の範囲で解除する。CSV（ADR-038）の列は同じ規則で増える（`stats_median`・`stats_p90`・`stats_p95`・`stats_ratio`、`evidence_numerator_sum`・`evidence_denominator_sum`）。
- この決定に含めないもの: `count_above_threshold`・`top_n`（ゲートと`--group-by function`の並べ替えで足りる）、重複を許すモジュール設定、モジュールのモジュール（入れ子）、ヘッダーの`translation_unit`ビュー（Issue #60）、モジュールの依存グラフ・循環（ADR-035の次）。

## ADR-041: `NESTING_DEPTH`と`FUNCTION_COUNT`のE（Issue #75）

### 決定（2026-12-26）

- 背景: カタログは両方を`S/E`としていたが、Eの値を出す所がなかった（Issue #75）。C21（Issue #73）で実装済みの指標のスコープを値のスコープに合わせ、両方を一度`S`だけにした。この決定でEを作り、スコープを`S/E`、`build_profile_required`を`true`に戻す（C21の契約テスト「宣言したスコープ = 値のあるスコープ」が守らせる）。
- `NESTING_DEPTH`のE: 関数ごと・ビルド構成ごとに、その構成でコンパイルした定義の展開後のAST（E_COMPLEXITYと同じ木）から、カタログの規則（if/switch/while/do/forの本体の最大入れ子数、関数本体直下の制御構造が1、`else if`は同じ深さ、なければ0）で数える。マクロの展開から来た制御構造も、書かれた制御構造と同じく深さに入る（Eは展開後の事実）。そのため`NAME(args) { … }`のようにマクロがループを隠す所では、EはSより大きくなり得る（ADR-018補足）。文式`({ … })`の中の制御構造は、文式を含む文の深さより1つ深いとする（ADR-019の補足、Issue #76）。可用性と理由は、同じ関数・構成の`E_COMPLEXITY`と同じとする。ヘッダーの関数は、ほかのEの関数値と同じく翻訳単位をまたいでまとめる（ADR-024）。式の版はSと同じ定義なのでSと同じものを使う。`D_`の指標は作らない（カタログにない）。
- `FUNCTION_COUNT`のE: ファイルごと・ビルド構成ごとに、その構成でEの値を持つそのファイルの関数レコード（source関数と`effective_only`関数）の数とする。その構成で無効なアームの中の定義は数えない。スナップショットの関数レコードから決まる数なので、`lcm report`で関数の行を数えた数と一致する。そのファイルのその構成の解析が完全でなければ（`analysis_status`が`complete`でない）、値は数えず、そのファイルの関数のEと同じ可用性と理由とする（足りないヘッダーが定義を隠すことがあるので、見えた分だけの数を出さない）。値はその構成のファイルの記録（ADR-016の`file_profile`）があるファイルだけに出し、記録があって関数がなければ0とする。記録のない構成には値を出さない。
- 補足（2026-12-26、E24の質問から）: 「その構成でEの値を持つ」は、その構成でコンパイルされたことが分かる関数とする。`E_COMPLEXITY`が`available`か`unknown/unresolved_effective_structure`（コンパイルされ対応もついたが値が正確でない）の関数を数え、`not_applicable`と`not_available/missing_build_profile`の関数は数えない。`unknown/unmatched_function`（コンパイルされたか分からない）か`unknown/translation_unit_dependent`（翻訳単位によって有効・無効が違い得る）の関数が1つでもあれば数は決まらないので、`FUNCTION_COUNT`のEは`unknown`とし、理由はファイルの関数の順で最初のその関数の理由とする。`lcm report`との一致は、値が利用可能なとき、その構成で`not_applicable`でない関数の行の数と比べる。
- この決定に含めないもの: 翻訳単位ごとのヘッダーの見方（Issue #60）、Eの`FUNCTION_COUNT`のモジュール等への新しい集計規則（既存のunique-source additiveのまま、構成ごとに分ける）。

## ADR-042: ライセンス監査の承認と、最初の配布（技術プレビュー）

### 決定（2026-12-27、プロダクトオーナー。ライセンス監査`docs/license-audit.md`の残り§6-4・§6-6と、リリースの承認）

- 監査§6-4: `MIT OR Apache-2.0`のクレートはMITを選ぶ。zstdは`BSD-3-Clause`、memchrは`MIT`を選ぶ。この選択を`THIRD_PARTY_LICENSES`に書く。
- 監査§6-6: 依存を足す・更新する変更では、`scripts/license-audit.py`の出力で監査の§3.1を更新し、C++側の表の版を確かめる。`THIRD_PARTY_LICENSES`とSBOMは同じ入力から生成するので、生成物の差分で依存の変化が見える。
- これで監査の§6はすべて決まり、ADR-005・ADR-013の「監査の承認までバイナリを配布しない」は、この決定の範囲で解除する。
- 配布の形（ADR-037のとおり）: ホストごとに`lcm`の実行ファイル1つ（Linux x86_64、Windows x86_64、macOS x86_64・arm64）と、`LICENSE`、`THIRD_PARTY_LICENSES`、SPDX 2.3のSBOM（配布物ごとに1つ）、SHA-256の一覧。置き場所は`tya5/legacy-c-metrics`のGitHub Releases。
- リリースはタグ`vX.Y.Z`をきっかけにCIで作る。CIのリリースのビルド（E22）と同じ手順で4ホストを作り、依存の検査（`tests/ci/check-release-dependencies.sh`）に通ったものだけを、生成した`THIRD_PARTY_LICENSES`・SBOM・SHA-256の一覧と一緒にReleaseへ置く。手元でビルドしたものは置かない。
- 最初の版は`v0.1.0`（技術プレビュー、製品化マイルストーン§11）とし、スキーマ・式・CLIは互換性を約束しない。リリースノートに、対応ホスト、既知の制限（実装済みの指標、未着手の差分入力など）、署名していないこと（macOSでは初回に利用者の許可が要る）を書く。
- タグを作る前に、置く物の一覧をプロダクトオーナーに示して確認する。コード署名・公証（有償の証明書が要る）はしない（ADR-096）。

## ADR-043: 継続制御数と、制御を呼び出し元の外へ移すマクロ（`CONTINUATION_COUNT`、`M_CONTINUATION_CONTRIBUTION`）

### 決定（2026-12-27。マクロの利用の助言の試行で、本体に`return`・`goto`・`break`を持つマクロが「注意」の主な形だったことから。利用者と合意した「構造で候補を絞り、名前と意図はAIが個別に判断する」の、構造の側の指標）

- `CONTINUATION_COUNT`（関数）: 関数本体の`return`・`break`・`continue`・`goto`の文の数（GNUの計算型`goto *式`も1つ）。カタログのscopeを`S/E`にする。
  - S: 展開前の走査（ADR-018）で、関数の範囲の中にこれらのキーワードで始まる文の数。各アームを一度ずつ数え（ADR-001）、残った組合せが読んだ文だけを数える（ADR-018補足）。マクロの定義の中の文は数えない（Sは展開を見ない）。可用性は同じ関数の`S_COMPLEXITY`と同じ。
  - E: 構成ごとに、その構成の展開後のASTの`ReturnStmt`・`BreakStmt`・`ContinueStmt`・`GotoStmt`・`IndirectGotoStmt`の数。マクロの展開から来た文も数える。可用性は同じ関数・構成の`E_COMPLEXITY`と同じ。
  - `RETURN_COUNT`はそのまま（`return`だけ、S）。
- `M_CONTINUATION_CONTRIBUTION`（マクロ定義、構成ごと、新しい指標、P2）: その構成の関数のEの`CONTINUATION_COUNT`に数えた文のうち、最初のトークン（キーワード）のspelling locationがその定義の置換リストの中にあるものの数。`M_STATEMENT_CONTRIBUTION`（ADR-030）と同じ帰属の規則で、可用性もそれと同じ。値が1以上のマクロは、呼び出し元の関数の制御を、呼び出しの見た目からは分からない形で外へ移す（`return`・`goto`）か、呼び出し元のループ・`switch`に作用する（`break`・`continue`）。良い使い方（エラー時の共通の`return`など）か悪い使い方かは、この値では決めない（名前と意図の判断は別、FR-037の読み方の規則に書く）。
  - マクロの中で閉じたループ・`switch`の中の`break`・`continue`（`do { … break; … } while (0)`の中の`break`など）も数える。呼び出し元へ作用するものだけに絞る判定は、この決定に含めない。
- 集計: `CONTINUATION_COUNT`はfunction distribution、`M_CONTINUATION_CONTRIBUTION`は`M_STATEMENT_CONTRIBUTION`と同じ分類。
- この決定に含めないもの: `EXIT_POINT_COUNT`（実効終了地点の定義は別に決める）、マクロごとの呼び出し元関数の一覧。

## ADR-044: 関数の状態変更・ポインタ間接参照・グローバル参照（展開後、P2）

### 決定（2026-12-27）

- 3つとも関数の指標で、構成ごとに展開後のAST（`E_COMPLEXITY`と同じ評価の木、文式を含む。ADR-019）から数える。scopeは`E`だけとし、カタログの`S/E`・`S/I`を`E`に直す。展開前（S）は、`*`が乗算か間接参照か、識別子が変数かマクロかを字句だけでは決められないので作らない（推定しない）。可用性と理由は、同じ関数・構成の`E_COMPLEXITY`と同じ。マクロの展開から来た式も数える。ヘッダーの関数はADR-024のまとめ方。`sizeof`・`_Alignof`・`typeof`の中など、言語の規則で評価しない式（ADR-004）は数えない。
- `STATE_MUTATION_COUNT`: 代入演算子（`=`と複合代入`+=`等）と、前置・後置の`++`・`--`の数。初期化子つきの宣言は数えない（宣言であって変更ではない）。
- `POINTER_DEREFERENCE_COUNT`: 単項`*`、`->`、ポインタ型の値への添字（`p[i]`。配列型への添字は数えない）の数。関数ポインタの呼び出しは数えない。関数を指すポインタへの単項`*`（結果が関数型。`(*fp)(x)`）も、`fp(x)`と同じ呼び出しなので数えない（2026-12-27、E25の質問から）。`p->cb(x)`の`->`は構造体へのポインタの間接参照なので数える。
- `GLOBAL_ACCESS_COUNT`: ファイルスコープの変数（`extern`宣言されたものと、ファイルスコープの`static`を含む。関数内の`static`変数は含めない）を参照する式（`DeclRefExpr`）の出現の数。読み書きを区別しない。関数やenumの定数は含めない。
- 集計: function distribution（カタログの`entity`は`function`）。ファイルの値は作らない。
- この決定に含めないもの: 異なるグローバル変数の数、グローバルへの書き込みだけの数、データ結合（`DATA_COUPLING`）、マクロごとの寄与。

## ADR-045: CI連携の例（GitHub Actions・GitLab CI、M3）

### 決定（2026-12-27、製品化マイルストーンM3の成果物「GitHub Actions/GitLab CI例」）

- 例は、PRやマージリクエストで「新しい違反だけで落とす」（`lcm gate --base`、ADR-036）を回す1つの流れとする。手順: (1) リリースの`lcm`を取得し`SHA256SUMS`で検証する（ADR-042。版は例の先頭で固定する）。(2) baseのコミットを解析して`--db`に保存する。(3) headのコミットを同じDBに解析する。(4) `lcm gate --db --config --snapshot head --base base --format sarif`で判定し、終了コードでジョブを落とす。(5) SARIFをCIの表示に渡す（GitHubは`github/codeql-action/upload-sarif`、GitLabはSARIFの成果物）。
- 手順(2)〜(4)は1つのシェルスクリプト`examples/ci/lcm-pr-gate.sh`にまとめ、GitHub Actionsの例（`examples/ci/github-actions.yml`）とGitLab CIの例（`examples/ci/gitlab-ci.yml`）は、そのスクリプトを呼ぶだけにする（手順を2か所に書かない）。スクリプトの引数はbaseとheadのコミット、`compile_commands.json`の場所（なければsource-only）、ゲートの設定ファイル、DBの場所。ビルドで`compile_commands.json`を作る手順は利用者のプロジェクトに依るので、例では1行の置き場所だけを示す。
- スナップショットのIDの受け渡しは、`lcm analyze`の結果の封筒から読む（AIエージェント連携仕様 §2）。決まった名前を仮定しない。
- 検証: このリポジトリのCIで、ビルドした`lcm`と小さなfixtureのgitリポジトリ（baseに既存の違反、headに新しい違反と既存の違反）に対してスクリプトを実行し、終了コード30と、SARIFに新しい違反だけが失敗として出ることを確かめる。リリースの取得の部分（(1)）はCIでは実行しない（公開前に存在しないため）。GitHub・GitLabのワークフローの文法は、例のファイルとして置くだけで、このリポジトリのCIとしては動かさない。
- 文書: `docs/agent-integration.md`に「CIでの使い方」の節を足し、例の場所と流れを書く。
- 補足（2026-12-27、C24の質問から）: `lcm analyze`の封筒は保存したスナップショットのIDを持っていなかった。`--db`で保存したとき、`result.snapshot_id`（保存したスナップショットの整数ID。`--db`がなければnull）を出す。結果の形が変わるので、スナップショットのスキーマ版を上げる。JSONの整形（今は字下げつきの複数行）は契約にしない。代わりに、analyzeの封筒で`snapshot_id`というキーは`result`のこの1か所だけとし、`jq`のない環境ではスクリプトが空白を許す形（`"snapshot_id": *[0-9]+`）で読む（同日訂正: 最初の版で「今の出力は1行」と書いたのは誤りだった）。SQLiteを直接読む方法と、「最後のスナップショット」を指す指定の追加は採らない。
- 補足（2026-12-27、C24のレビューから）: `compile_commands.json`はheadのビルドから作るので、PRで足したファイルのエントリを持つ。そのデータベースでbaseを解析すると、baseにないファイルが`source_path_invalid`（`missing`、終了コード10）になり、ファイルを足すPRすべてで例が落ちる。解析するファイルは、どちらのモードでも、checkoutしたコミットで追跡している`*.c`の一覧（`--source-list`）とし、`--compile-commands`は構成を与えるだけにする。そのため`--source-list`は位置引数と同じく`--compile-commands`・`--system-include`・`--profile-stats`と併用できるようにする（併用できないのは位置引数とだけ）。一覧のファイルでデータベースにエントリのないものは、位置引数のときと同じく`missing_build_profile`。スクリプトは、`lcm gate`が0・30以外で終わったとき、エラー封筒を標準エラーに出してSARIFのファイルを残さない（SARIFでないファイルをCIの表示に渡さないため）。
- この決定に含めないもの: パッチ・PR差分を入力にした増分解析（差分解析仕様、別の決定）、PRへのコメントの投稿、キャッシュ。

## ADR-046: 関数の呼び出しグラフと`FAN_OUT`・`FAN_IN`（P2、依存グラフの関数の部分）

### 決定（2026-12-27、ロードマップP2の完了条件「関数・ファイル・モジュールの依存グラフを保存できる」の関数の部分。ADR-035のincludeグラフと同じ形）

- 辺の観測（構成ごと、展開後のAST）: 解析した関数（source関数と`effective_only`関数）の本体の、評価される式（ADR-004。`sizeof`の中などは除く。文式の中は含む）にある呼び出し`CallExpr`のうち、呼び出し先が直接の関数宣言に決まるもの（`f(x)`、`(*f)(x)`で`f`が関数そのもの）を記録する。マクロの展開から来た呼び出しも記録する。関数ポインタの変数・メンバーを通した呼び出しは、呼び出し先が決まらないので辺にせず、関数ごとの「間接呼び出しの数」として別に数える（推定しない）。Clangの組み込み関数（`__builtin_`で始まるもの）は辺にしない。
- ノード（呼び出し先の同一性）: 外部リンケージの関数は名前（Cには多重定義がない）、内部リンケージ（`static`）の関数は（定義のファイル、名前）。呼び出し先の定義が解析した関数にあれば、そのレコードを指す。なければ外部ノード（名前だけ。ライブラリ関数など）とし、葉とする。同じ名前の外部リンケージの関数の定義が同じ構成に2つ以上あれば、その名前への辺は曖昧として扱い、呼び出し元の`FAN_OUT`には数えるが、`FAN_IN`は付けない（その関数は`unknown/ambiguous_call_target`）。
- 記録: 辺は（構成、呼び出し元の関数レコード、呼び出し先のノード、呼び出しの数）。同じ呼び出し元から同じ呼び出し先への複数の呼び出しは1つの辺にまとめ、数を持つ。スナップショットのJSONとSQLite（新しい表）に保存し、`lcm report`等で読み戻せるようにする（ADR-017の「JSONの事実はSQLiteから読み戻せる」）。ヘッダーの関数はADR-024のまとめ方で1つのレコードになり、翻訳単位をまたいだ辺は和を取る。
- 値（I、関数、構成ごと）:
  - `FAN_OUT`: 異なる呼び出し先のノードの数（外部ノードを含む）。間接呼び出しは含めない。可用性は同じ関数・構成の`E_COMPLEXITY`と同じ。
  - `FAN_IN`: その構成で解析したすべての関数から、この関数への呼び出しの数（呼び出し箇所の数）。外部リンケージの関数は、その構成のどれかの翻訳単位の解析が完全でなければ、呼び出しを見落とし得るので`unknown/incomplete_call_graph`とする。`static`の関数は、定義のある翻訳単位の解析が完全なら利用可能（他の翻訳単位からは呼べない）。ヘッダーの`static`関数は、それを含むすべての翻訳単位が完全なときだけ利用可能。
- カタログ: `FAN_OUT`・`FAN_IN`のscopeは`I`、entityは`function`、構成必須true。定義をこの決定の文にする。集計はfunction distribution。
- この決定に含めないもの: 関数ポインタの呼び出し先の推定、コールチェーンの深さ（`CALL_CHAIN_DEPTH`、P4）、再帰の検出、モジュールの依存グラフ、変数の参照の辺（データ結合）。

### 補足（2026-12-27、E26の質問への回答）

- 辺の呼び出し先の種類は4つ: `function`（解析した関数のレコード）、`external`（名前だけの外部ノード）、`ambiguous`（同じ構成に外部リンケージの定義が2つ以上ある名前）、`indirect`（呼び出し先なし。関数・構成ごとに1本で、間接呼び出しの数を持つ）。JSON（関数の`calls`）とSQLiteの表は同じ形にする。`FAN_OUT`は`function`・`external`・`ambiguous`の異なるノードを数え、`indirect`は数えない。`FAN_IN`は`function`の辺だけから数える。
- `ambiguous`の辺は名前を持ち、呼び出し元の`FAN_OUT`では1つのノードとして数える。その名前のどの定義の`FAN_IN`にも足さず、それらの`FAN_IN`は`unknown/ambiguous_call_target`。
- `FAN_IN`の可用性はこの順で決める。(1) その関数・構成の`E_COMPLEXITY`が`not_applicable`、`not_available/missing_build_profile`、`unknown/unmatched_function`なら、`FAN_IN`も同じ可用性と理由（その構成でコンパイルされた定義だと言えないため）。(2) `ambiguous`なら`unknown/ambiguous_call_target`。(3) 呼び出し元の側の完全性（上の規則）が欠ければ`unknown/incomplete_call_graph`。`static`の関数で定義のある翻訳単位が不完全なときも、その翻訳単位の理由ではなくこの理由にする。(4) それ以外は利用可能。`E_COMPLEXITY`が`unknown/translation_unit_dependent`・`unknown/unresolved_effective_structure`であることは`FAN_IN`を妨げない。
- 呼び出し元の`E_COMPLEXITY`が`unknown/unresolved_effective_structure`でも、未対応の式の子はたどるので、その関数の辺は記録し、呼び出し先の`FAN_IN`を`unknown`にしない（呼び出し元の`FAN_OUT`は上の規則どおり`E_COMPLEXITY`と同じ`unknown`）。
- 補足（2026-12-27、E26のレビューから）: 曖昧さが値を決められなくするのは、その名前への呼び出しがあるときだけである。同じ構成に同じ名前の外部リンケージの定義が2つ以上あっても、その構成のどの関数からもその名前への辺（`ambiguous`）がなければ、どの定義の`FAN_IN`も0と決まるので`unknown/ambiguous_call_target`にしない（ほかの規則（自分のE、完全性）は変わらない）。複数のプログラムを1つの`compile_commands.json`で解析すると`main`などの同名の定義が並ぶが、呼ばれない名前で結果が`partial`にならないようにするため。
- 補足（2026-12-27、E26の質問から。上の補足をさらに絞る）: 呼び出しのある翻訳単位の中に、その名前の外部リンケージの定義（ヘッダーから入ったものを含む）があれば、辺はその定義（`function`）に向ける。Cでは、その翻訳単位の呼び出しはリンクのときその定義に結び付く（同じプログラムに別の定義があればリンクエラーになる）ため。辺が`ambiguous`になるのは、呼び出す翻訳単位に定義がなく、構成に同じ名前の外部リンケージの定義が2つ以上あるときだけとする。各プログラムが同じ名前の補助関数を定義して自分の中で呼ぶ`compile_commands.json`（`#if`の腕ごとに定義を持つヘッダーを含む）で、決まる呼び出しを曖昧にしないため。共有ライブラリでの実行時の差し替え（interposition）は扱わない。
- 呼び出し先が`function`になるのは、同じ構成で外部リンケージを持ち、その構成でコンパイルされた（`E_COMPLEXITY`が`not_applicable`・`not_available/missing_build_profile`でない）解析した関数のレコードと、Clangの名前が一致するとき（`static`は定義のファイルと名前）。解析の対象外のファイル（システムヘッダーの`static inline`など）に定義がある呼び出し先は、`external`のノード（名前だけ）にする。

## ADR-047: 条件付き行比率（`PP_CONDITIONAL_RATIO`、P2）

### 決定（2026-12-27、ロードマップP2のプリプロセッサの指標。展開前の索引（ADR-018）で数え、構成を要さない）

- `PP_CONDITIONAL_RATIO`（P、ファイル、構成不要）: 分子は、そのファイルのSLOCの行（コードトークンを持つ物理行、ADR-004）のうち、条件グループのどれかのアームの中にある行の数。分母はそのファイルの`SLOC`。行は、複数のアームの中にあっても1回だけ数える。
  - アームの中: アームを始めるディレクティブ（`#if`・`#ifdef`・`#ifndef`・`#elif`・`#elifdef`・`#elifndef`・`#else`）の最後の物理行より後で、同じグループの次のディレクティブ（次のアームまたは`#endif`）の最初の物理行より前の行。中に入れ子になったグループのディレクティブの行も、外側のアームの中の行として数える。行の継続（`\`）でつながったディレクティブは、その全部の物理行をディレクティブの行とする。
  - include guard（ADR-002の明確化と同じ判定。Clangがそのファイルの制御マクロと認める条件グループ）はアームとみなさない（ヘッダーがすべて条件付きになるのを避ける。activationの判定と同じ）。
  - `#if 0`のアームも数える（使われないコードの割合を示すため）。
  - 可用性: 同じファイルの`PP_BRANCH_COUNT`と同じ。`SLOC`が0なら`not_applicable`（数値null）。
- 比率の指標として分子と分母を保存し、集計は`sum(分子) / sum(分母)`で再計算する（ADR-040、`PP_DIRECTIVE_DENSITY`と同じ）。
- カタログ: scopeは`P`、entityは`file`、構成必須false。定義をこの決定の文にする。集計の分類はratios。
- 補足（2026-12-27、S18から）: 閉じていないグループ（`#endif`がない）のアームはファイルの終わりまで続く。対応のない`#else`・`#elif`・`#endif`は何も開閉しない（`PP_BRANCH_COUNT`の走査と同じ）。構成のない経路でもinclude guardの判定はClangの制御マクロの判定とし、そのファイルだけを、ホストに依らない固定のターゲット（x86_64-unknown-linux-gnu、GNU C17）とヘッダーの見つからないファイルシステムで前処理して確かめる（字句だけの別の判定は作らない）。
- この決定に含めないもの: 関数ごとの値、構成ごとの「選ばれたアームの行」の比率、`PP_VARIANT_COUNT`。


## ADR-048: HTML出力（`lcm report`・`lcm compare`・`lcm gate`の`--format html`）

### 決定（2026-12-27、M3「CSV/SARIF/HTML」の残り。人がCIの成果物やローカルで読むための1つのファイル）

- HTMLを出すのは、CSVと同じ三つのコマンド（ADR-038）: `lcm report`・`lcm compare`は`--format json|csv|html`、`lcm gate`は`--format json|sarif|csv|html`。`lcm analyze`は出さない（理由はADR-038と同じ）。
- 1つの自己完結したHTML5の文書をstdoutに出す。JavaScriptと外部の資源（CSS・フォント・画像・リンク先の取得）は使わない。見た目は文書の中の`<style>`だけで決める。文字コードはUTF-8（`<meta charset="utf-8">`）。
- 内容は次の順: (1) 見出しと、結果の要約（コマンド、スナップショットのID（compareとgateはbaseとheadも）、ツールの版、gateは判定日`evaluated_on`）、(2) 行の表、(3) 警告の診断（CSVではstderrに出すもの。HTMLは人が読むので文書に入れる）、(4) gateは規則ごとの集計（`checked`・`unchecked`・`violations`・`failing`。CSVにはないもの）。表の行は逐次に書き出し（ADR-015）、集計と診断は表の後に置く。
- 表: 列と列の順・行の順・値の文字列はCSVと同じ（ADR-038と補足。nullと利用不可の値は空のセルで、`availability`・`unavailable_reason`の列で状態を示す）。行がなくても見出しの行は出す。
- すべての文字列（パス、関数名、マクロ名、除外の理由、診断のメッセージなど）はHTMLとしてエスケープする（`&` `<` `>` `"` `'`）。ソースの内容は埋め込まない。リンクは作らない（ソースの置き場所のURLを知らないため）。
- 決定性: 同じ入力から同じバイト列（日時はgateの`evaluated_on`だけで、生成日時は入れない）。終了コードはJSONと同じ。エラー（終了10・32・40）は`--format`にかかわらずstdoutにFR-036のエラー封筒を出す（CSV・SARIFと同じ）。
- この決定に含めないもの: `lcm analyze`のHTML、グラフ・図（include・呼び出しのグラフの可視化を含む）、並べ替えや絞り込みの操作、テーマ・テンプレートの選択、ソースへのリンク、複数のコマンドの結果をまとめた1つの報告書。

## ADR-049: 関数のローカル変数の数（`LOCAL_VARIABLE_COUNT`、展開後、P2）

### 決定（2026-12-27。カタログのscopeは`S`だったが、展開前の語の並びでは宣言と式を区別できない（`a * b;`は型が分からなければ決まらない）ので、ADR-044と同じく展開後だけで数える）

- `LOCAL_VARIABLE_COUNT`（E、関数、構成ごと）: 関数本体の、`STATEMENT_COUNT`のEと同じ走査（ADR-030、文式の中を含む。ADR-019補足）で出会う宣言文（`DeclStmt`。`for`の初期化部を含む）が宣言する変数のうち、ブロックスコープの変数の定義の数。`static`のローカル変数は数え、`extern`のブロックスコープの宣言、関数の宣言、`typedef`、構造体・列挙のタグ、列挙子は数えない。仮引数は数えない（`PARAMETER_COUNT`）。1つの宣言文の複数の宣言子は、それぞれ1つと数える。マクロの展開から来た宣言も数える。
- 可用性は同じ関数・構成の`E_COMPLEXITY`と同じ。
- カタログ: scopeを`E`、entityは`function`、構成必須true。定義をこの決定の文にする。集計はfunction distribution。
- この決定に含めないもの: Sの値、同時に生きている変数の最大数、変数の型ごとの内訳、マクロの寄与（`M_*`）。


## ADR-050: エージェント向けSkill（`.github/skills/legacy-c-metrics/SKILL.md`、FR-037）

### 決定（2026-12-27。AIエージェント連携仕様 §3、Issue #8の「Skillの例が実装済みCLI helpと一致する」。マクロの利用の助言の試行で利用者と合意した読み方を、ここで規則にする）

- Skillは1つのMarkdownファイルで、節は次の順: (1) 何を測る道具か（S・P・E・D・M・Iの面と、値の`availability`）、(2) 解析（source-only、`--compile-commands`、`--db`、`--require-complete`）、(3) 読み出し（`lcm catalog`、`lcm report`、`lcm compare`）、(4) ゲート（`lcm gate`、`examples/ci/`）、(5) 結果の読み方の規則、(6) 助言の読み方の規則。
- 結果の読み方の規則（Skillにそのまま書く）: `not_available`・`unknown`・nullを0として扱わない。`partial`の結果を完全と言わない（利用不可の件数と理由を伝える）。値は構成ごとに別のもので、構成をまたいで足さない（集計は`lcm report`に任せる）。指標の意味はカタログの定義（`lcm catalog`）から読み、推測しない。値の計算をエージェントがやり直さない（基本原則5: AIは要約・説明・閾値の提案だけ）。
- 助言の読み方の規則（Skillにそのまま書く）:
  - Dが大きいこと（展開後が展開前より複雑）自体は悪くない。良い抽象化のマクロは展開前の読みやすさを上げる。
  - マクロの利用の助言は2段に分ける。まず構造で候補を絞る: `M_CONTINUATION_CONTRIBUTION`が1以上（呼び出し元の制御を外へ移す、またはループ・`switch`に作用する）、`M_CONTROL_CONTRIBUTION`・`M_STATEMENT_CONTRIBUTION`が大きく使う関数が多い、`M_SIDE_EFFECT_COUNT`・`M_MULTIPLE_EVALUATION_COUNT`が1以上、`M_EXPANSION_DEPTH`が深い。次に、候補ごとにエージェントが名前・引数・定義の本文・使う箇所を読み、意図が名前から分かるか（`CHECK_`・`RETURN_IF_`のように制御の移動を名前が示すか）、エラー処理の共通化として妥当かを判断する。値だけで良し悪しを決めない。
  - 助言は「候補」と「根拠（metricの値、定義の場所、使う関数の例）」と「判断（名前と意図を読んだ結果）」を分けて書き、判断がエージェントのものだと示す。
- コマンドの例は、言語を`sh`としたコードブロックに1行1コマンドで書き、機械で取り出せる形にする。
- 検証（CI、3 OS）: Skillのコードブロックを取り出し、(a) 各`lcm`のサブコマンドと各オプションが、そのサブコマンドの`--help`に現れることを確かめる（食い違えば失敗）。(b) 例を小さなfixtureのディレクトリで実行し、終了コードと、JSONの出力ならFR-036の封筒の形とコマンドのスキーマ（`schemas/`）を確かめる。fixtureに依らない部分は、Skillの例の中で決まった名前（`build/compile_commands.json`、`lcm.sqlite`、`lcm.toml`）を使い、fixtureがそれを用意する。
- この決定に含めないもの: 差分入力（patch・PR）の手順（その決定の後に足す）、MCPサーバー、助言の自動生成（エージェントが判断する）、英語以外の版の同期（Skillは英語で書く）。

## ADR-051: 公開APIの数と`static`関数の比率（`PUBLIC_API_COUNT`、`STATIC_FUNCTION_RATIO`、P2）

### 決定（2026-12-27。ロードマップP2の結合系の指標のうち、リンケージだけで決まる2つ。リンケージはマクロで隠れる（`#define PRIVATE static`など）ので、展開後のClangの判定で数える）

- `PUBLIC_API_COUNT`（I、ファイル、構成ごと）: そのファイルに書かれた定義のうち、その構成でClangが外部リンケージとする関数の定義（解析した関数のレコード）と、ファイルスコープの変数の定義（`extern`だけの宣言と仮定義でない宣言は数えない。仮定義はその翻訳単位の定義として1つ）の数。同じ定義をヘッダーとして複数の翻訳単位が読む場合は、ADR-024のまとめ方で1つと数える。
- `STATIC_FUNCTION_RATIO`（I、ファイル、構成ごと）: 分子はそのファイルの関数の定義のうち、その構成でClangが内部リンケージとするもの（`static`。`static inline`を含む）の数、分母はそのファイルの関数の定義の数（`FUNCTION_COUNT`のEで数えるものと同じ集合）。比率の指標として分子と分母を保存し、集計は`sum(分子) / sum(分母)`で再計算する（ADR-040）。分母が0なら`not_applicable`。
- 可用性: 同じファイル・構成の`FUNCTION_COUNT`（E、ADR-041）と同じ（その構成でそのファイルを読む翻訳単位がなければ、`FUNCTION_COUNT`と同じく`not_available/missing_build_profile`。2026-12-27、C28から: 最初の版の「`not_applicable`」は`FUNCTION_COUNT`と食い違っていたので直した）。ヘッダーで翻訳単位によってリンケージや変数の定義の集合が違えば`unknown/translation_unit_dependent`（ADR-024）。
- カタログ: どちらもscopeは`I`、entityは`file`、構成必須true。定義をこの決定の文にする。集計は`PUBLIC_API_COUNT`がunique-source additive、`STATIC_FUNCTION_RATIO`がratios。
- この決定に含めないもの: 型・列挙子・マクロの公開数、ヘッダーで宣言だけされた関数の数、`EXTERNAL_SYMBOL_COUNT`と各`*_COUPLING`。

## ADR-052: 関数のHalstead量と保守性指数（`HALSTEAD_VOLUME`のS、`MAINTAINABILITY_INDEX`、P2）

### 決定（2026-12-27。式は「Halstead・Maintainability Index」の節（この文書の前半）のとおり。この決定は、どのトークンをどの関数に数えるか、アームと可用性、集計を決める）

- `HALSTEAD_VOLUME`（S、関数、構成不要）: 関数の範囲（ADR-022の頭部の始まりから本体の`}`まで）にある、書かれたままのトークン（ディレクティブの行とコメントを除く）を、前半の節の規則で演算子とオペランドに分ける。条件グループの各アームのトークンを1回ずつ数える（ADR-001。Sは展開前のすべてのアーム）。マクロの呼び出しは書かれたとおりに読む（名前は識別子としてオペランド、続く`(`は呼び出しの演算子）。
  - 演算子の数え方: 演算子は綴りで区別する（単項と二項の`*`・`&`・`-`・`+`は同じ綴りなので1種類）。`(`は呼び出しのときだけ`()`として1つ（識別子・`)`・`]`の直後の`(`。制御構文の`if (`・`while (`・`for (`・`switch (`、キャスト、`sizeof (`の括弧と、まとめるための括弧は数えない）。`[`は添字の`[]`として1つ。`?`は`?:`として1つ（`:`は数えない）。`.`・`->`はメンバーの演算子。`,`・`;`・`{`・`}`・`...`は数えない。`sizeof`・`_Alignof`（`alignof`）は演算子。
  - オペランドのリテラルは「型と正規化した値」で区別する（Clangの字句の解析で値を読む。`0x10`と`16`は同じ、接尾辞で型が違えば別。文字列は接頭辞とエスケープを解いた内容）。
  - 可用性は同じ関数の`S_COMPLEXITY`と同じ。`n=0`なら`not_applicable`（数値null）。
- `MAINTAINABILITY_INDEX`（C、関数、構成不要）: 前半の節の`MAINTAINABILITY_INDEX_V1`の式で、`Volume`は上の`HALSTEAD_VOLUME`、`BC`は同じ関数の`S_COMPLEXITY`、`SLOC`は関数の範囲の中のSLOCの行（コードトークンを持つ物理行、ADR-004）の数。3つのどれかが利用不可なら同じ可用性（最初に利用不可のものの理由。順は`HALSTEAD_VOLUME`・`S_COMPLEXITY`）。`Volume<=0`または`SLOC<=0`なら`not_applicable`。
- 値は倍精度で保存し、出力では丸めない（JSONの数）。表示の丸めは読む側の仕事とする。
- 集計: どちらもfunction distribution。カタログの「集約時は基礎カウントから再計算」は採らない（異なる演算子・オペランドの数は関数をまたいで足せず、ファイルの量は関数の量から作れないため）。カタログの集計の分類を直す。
- カタログ: `HALSTEAD_VOLUME`はscope`S`、`MAINTAINABILITY_INDEX`はscope`C`、どちらもentityは`function`、構成必須false、式の版は`HALSTEAD_VOLUME/v1`と`MAINTAINABILITY_INDEX_V1`。定義をこの決定の文にする。
- 補足（2026-12-27、S20から）: 量は字句の上の量で、構文は解かない。そのため宣言子の`*`（`int *p`）も演算子の`*`として数え、宣言子の括弧（`void (*fp)(int)`の`)`の後の`(`）も呼び出しの`()`として数える。関数自身の名前と、その後の`(`も範囲の中なので数える（`void f(void) {}`はN=2、n=2）。文字定数と整数のリテラルは、値が同じでも別のオペランドとする（`'a'`と`97`）。
- この決定に含めないもの: Eの`HALSTEAD_VOLUME`（展開後のトークン）、ファイル・ディレクトリのHalstead量、Halsteadの難度・工数などほかの量、Mの寄与。

## ADR-053: 展開後の複雑度に占めるマクロと条件アームの割合（`D_MACRO_SHARE`、`D_CONDITION_SHARE`、P2）

### 決定（2026-12-27。カタログの定義の式のとおり、既にある値から作る比率。新しい計数はしない）

- `D_MACRO_SHARE`（D、構成ごと）: 分子は同じエンティティ・構成の`E_MACRO_BODY`、分母は`E_COMPLEXITY`。
- `D_CONDITION_SHARE`（D、構成ごと）: 分子は同じエンティティ・構成の`E_CONDITIONAL_ACTIVE_COUNT`、分母は`E_COMPLEXITY`。
- エンティティは、分子と分母の両方が値を持つもの（関数だけ。`E_COMPLEXITY`・`E_MACRO_BODY`・`E_CONDITIONAL_ACTIVE_COUNT`は関数にしか値がない）。ファイル・ディレクトリ・リポジトリの割合は`lcm report`が関数の分子・分母の和から再計算する（ADR-040）。ファイルの値を別に作ると同じ量を求める道が二つになるので作らない（2026-12-27、C29のレビューで訂正。最初の文は「関数とファイル」だった）。
- 可用性: 分子と分母がどちらも`available`のときだけ値を出す。どちらかが利用不可なら同じ可用性（分母、分子の順に最初に利用不可のものの理由）。分母が0なら`not_applicable`（数値null）。
- 比率の指標として分子と分母を保存し、集計は`sum(分子) / sum(分母)`で再計算する（ADR-040）。二つの比率は起源の内訳が重なる（マクロの本体から来た点が条件アームの中にもある）ので、足し合わせない。
- カタログ: `D_MACRO_SHARE`のscopeは`D`、`D_CONDITION_SHARE`のscopeは`D`（カタログの`M`・`P`は分子の面で、値の面ではないので外す）。entityは`function`、構成必須true、集計はratios。定義をこの決定の文にする。
- この決定に含めないもの: マクロ定義ごとの割合、構成をまたぐ割合。

## ADR-054: struct/unionの定義エンティティと、展開前の形の指標（Issue #10の最初の形、P2）

### 決定（2026-12-27。ADR-008を実装する最初の範囲。Sだけを決め、E・型依存グラフ・layoutは次の決定にする）

- エンティティ（`entity_kind`は`record`）: 解析対象のファイル（ADR-024でヘッダーを含む）に書かれた、本体`{ … }`を持つ`struct`/`union`の定義一つ。全条件アームの定義を含み、同じタグの定義が別のアームにあればそれぞれ別のエンティティとする。本体のない宣言・参照（`struct s;`、`struct s *p;`）と`enum`はエンティティにしない。関数の本体の中に書かれた定義もエンティティとする。
- ID: （ファイルのroot相対パス、`struct`/`union`キーワードの物理位置[行,列]）。マクロ定義（ADR-026）と同じく、構成をまたいで同じ位置の定義は同じエンティティとする。
- レコード: 各ファイルに`records`配列を持たせ、各要素は`id`、`name`（タグ。匿名ならnull）、`kind`（`struct`/`union`）、`source_range`（キーワードから本体の`}`まで）、`values`を持つ。値の`scope`は`S`、構成なし。列挙は展開前の走査（ADR-001の条件アームを持つトークン解析）で行う。
- 入れ子: 本体の中に書かれた定義（匿名を含む）は、それ自体が独立したエンティティで、同時に外側の定義のmember一つとして数える（ADR-008）。
- member（Sの数え方。全アームに書かれたものを一度ずつ。ADR-001と同じ）:
  - 宣言子一つをmember一つとする（`int a, b;`は2）。
  - 宣言子のない入れ子の定義（匿名`struct { … };`）は1 member。
  - 名前のないビットフィールド（`int : 3;`）はC11 6.7.2.1でmemberではないので数えない。
- 指標（すべてS、`record`エンティティ）:
  - `TYPE_MEMBER_COUNT`: memberの数。
  - `TYPE_POINTER_INDIRECTION_MAX`: memberの宣言子に書かれた`*`の数の最大。関数ポインタのmemberでは仮引数リストの中の`*`を数えない。typedef名の後ろに隠れたポインタは展開前には見えないので数えない（Eの範囲）。memberがなければ0。
  - `TYPE_ARRAY_DIMENSION_MAX`: memberの宣言子に書かれた`[ … ]`の数の最大（`[]`も1）。仮引数リストの中は数えない。memberがなければ0。
  - `RECORD_TYPE_COUNT`（S、`file`エンティティ）: そのファイルの`record`エンティティの数（匿名・入れ子を含む）。
- 可用性: 定義の範囲（本体の`{`と`}`の対応）がアームによって決まらない場合（ADR-001の関数と同じ）は、その定義はエンティティを作らず、そのファイルの`RECORD_TYPE_COUNT`を`unknown/unproven_source_structure`とする。memberの宣言子が決められない場合（`;`がアームによって違う等）は、そのrecordの3値を`unknown/unproven_source_structure`とする。
- `TYPE_NESTING_DEPTH`はEだけの指標に改める。by-valueのmember（`struct point p;`）をその定義に結び付けるには型の名前の解決が要り、展開前のSでは、アーム・ファイルをまたいで同じタグの定義が複数あるときに一つに決められないため。書かれた入れ子の深さを同じ名前で出すと別の量になる。
- 集計（`lcm report`）: ADR-031と同じく、`record`の値は定義が書かれたファイルに属し、`file`・`directory`・`repository`のグループに集まる。`function`グループには現れない。集計単位に`record`を加える（`--group-by record`、各行は定義一つ）。分類はカタログ§11のまま（`TYPE_MEMBER_COUNT`はtype distribution、`TYPE_POINTER_INDIRECTION_MAX`・`TYPE_ARRAY_DIMENSION_MAX`はextrema、`RECORD_TYPE_COUNT`はunique-source additive）。
- カタログ: 4指標を`implemented`にし、`entity_kinds`に`record`を加える（順は`file`・`function`・`macro`・`record`）。`TYPE_NESTING_DEPTH`のscopeを`E`にする。`lcm gate`の規則は`entity`に`record`を取れる（ADR-036補足の`entity_kinds`による）。
- 保存: スナップショットのスキーマ版とSQLiteの版を上げ、record定義の表を加え、`metric_value`からrecordを参照できるようにする。
- 補足（2026-12-27、S21のレビューから）:
  - 定義の見つけ方: `struct`/`union`キーワードと本体の`{`の間に、識別子と、識別子に続く括弧のグループ（`__attribute__((…))`、`ALIGN(4)`のようなマクロ呼び出し）だけが並ぶものを定義とする。間に何があっても、この形なら定義を数え落とさない（マクロの語が挟まる定義を黙って数えないことはしない）。
  - `name`: 括弧のグループが続かない識別子（裸の識別子）がちょうど一つなら、それをタグとする（展開しないので、それがマクロであることは確かめない。ADR-001の素性不明の語と同じ扱い）。裸の識別子がなければ匿名。二つ以上あれば、どれがタグか展開前には決まらないので`name`はnullとする。`name`のnullは「匿名、またはタグが決まらない」を意味する。
  - 本体の中の入れ子の定義で、`}`の後に宣言子がないもの: 裸の識別子がなければ（匿名）1 member。ちょうど一つなら（タグ付き）C11 6.7.2.1により0 member。二つ以上なら匿名かどうか決まらないので、外側のrecordの3値を`unknown/unproven_source_structure`とする。どの場合も、入れ子の定義はそれ自体がエンティティである。
  - マクロ呼び出しの形のmember宣言（`PACK_FIELD(unsigned char, ver);`）は1 member。括弧の中の`*`・`[ ]`は、括弧で囲んだ宣言子（`(*fp)`）と同じく数える。`)`の直後の`(`は仮引数リストとして数えない。
  - 構造体を値で返す関数の定義（`struct s make(int a) {`）は、上の形（識別子と括弧のグループの後の`{`）にも合うので、その`{`がADR-001の関数の走査で決まった関数の本体の`{`と同じ位置なら定義にしない（S21で追加）。
  - `lcm compare`はrecordをIDだけで対応させる。移動の対応付けはIssue #77。
- 補足（2026-12-28、Issue #77の決定）: `lcm compare`と`lcm gate --base`のrecordの対応を、ADR-033のマクロ定義と同じ形にする。recordのIDは位置だけなので、行の挿入で別の定義が同じIDに載り得る。
  - (1) ID・`kind`・`name`がすべて同じものを対応させる（`name`がどちらもnullのときも含む）。
  - (2) 残りのうち、同じファイルで、`kind`と`name`（nullでないもの）が同じものがbaseとheadにそれぞれちょうど一つずつあれば対応させる。行は`entity_id`・`source_range`をheadのものとし、`base_entity_id`・`base_source_range`を付け、開始位置が違えば`moved: true`を付ける。
  - どちらにも当たらなければ`added`・`removed`とする。同じファイルに同じ`kind`・`name`の`added`と`removed`があれば、ADR-033のとおり`ambiguous: true`と`candidates`を付ける。`name`がnull（匿名、またはタグが決まらない）のものは(2)にかけず、`ambiguous`も付けない。
  - カタログのscopeは、実装した値のscope（S）だけにする（Eは次の決定で加える）。型分布の集計にtop-Nは作らない（ADR-040）。
- この決定に含めないもの: Eの値（構成で有効なmember、Clangの型）、typedef aliasの記録（型依存グラフで要るので、そこで決める）、`TYPE_FAN_IN`/`TYPE_FAN_OUT`/`TYPE_CYCLE_COUNT`、`clang_record_layout`証跡、`BIT_FIELD_COUNT`。

## ADR-055: ファイルのシンボル依存（`EXTERNAL_SYMBOL_COUNT`、`DATA_COUPLING`、`CONTROL_COUPLING`、P2）

### 決定（2026-12-27。ロードマップP2「外部シンボル、データ結合、制御結合」。呼び出しグラフ（ADR-046）の次）

- 参照の集め方（構成ごと、ClangのAST）: ファイルに書かれたコード（そのファイルにある関数の本体と、ファイルスコープの変数の初期化子）が名前で参照する、ファイルスコープの関数と変数。参照の場所は、その関数・変数の定義が書かれたファイルとする（関数の呼び出しを関数に帰属させたADR-046と同じ）。ブロックスコープの変数、`static`のローカル変数、列挙子、型は参照に含めない。
  - 参照の使い方は3つ: `call`（直接呼び出しの呼び出し先。ADR-046の辺）、`address`（関数を直接呼び出し以外で使う。関数ポインタへの代入、初期化子の関数表、引数として渡す等）、`data`（変数の読み書き・アドレス取得）。
  - 参照先の定義の場所: 翻訳単位の中に定義があればそのファイル。なければ、ADR-046の補足（呼び出しは自分の翻訳単位の定義に結び付く）と同じ規則で、その構成の外部リンケージの定義を名前で探す（1つならそのファイル、2つ以上なら`ambiguous`、なければ外部ノード）。変数の定義には仮定義（初期化子も`extern`もないファイルスコープの宣言）を含める。
- 指標（すべて`scope`は`I`、`file`エンティティ、構成ごと）:
  - `EXTERNAL_SYMBOL_COUNT`: 参照のうち、外部リンケージで、参照先の定義がこのファイルにないものの異なる名前の数（外部ノード・`ambiguous`・他の解析したファイルの定義を含む。`call`・`address`・`data`のどれでも同じ名前は1つ）。
  - `DATA_COUPLING`: `data`の参照の参照先の定義を持つ、このファイル以外の解析したファイルの異なる数。
  - `CONTROL_COUPLING`: `address`の参照の参照先の定義を持つ、このファイル以外の解析したファイルの異なる数。
  - `ambiguous`の参照はどのファイルにも結び付けないので、`DATA_COUPLING`・`CONTROL_COUPLING`には数えない（`EXTERNAL_SYMBOL_COUNT`には1つの名前として数える）。値は利用可能のまま。証跡は保存する参照そのもの（`address`・`data`は参照先の種類`ambiguous`、`call`はADR-046の`ambiguous`の辺）で、値に新しい欄は作らない。
- 可用性: そのファイル・構成の`FUNCTION_COUNT`のEと同じ（ADR-041。`missing_build_profile`、`missing_header`等の理由も同じ）。参照の集合はそのファイルを読んだ翻訳単位で決まるので、他のファイルの完全性には依存させない（`FAN_OUT`と同じ考え方）。翻訳単位によって参照の集合が違えば（ヘッダー）`unknown/translation_unit_dependent`（ADR-024）。
- 保存: 関数の呼び出しの辺（ADR-046）とは別に、ファイル・構成ごとの`address`と`data`の参照（名前、関数か変数か、使い方、参照先の種類`file`/`external`/`ambiguous`、参照先のファイル）をJSONとSQLiteに同じ形で持つ。`call`はADR-046の表から得られるので重ねて保存しない。スナップショットのスキーマ版とSQLiteの版を上げる。
- カタログ: 3指標を`implemented`、scope `I`、entity `file`、構成必須true、集計はgraph-derived（カタログ§11）のまま。定義をこの決定の文にする。`lcm report`のディレクトリ・モジュール・リポジトリへの集計は、グループのグラフを作り直す仕組み（下の「含めないもの」）ができるまで`unsupported_aggregation`とし、`--group-by file`の行はファイルの値をそのまま出す。
- 補足（2026-12-27、E27の質問への回答）:
  - 関数の本体の参照は、ADR-046の呼び出し・ADR-044の`GLOBAL_ACCESS_COUNT`と同じ評価される木から取る（`sizeof`・`_Alignof`の被演算子、選ばれない`_Generic`・`__builtin_choose_expr`の腕、`__builtin_constant_p`等の引数は入れない）。`static`のローカル変数の初期化子は、ファイルスコープの初期化子と同じ規則で参照に入れる（リンク時に参照が生じる点が同じ）。
  - ヘッダーの`translation_unit_dependent`は、定義に結び付けたあとの（名前、関数か変数か、使い方、参照先）の集合を翻訳単位ごとに比べて決める。自分の翻訳単位の定義に結び付いたか、名前で同じファイルの定義に結び付いたかの違いは同じとみなす。
  - 名前で定義を探す範囲は種類ごと: 関数の参照はその構成でコンパイルされた外部リンケージの関数の定義（ADR-046）、変数の参照は外部リンケージの変数の定義（仮定義を含む、ADR-051で集めるもの）。種類をまたいで探さない。
  - `lcm report`は3指標について`--group-by file`の行だけを出す（統計はファイルの値そのもの）。`function`・`macro`・`directory`・`module`・`repository`のグループは`unsupported_aggregation`。
  - 「`static`のローカル変数は参照に含めない」は参照先としての話である。ファイルスコープの`static`の変数・関数は参照に入り、内部リンケージなので`EXTERNAL_SYMBOL_COUNT`には入らないが、定義が別のファイル（ヘッダー）にあれば`DATA_COUPLING`・`CONTROL_COUPLING`に数える。`__builtin_`の関数は呼び出しと同じく`address`にも入れない。
- この決定に含めないもの: `HEADER_COUPLING`、`MACRO_COUPLING`（次の決定）。グループのグラフの作り直しと`CIRCULAR_DEPENDENCY_COUNT`（ファイルの依存の辺＝`call`・`address`・`data`をモジュール・ディレクトリにまとめたグラフの循環。保存した辺から`lcm report`で作る。次の決定）。共有ライブラリのinterposition。

## ADR-056: 差分解析は翻訳単位キャッシュの再利用で行い、影響範囲の推定はしない（案A）

### 決定（2026-12-27、利用者の決定「おすすめで良いよ」= 案A。Issue #9、ADR-009を具体化し、`docs/diff-analysis.md`の影響範囲の章を置き換える）

- PRの差分解析は、headの完全な解析を、キャッシュ（ADR-009の`lcm-cache`）を使って行い、baseのスナップショットと`lcm compare`・`lcm gate --base`（ADR-033・ADR-036）で比べることとする。変更から影響する範囲を推定する仕組み（マクロ・include・シンボル・呼び出しの逆参照による影響範囲プランナー、`impact_kind`）は作らない。
  - 理由: キャッシュの再利用が、入力が同じなら結果も同じという性質だけで正しさを保てる。逆参照の推定は、見落とした依存の種類だけ黙って間違える。翻訳単位をまたぐ値（呼び出しグラフ、includeグラフ、`FAN_IN`、マクロの参照数、ヘッダーの一致判定）は、Rust側で毎回すべての翻訳単位の結果から作り直すので、差分の範囲を考えなくてよい。
- キャッシュの単位とキー（ADR-009のとおり、C ABIの1呼び出しの結果）:
  - `source` stage: キーは（ファイルのroot相対パス、内容のSHA-256、エンジン版、式の版の集合、結果のスキーマ版）。
  - `effective` stage: 2段で引く。
    - 1段目のキーは（正規化したコンパイルコマンド、主ファイルのroot相対パスと内容のSHA-256、エンジン版、式の版の集合、結果のスキーマ版）。
    - 1段目の下に、結果ごとの「読み取りの記録」を置く。記録は、エンジンがその翻訳単位でファイルシステムに問い合わせたすべてのパスと答え（存在したファイルは内容のSHA-256、存在しなかったものは「なし」、ディレクトリは「ディレクトリ」）。includeの探索で見つからなかった候補、`#include_next`、`__has_include`の問い合わせを含む。
    - 記録のすべての問い合わせが今のファイルシステムで同じ答えになるときだけヒットとする（ccacheのdirect modeと同じ考え方）。探索パスの前の方にヘッダーが追加されて解決先が変わる場合も、「なし」が変わるのでミスになる。
  - 正規化: `--root`の中のパスは、コマンドの中でも記録の中でもroot相対にする（baseとheadを別のディレクトリにチェックアウトしても再利用できる）。`--root`の外のパスは絶対パスのまま。コマンドの引数の順は変えない（意味が変わり得るため）。
  - エンジンは、コンパイルコマンドとファイル以外の入力（環境変数、現在時刻等）を解析に使わない。`__DATE__`・`__TIME__`・`__FILE__`等の値に結果が依存しないことを含め、この前提が破れる入力が見つかったら、その翻訳単位をキャッシュしない理由（`uncacheable`）として記録する。推定で再利用しない。
- 正しさの確かめ方（モード）。差分解析専用のコマンドは作らず、`lcm analyze`のオプションにする。
  - `fast`（既定）: キャッシュを使う。
  - `verified`（`--cache-verify`）: すべての翻訳単位を解析し直し、ヒットするはずだったエントリの結果と比べる。違えば`verification_mismatch`の診断を出して終了コード31とする。キャッシュの正しさを確かめる手段であり、PRのゲートでは使える。
  - `full`（`--no-cache`）: キャッシュを読みも書きもしない。
  - 3つのモードでスナップショットの値・可用性・解析診断は一致しなければならない（NFR-008）。
- 結果には、`source`と`effective`それぞれについて翻訳単位の`reused`・`reanalyzed`の件数、ミスの理由の件数（`not_found`、`probe_changed`、`cache_corrupt`、`cache_stale`、`uncacheable`）を出す。値ごとの`cache_status`は付けない。値はキャッシュの有無で同じであり、ADR-009の値ごとの証跡は数を増やすだけで何も証明しないため（ADR-009のこの点を改める）。
- CIの例（ADR-045）: キャッシュのディレクトリ（`--cache-dir`）をGitHub Actionsのキャッシュで保存・復元する手順を加える。
- 置き換えと作らないもの:
  - 差分入力のアダプター（unified diff、パッチファイル、format-patch、PRのAPI取得、変更ファイル一覧）は作らない。headのツリー全体がなければプリプロセッサの結果を確定できない（FR-023の「推定しない」）。Gitのチェックアウトを入力とする。
  - `analyze-diff`コマンド、影響範囲プランナー、`impact_kind`は作らない。`lcm compare`の行の`cache_status`（ADR-033で「常に`none`」として置いた列）は、値ごとのキャッシュ状態を持たないので、JSON・CSV・スキーマから消す（2つ目の実装で）。
  - 関数単位のキャッシュ、ASTのキャッシュ、リモートキャッシュは作らない（ADR-009のまま）。
  - `requirements.md`のFR-023・FR-025・FR-027・FR-028、`roadmap.md`のD1〜D4、`basic-design.md` §14、`diff-analysis.md`をこの決定に合わせて直す。
- 補足（2026-12-27、E28の質問への回答）:
  - `__FILE__`・`__BASE_FILE__`の展開は、綴られたパス（`--root`の中の絶対パスを含む）を値に持ち、`sizeof`や`_Static_assert`等を通して結果を変え得る。この翻訳単位は`uncacheable`にせず、記録に印（理由`absolute_path`）を付ける。3つ目のキャッシュは、印のある翻訳単位だけ、キーに`--root`とコンパイルコマンドの`directory`の絶対パスを加える（同じ場所にチェックアウトすれば再利用でき、場所が違えばミス。推定はしない）。`__COUNTER__`・`__LINE__`・`__FILE_NAME__`は入力のファイルとキーだけで決まるので印を付けない。`__TIMESTAMP__`は`__DATE__`・`__TIME__`と同じく`uncacheable`。
  - 環境変数: Clang 18のドライバーが前処理に効くように読む変数の固定の一覧（`SDKROOT`、`MACOSX_DEPLOYMENT_TARGET`、`IPHONEOS_DEPLOYMENT_TARGET`、`TVOS_DEPLOYMENT_TARGET`、`WATCHOS_DEPLOYMENT_TARGET`、`XROS_DEPLOYMENT_TARGET`、`DRIVERKIT_DEPLOYMENT_TARGET`、`SOURCE_DATE_EPOCH`）について、設定されているものの名前と値を記録に入れ、キャッシュは記録の他の答えと同じく一致を求める（`uncacheable`にはしない。値が同じなら結果も同じなので）。上の「エンジンはコンパイルコマンドとファイル以外の入力を使わない」は、この一覧を除いて、と読む。
  - シンボリックリンク: エンジンが実パスを問い合わせたパス（getRealPath）も記録し、答えは解決後のパス（`--root`の中ならroot相対）とする（答えの4つ目の種類）。
  - 主ファイルは、エンジンがClangに渡すバイト列のSHA-256で記録する。Clangがディレクトリを列挙した場合（LinuxのドライバーはGCCのインストールを探すときに必ず列挙する）は、列挙も問い合わせとして記録し、答えは項目名を並べ替えた一覧のSHA-256（答えの5つ目の種類`listing`。列挙できなければ「なし」）とする。項目の種類は入れない（中身や種類が効く場合は、その後の問い合わせとして別に記録される）。キャッシュは今の列挙が同じ答えのときだけヒットする（2026-12-27、E28のCIでLinuxの全翻訳単位が列挙を含むと分かり、最初の「`uncacheable`（理由`directory_listing`）」を改めた）。ドライバーの問い合わせ（ツールチェーンやSDKの探索）も記録に含める。
  - エンジンの結果に残る絶対パス（ヘッダーのパス、依存、診断のパス）は、3つ目のキャッシュで、キャッシュに置く前にroot相対へ直すか、読み出し時に今の`--root`で戻すかを決める（3つ目の決定事項）。
- 補足（2026-12-27、3つ目の前に決めたこと）: エンジンの`effective`の結果には、`--root`の中のファイルの絶対パス（ヘッダーのパス、依存、診断のパス）が入る。キャッシュに置いた結果を別の場所のチェックアウトで使うと、古い場所のパスを返してしまう。結果を書き換える層（root相対に直して置き、読むときに戻す）は作らず、`effective`の1段目のキーに`--root`とコンパイルコマンドの`directory`の絶対パスを常に入れる。コマンドの正規化（root相対への書き換え）もしない（書かれたままの引数を使う）。同じ場所でbaseとheadを順にチェックアウトするCIの例（ADR-045）と手元の作業では再利用でき、別の場所のチェックアウトでは解析し直す（推定はしない）。この形では`absolute_path`の印を使うものがないので、3つ目でエンジンの記録から印を外す（`__FILE__`の値の違いは、キーの絶対パスで区別される）。上の「正規化」「baseとheadを別のディレクトリにチェックアウトしても再利用できる」はこれで置き換える。`source` stageのキーは2つ目（C30）のまま。
- 補足（2026-12-28、C32の実装で決めた点）:
  - 記録の環境変数は、上の一覧の8つすべてを、名前と値（設定されていなければnull）で持つ。読み手が一覧を別に持つと、エンジンの一覧とずれたときに、設定が増えたのにヒットし得るため。記録だけを見て一致を確かめる。
  - `--cache-verify`の件数: ヒットするはずだった翻訳単位は`reused`に数える（エンジンはすべての翻訳単位で動く）。件数は`fast`と同じになり、`reused`と`reanalyzed`の和は常に翻訳単位の数。
  - `--cache-verify`は、最初の不一致で解析を打ち切る（終了コード31、`details`は`stage`・`path`・`build_profile_id`。スナップショットは保存しない）。不一致のエントリはエンジンの結果で置き換える。`--no-cache`との併用は`usage_error`（終了コード10）。
  - ミスの理由が複数あるとき: 受け入れた記録の結果が壊れていれば`cache_corrupt`、どの記録も受け入れられなければ`probe_changed`。`uncacheable`の翻訳単位は`uncacheable`だけに数える。
  - 記録が「なし」の問い合わせは、今そのパスに到達できないときだけ一致とする。存在するが読めないファイルはミスにする。
  - キャッシュの配置の版は`v2`（1つのキーの下に記録の違う結果を複数置くため）。古い配置は消さない。
- 実装の順:
  - 1つ目（エンジン）: 翻訳単位の読み取りの記録を、ABIの結果に加える。存在しないパスの問い合わせを含む。
  - 2つ目（CLI）: `lcm-cache`クレート、`source`のキャッシュ、管理（2 GiB・LRU・`--cache-dir`・`--cache-max-size`・`--no-cache`・`lcm cache info|verify|clean`）、統計。
  - 3つ目（CLI）: 2段の`effective`のキャッシュ、`--cache-verify`、CIの例。
  - 1つ目と2つ目は並行できる。

## ADR-057: モジュールの依存グラフと`CIRCULAR_DEPENDENCY_COUNT`（P2、`lcm report --group-by module`）

### 決定（2026-12-27。ロードマップP2「モジュール循環」と完了条件「関数・ファイル・モジュールの依存グラフを保存できる」。ADR-035・ADR-046・ADR-055の次）

- グラフ（構成ごと）: ノードはモジュール（ADR-040の`[[modules]]`。モジュールは互いに重ならない）。モジュールM1からM2（M1≠M2）への辺は、M1のファイルが、その構成で次のどれかを持つときに引く。
  - includeの辺で、行き先が解析したファイルでM2に属するもの（ADR-035）。
  - 呼び出しの`function`の辺で、呼び出し先の定義がM2のファイルにあるもの（ADR-046）。
  - `address`・`data`の参照で、参照先の種類が`file`で、そのファイルがM2に属するもの（ADR-055）。
  - `external`・`ambiguous`・`indirect`は辺にしない。どのモジュールにも属さないファイル（ADR-040の`module_unassigned_files`）の辺は使わない。
  - 辺は保存済みの表（includeグラフ、呼び出しの辺、参照）から`lcm report`が作る。スナップショットとSQLiteの形は変えない。
- `CIRCULAR_DEPENDENCY_COUNT`（`scope`は`I`、モジュールのグループ、構成ごと）: そのモジュールと同じ強連結成分にある、ほかのモジュールの数（循環がなければ0）。行の証跡として、同じ強連結成分のモジュールのIDを昇順に並べた配列`cycle_modules`と、そのモジュールから出る辺（行き先のモジュールID、辺の種類`include`・`call`・`address`・`data`の集合）を出す。
- 可用性: グラフを作る構成で、どれかのモジュールのファイルが、その構成で利用不可の理由で辺を欠き得るとき（そのファイルの`FUNCTION_COUNT`のEが`not_available`・`unknown`のうち`missing_build_profile`以外。例: `missing_header`）、その構成のすべてのモジュールの値を`unknown/incomplete_dependency_graph`とする（見落とした辺で循環が増え得るので、見つかった分を下限として出すことはしない）。`missing_build_profile`のファイルはその構成でコンパイルされないので、辺を持たないことが正しい。
- `lcm report`: この指標は`--group-by module`だけで出す。`file`・`directory`・`repository`・`function`・`macro`・`record`のグループは`unsupported_aggregation`（ディレクトリのグループは累積で重なるため、同じ規則のグラフにならない）。`--worst-profile`は最大値を取る。
- カタログ: `CIRCULAR_DEPENDENCY_COUNT`を`implemented`、scope `I`、構成必須true、集計はgraph-derived。`entity_kinds`は空（値はエンティティではなくモジュールのグループに付く）。カタログとレポートのスキーマがこの形を表せなければ、表せる形を決めて報告する。
- この決定に含めないもの: ディレクトリ・リポジトリのグループのグラフ、`INCLUDE_*`・`EXTERNAL_SYMBOL_COUNT`・`DATA_COUPLING`・`CONTROL_COUPLING`のグループへの集計（ADR-035・ADR-055のまま`unsupported_aggregation`）、`HEADER_COUPLING`・`MACRO_COUPLING`、関数の呼び出しグラフの循環（`RECURSIVE_CALL_COUNT`、P3）。

## ADR-058: 翻訳単位から見たヘッダーの関数の値（Issue #60、`--group-by translation-unit`）

### 決定（2026-12-27。要求「ヘッダーに由来するメトリクスは、物理ソース所有者単位と翻訳単位利用単位を区別する」。ADR-024の次）

- 物理ソース所有者の単位（今の形）はそのまま: ヘッダーの関数のEは、それをコンパイルした翻訳単位が一致すればその値、違えば`unknown/translation_unit_dependent`（ADR-024）。
- 翻訳単位から見た値を加える。構成ごとに、各関数について、それをコンパイルした翻訳単位（主ファイルのroot相対パス）の集合を保存する。ヘッダーの関数で翻訳単位によって値が違うもの（`translation_unit_dependent`になったもの）だけ、翻訳単位ごとの値（その翻訳単位で求めた関数のEの値一式。可用性と理由を含む）を保存する。値が一致する関数は、翻訳単位ごとの値を重ねて保存しない（その関数の値が、どの翻訳単位から見ても同じ値）。
- 保存: スナップショットの関数に、構成ごとの`translation_units`（翻訳単位のパスの昇順の配列）と、違う場合だけ`translation_unit_values`（翻訳単位ごとの値）を加える。SQLiteに同じ形の表を加える。版を上げる。
- `lcm report --group-by translation-unit`: グループは構成ごとの翻訳単位一つ（行は主ファイルのパスと構成）。グループに入るのは、その翻訳単位がコンパイルした関数（主ファイルの関数と、読んだヘッダーの関数）の、その翻訳単位から見た値（一致する関数はその値、違う関数はその翻訳単位の値）。関数のEのメトリクス（scope `E`・`D`、`entity_kinds`に`function`があるもの）だけを扱い、統計・欠損・`evidence`の規則は`function`の値の集計（ADR-021・ADR-040）と同じ。ファイル・マクロ定義・recordの値、S・P・Iのメトリクスは`unsupported_aggregation`（翻訳単位から見た形がまだない）。
- 構成のない解析（source-only）では、翻訳単位のグループは作らない（`--group-by translation-unit`は空のグループの一覧ではなく、構成がないことを示す`unsupported_aggregation`）。
- 補足（2026-12-27、E29の質問への回答）:
  - `PP_ACTIVE_BRANCH_COUNT`のヘッダーの関数の値は、翻訳単位の一致ではなく、どれかの翻訳単位が選んだアームの和集合から数える（ADR-027）。翻訳単位から見た値ではないので、`--group-by translation-unit`では`unsupported_aggregation`とする。
  - 関数をコンパイルした翻訳単位は、その関数のEが`not_applicable`でなかった翻訳単位（Eを出せなかった翻訳単位を含む）。主ファイルの関数はその翻訳単位だけ、`effective_only`の関数はそれを定義した翻訳単位。
  - 翻訳単位ごとの値は、翻訳単位の一致を判定する関数のEの値一式（ADR-024）。値が違うのはどの翻訳単位もEを出せたときだけなので、翻訳単位ごとの値はすべて`available`になる。
  - スナップショットでは、関数の`translation_units`に、コンパイルした構成ごとの（構成、翻訳単位の昇順の配列、違うときだけ翻訳単位ごとの値）を構成の順に並べる。SQLiteは、関数・構成・翻訳単位の表と、その行ごとの値の表（列は`metric_value`と同じ）の2つ。
  - グループの行の`entity`は`translation_unit`、`path`は主ファイルのパス。構成のない値（Sの値など）は入れない。
- この決定に含めないもの: 翻訳単位から見たファイル・マクロ定義の値、`lcm compare`・`lcm gate`での翻訳単位の値の扱い、ヘッダーの`static`関数の翻訳単位ごとの別エンティティ化。

## ADR-059: struct/unionの構成ごとの形の指標（E、ADR-054の次）

### 決定（2026-12-27。ADR-008のEの部分。型依存グラフとlayoutは次の決定）

- 対象: `record`エンティティ（ADR-054）のうち、その構成でClangが定義として読んだもの。ClangのRecordDeclの定義を、キーワードのspelling位置（ファイル、行、列）でエンティティに対応させる。マクロの置換リストの中に書かれた定義は、展開前のエンティティがないので対応させず、値を出さない。
- 可用性（構成ごと）: 定義のファイルをその構成のどの翻訳単位も読まなければ`not_available/missing_build_profile`。読んだ全翻訳単位で定義が除外されたアームにあれば`not_applicable`。読んだ翻訳単位のどれかでプリプロセスが完了しなければ、翻訳単位の順で最初の理由（ADR-024と同じ）。翻訳単位によって値が違えば`unknown/translation_unit_dependent`。
- 指標（`scope`は`E`、構成ごと）:
  - `TYPE_MEMBER_COUNT`（record）: 定義のFieldDeclの数。匿名の入れ子（Clangの暗黙のfield）は1、名前のないビットフィールドは数えない（Sと同じ規則）。
  - `TYPE_POINTER_INDIRECTION_MAX`（record）: memberの型（typedefをたどった正準型）を、外側からポインタと配列をたどったときのポインタの段数の最大（配列は透過、関数型で止める。`int **(*q)[2]`は3、関数ポインタは1）。memberがなければ0。
  - `TYPE_ARRAY_DIMENSION_MAX`（record）: memberの正準型の外側から続く配列の段数の最大（ポインタで止める。`int a[2][3]`は2、`int (*p)[3]`は0）。memberがなければ0。
  - `TYPE_NESTING_DEPTH`（record）: 1 + by-valueのmember（配列の要素を含む）のrecord型の`TYPE_NESTING_DEPTH`の最大。record型のmemberがなければ1。ポインタはたどらない。member の型の定義が解析対象の外（システムヘッダー等）でも、Clangの定義から求める。
  - `RECORD_TYPE_COUNT`（file）: その構成で定義として読んだ、そのファイルの`record`エンティティの数。可用性はファイルの`FUNCTION_COUNT`のEと同じ。
- SとEの違い（D）は作らない（recordの複雑度ではないため）。
- カタログ: 5指標のscopeに`E`を加える（`TYPE_NESTING_DEPTH`は`E`だけ）。集計はADR-054と同じ分類（`TYPE_NESTING_DEPTH`はextrema）。
- この決定に含めないもの: 型依存グラフ（`TYPE_FAN_IN`・`TYPE_FAN_OUT`・`TYPE_CYCLE_COUNT`）、typedef aliasの記録、`clang_record_layout`証跡、`BIT_FIELD_COUNT`、マクロの中に書かれた定義のエンティティ化。

## ADR-060: ヘッダー結合とマクロ結合（`HEADER_COUPLING`、`MACRO_COUPLING`、P2）

### 決定（2026-12-27。ロードマップP2「ヘッダー結合、マクロ結合」。ADR-055の次）

- `HEADER_COUPLING`（`scope`は`I`、`file`、構成ごと）: その構成の翻訳単位のうち、プリプロセスでこのファイルを読んだもの（このファイルが主ファイルである翻訳単位を除く）の数。ヘッダーを変えたときに解析し直しが要る翻訳単位の数（変更の影響の広さ）にあたる。主ファイルとしてだけ使われる`.c`は0。
  - 可用性: ADR-035の`INCLUDE_FAN_IN`と同じ。ファイルをその構成のどの翻訳単位も読まなければ`not_available/missing_build_profile`（ファイルの値の共通の規則で、ほかの翻訳単位の失敗より先に見る）。それ以外で、その構成の翻訳単位がどれか失敗していれば、読むはずだったファイルを読まずに終わり得るので、翻訳単位の順で最初の失敗の理由で利用不可（新しい理由は作らない）。
    - 補足（2026-12-28、E30のレビュー）: 最初の版はこの2つの順が逆で、読まれていないファイルの値が`INCLUDE_FAN_IN`と違う理由になっていた。同じ行に並ぶ兄弟の指標で理由が食い違わないよう、`INCLUDE_FAN_IN`の順に揃えた。
- `MACRO_COUPLING`（`scope`は`I`、`file`、構成ごと）: このファイルに書かれた位置（呼び出しの名前トークンの位置）で展開されたマクロのうち、定義が別の解析したファイルにあるもの（ADR-026のマクロ定義エンティティ）の、定義のファイルの異なる数。`-D`・組み込み・`--root`の外のマクロは数えない（ADR-026でエンティティでないため）。数え方の元はADR-026の`M_REFERENCE_COUNT`の参照位置の集合で、`#if`/`#elif`の式の中の展開を含む。
  - 可用性: そのファイル・構成の`FUNCTION_COUNT`のEと同じ（ADR-041）。ヘッダーで、読んだ翻訳単位によって結合先のファイルの集合が違えば`unknown/translation_unit_dependent`（ADR-024）。
- カタログ: 説明文を上の定義に置き換える（「共通ヘッダー依存数」「共通マクロ参照数」は、ファイル同士の組の値に読めるため使わない）。2指標を`implemented`、scope `I`（`MACRO_COUPLING`のカタログのscope `M`は外す。値の面は`I`）、entity `file`、構成必須true、集計はgraph-derived。`lcm report`は`--group-by file`の行だけを出し、ほかのグループは`unsupported_aggregation`（ADR-055と同じ）。
- 保存: 新しい表は作らない。`HEADER_COUPLING`はincludeグラフ（ADR-035）と翻訳単位の読み取りから、`MACRO_COUPLING`はマクロ定義の参照位置から、解析の中で求めて値だけを保存する。
- この決定に含めないもの: モジュールのグラフ（ADR-057）へのマクロの辺の追加、ヘッダーを読んだ翻訳単位の一覧の保存（数だけ）、`PP_VARIANT_COUNT`。

## ADR-061: 終了地点数（`EXIT_POINT_COUNT`、P2）

### 決定（2026-12-27。ロードマップP2。ADR-043で「実効終了地点の定義は別に決める」とした残り）

- `EXIT_POINT_COUNT`（関数、構成ごと）: 制御が関数を出る地点（呼び出し元へ戻る地点と、戻らない呼び出しで制御を手放す地点）の数。構成の展開後のASTで、次の和とする。
  1. `ReturnStmt`の数（マクロの展開から来たものも数える。ADR-043の`CONTINUATION_COUNT`のEと同じ数え方）。
  2. 呼び先が戻らない関数呼び出し（`CallExpr`で、呼び先の宣言がClangの`FunctionDecl::isNoReturn()`、または呼び先の式の関数型が`noreturn`のもの。`_Noreturn`・`__attribute__((noreturn))`・`exit`・`abort`・`longjmp`など、システムヘッダーの宣言も含む）の数。`sizeof`・`_Alignof`・`typeof`など評価されない式の中の呼び出しは数えない。
  3. 本体の終わり（閉じ括弧）まで落ちて戻る経路があれば1。Clang 18のCFG（`CFG::buildCFG`、既定の`BuildOptions`）で、出口ブロックの先行ブロックのうち入口から到達でき、`return`でも戻らない呼び出しでも終わらないものがあれば1とする。
  - `break`・`continue`・`goto`は関数を出ないので数えない（それらは`CONTINUATION_COUNT`）。到達できない`return`や戻らない呼び出しも数える（1と2は書かれたものの数で、到達できるかを見るのは3だけ）。
  - 可用性: 同じ関数・構成の`E_COMPLEXITY`と同じ。ヘッダーの関数は他のEの関数値と同じく翻訳単位の一致（ADR-024）による。
- カタログ: scopeを`S`から`E`に変え、`build_profile_required`をtrue、`implemented`にする。説明文を上の定義に置き換える（「return、break等を含む」は`break`を数えないので外す）。Sは作らない（戻らない呼び出しと本体の終わりへの到達は展開前の字句では決まらないため）。集計はfunction distributionのまま。
- 保存: 新しい表は作らない。関数のEの値として保存する。
- 補足（2026-12-28、S23の実装から）:
  - 評価されない式には、`sizeof`などのほか、`_Generic`の制御式と選ばれない枝、`__builtin_choose_expr`の選ばれない側を含める（どれも評価されないため、`return`も呼び出しも数えない）。
  - 関数のCFGが作れなければ、エンジンの失敗とする（新しい理由も0も作らない）。lwIP・FreeRTOSでは起きない。
  - CFGのために`clangAnalysis`を明示してリンクする（`clangSema`の閉包に元から入っていて、配布物の依存は変わらない。`docs/license-audit.md`の一覧に加えた）。
- この決定に含めないもの: `setjmp`から二度戻る経路、シグナル、`noreturn`でない関数の中で常に`exit`する関数の推論（宣言の属性だけを見る）、マクロ定義への帰属（`M_CONTINUATION_CONTRIBUTION`のような寄与の指標）、Sの値。

## ADR-062: 型依存グラフ（`TYPE_FAN_OUT`、`TYPE_FAN_IN`、`TYPE_CYCLE_COUNT`、P2）

### 決定（2026-12-28。ロードマップP2「型依存」。ADR-054・ADR-059のrecordエンティティの次）

- グラフ（構成ごと）: ノードはrecordエンティティ（ADR-054、解析したファイルに書かれたstruct/unionの定義）。record Rからrecord Tへの辺は、その構成で、Rのmember（ADR-059で数える`FieldDecl`。匿名の入れ子のmemberを含む）の型が、正準型にして外側から配列とポインタをたどった先でTの定義になるときに引く。
  - 関数型で止める（関数ポインタの引数・戻り値の型は辺にしない。ADR-059のポインタの段数と同じ止め方）。辺の種類（値で持つか、ポインタで持つか）は、どの値も使わないので求めない。
  - 行き先は、その翻訳単位でClangがTの定義を持ち（`RecordDecl::getDefinition()`）、その定義がrecordエンティティ（root内の解析したファイル、ADR-059と同じ位置の対応）であるもの。root外の型（システムヘッダーなど）と、定義の見えない型（不透明なポインタ`struct handle *`で、その翻訳単位に定義がないもの）は辺にしない。Cのタグは翻訳単位をまたいで名前で同じとは限らないため、名前で結ばない。
  - 自分への辺（`struct node { struct node *next; }`）も辺とする。
- `TYPE_FAN_OUT`（record、構成ごと、`scope`は`I`）: Rから出る辺の行き先のrecordの異なる数（自分を含む、種類は問わない）。値を決める翻訳単位と可用性は同じrecordの`TYPE_MEMBER_COUNT`のE（ADR-059）と同じ。ヘッダーのrecordで、読んだ翻訳単位によって行き先の集合が違えば`unknown/translation_unit_dependent`。
- `TYPE_FAN_IN`（record、構成ごと、`scope`は`I`）: その構成のグラフで、Rへの辺を持つ、R以外のrecordの異なる数。
- `TYPE_CYCLE_COUNT`（file、構成ごと、`scope`は`I`）: その構成のグラフで、このファイルに定義のあるrecordを含む強連結成分のうち、2つ以上のrecordからなるものの数と、このファイルのrecordで自分への辺を持ち、ほかのrecordと強連結成分をなさないものの数の和。
- グラフを使う値（`TYPE_FAN_IN`・`TYPE_CYCLE_COUNT`）の可用性: その構成で、どれかのrecordの`TYPE_FAN_OUT`が`not_available`・`unknown`（`missing_build_profile`と`not_applicable`を除く）のとき、辺を見落とし得るので、その構成のすべての値を`unknown/incomplete_dependency_graph`とする（ADR-057と同じ。見つかった分を下限として出さない）。それ以外で、そのrecordのEが`missing_build_profile`・`not_applicable`ならその理由（`TYPE_CYCLE_COUNT`は、ファイルの`RECORD_TYPE_COUNT`のEがそうならその理由）。
- カタログ: 3指標を`implemented`、scope `I`、構成必須true、`TYPE_FAN_OUT`・`TYPE_FAN_IN`はentity `record`、`TYPE_CYCLE_COUNT`はentity `file`、集計はgraph-derived。説明文を上の定義に置き換える。
- `lcm report`: `TYPE_CYCLE_COUNT`は`--group-by file`の行だけ（ADR-055と同じ）。`TYPE_FAN_OUT`・`TYPE_FAN_IN`はどのグループでも`unsupported_aggregation`（recordの値はスナップショットと`lcm gate`で見る）。
- 保存: 新しい表は作らない。値だけを保存し、辺は保存しない。
- 補足（2026-12-28、E32の質問への回答）:
  - エンジンの結果には、recordごとに行き先（解析したファイルとキーワードの位置）の集合だけを出す。辺の種類は出さない（使う指標ができたときに足す）。
  - `TYPE_CYCLE_COUNT`は、`incomplete_dependency_graph`の判定の後、そのファイル・構成の`RECORD_TYPE_COUNT`のEが利用不可なら、理由を問わずその理由で利用不可とする（同じファイルの`RECORD_TYPE_COUNT`と食い違わないため。recordのないファイルの翻訳単位が失敗した場合を含む）。
  - 行き先の対応はADR-059と同じキーワードのspelling位置で行い、マクロの中に書かれた定義（エンティティがない）は辺にしない。匿名の入れ子の暗黙のfieldは外側から匿名のrecordへの辺とし、宣言子のないタグ付きの入れ子はfieldがないので辺にしない。
- 補足（2026-12-28、E32の実測から。行き先の一致の規則を改める）: 最初の版の「読んだ翻訳単位によって行き先の集合が違えば`translation_unit_dependent`」は、定義が見えるかどうかの違い（Cの不透明なハンドル）を型の違いとして扱っていた。FreeRTOSの`typedef struct tskTaskControlBlock * TaskHandle_t;`は定義が`tasks.c`にしかなく、lwIPの`altcp_pcb`の`fns`は`altcp_priv.h`を読む翻訳単位でだけ定義が見える。このためヘッダーのrecordの行き先が翻訳単位で食い違い、グラフ全体が`incomplete_dependency_graph`になって、`TYPE_FAN_IN`・`TYPE_CYCLE_COUNT`が実際のプロジェクトで出なかった。次のとおりに改める。
  - エンジンの結果は、recordごとではなくmemberごとに行き先を出す（memberは宣言子の名前のspelling位置、匿名の入れ子の暗黙のfieldは入れ子のrecordのキーワードの位置で表す）。その翻訳単位で定義が見えないmemberは行き先なし。
  - ヘッダーのrecordの行き先は、読んだ翻訳単位ごとのmemberの行き先の和集合とする。定義が見えない翻訳単位は、その辺を否定しない（見えないだけ）。
  - 同じmemberが、翻訳単位によって別のrecordエンティティに解決されるとき（同じタグで別の定義が見える）だけ、そのrecordの`TYPE_FAN_OUT`を`unknown/translation_unit_dependent`とする。recordの形（ADR-059の4値）が翻訳単位で違うときは、ADR-059のとおり`TYPE_FAN_OUT`も同じ理由で利用不可（可用性は`TYPE_MEMBER_COUNT`のEと同じ）。
  - グラフを使う値の`incomplete_dependency_graph`の規則（どれかのrecordの`TYPE_FAN_OUT`が`missing_build_profile`・`not_applicable`以外で利用不可なら、構成のすべて）は変えない。
- 補足（2026-12-28、E32のWindowsの結果から）: WindowsのターゲットではClangのMicrosoft拡張が既定で有効で、宣言子のないタグ付きの入れ子のstruct/unionも匿名のmember（`FieldDecl`）になる。Eはその構成のClangのASTから求めるので、Windowsの構成ではそのmemberを`TYPE_MEMBER_COUNT`のEに1と数え、外側から入れ子への辺も引く（上の補足の「宣言子のないタグ付きの入れ子は辺にしない」はそれ以外のターゲットの場合）。Sはターゲットを見ないので変わらない（ADR-054）。
- 補足（2026-12-28、E32の改訂で決めた2点）:
  - memberの名前が解析しないファイル（システムヘッダーなど）のマクロ本体に書かれ、spelling位置が解析したファイルにないときは、そのマクロを展開した位置（解析したファイルの中）をmemberの位置とする。spelling位置が解析したファイルにあれば常にそれを使う。1つの展開が複数のmemberを出すと位置が重なるので、「別のrecordエンティティに解決される」は、2つの翻訳単位の解決先の集合のどちらも、もう一方に含まれないときとする（名前のあるmemberは解決先が1つなので、解決先が違うときと同じ）。
  - 翻訳単位がmemberをエンティティでない定義（除外したファイルやマクロの中の定義）に解決するときは、定義が見えない翻訳単位と同じく、ほかの翻訳単位の辺を否定せず、食い違いの比較にも入れない。
  - スナップショットのスキーマ版は22とする（ADR-057の実装が理由`incomplete_dependency_graph`をスキーマに足したときに上げ忘れた分を含む）。
- この決定に含めないもの: 辺の保存とグループのグラフ（ディレクトリ・モジュール）、辺の種類と種類ごとの値（値で持つものだけのファンアウトなど）、typedef・enumのノード、不透明な型を名前で結ぶこと、関数の引数・戻り値・ローカル変数の型の依存。

## ADR-063: 観測したプリプロセッサのバリアント数（`PP_VARIANT_COUNT`、P2）

### 決定（2026-12-28。カタログP2の残り。カタログの「定義集合から生成可能な有効バリアント数」を、観測できる形に決める）

- 「生成可能なすべてのバリアント」は作らない。条件の間の相関（`#if A`と`#if !A`、構成の外のマクロの値の範囲）を知らずに数えると、アームの組合せの数（指数的）になり、実際に作られる形と関係のない数になるため。カタログの集計区分（distinct set: 条件ベクトルのdistinct計数）に合わせ、構成の中で実際にコンパイルされた形の数とする。
- `PP_VARIANT_COUNT`（file、構成ごと、`scope`は`E`。構成ごとのプリプロセッサの値の`scope`はADR-027の補足と同じく`E`）: その構成でファイルを読んだ翻訳単位ごとに、そのファイルの条件グループで選ばれたアームの集合（ADR-027の`PP_ACTIVE_BRANCH_COUNT`が和集合を取る前の、翻訳単位ごとの集合。アームの開始ディレクティブの物理位置で表す）を作り、その異なる集合の数。
  - 翻訳単位の中で同じファイルを何度読んでも、その翻訳単位の集合は読んだ回すべての和集合とする（ADR-027と同じ単位）。include guardのアームはどの翻訳単位でも最初の読み込みで選ばれるので、値を変えない。
  - 条件グループのないファイル、または1つの翻訳単位だけが読むファイル（主ファイルとしてだけ使われる`.c`など）は1。値が2以上のヘッダーは、同じ構成の中で翻訳単位によって違う形にコンパイルされている（`translation_unit_dependent`の原因の手がかり）。
  - 可用性: `PP_ACTIVE_BRANCH_COUNT`と同じ（どの翻訳単位も読まなければ`not_available/missing_build_profile`、読んだ翻訳単位のどれかのプリプロセスが完了しなければ、翻訳単位の順で最初の理由）。
- カタログ: `implemented`、scopeを`E`だけ、entity `file`、構成必須true。説明文を上の定義に置き換える。集計区分はdistinct setのままとし、`lcm report`は`--group-by file`の行だけを出し、ほかのグループは`unsupported_aggregation`（グループの値には翻訳単位ごとの集合が要るが、保存しないため）。
- 保存: 新しい表は作らない。値だけを保存し、翻訳単位ごとの集合は保存しない。
- この決定に含めないもの: 構成のない（`P`の）生成可能なバリアント数、関数の値、同じ翻訳単位の中での読み込みごとの区別（X-macroのように同じヘッダーを定義を変えて何度も読む形）、構成をまたいだ異なる集合の数、どのアームが翻訳単位で違うかの証跡。

## ADR-064: ビット演算・ビットフィールド・固定幅型（`BITWISE_EXPRESSION_COUNT`、`BIT_FIELD_COUNT`、`FIXED_WIDTH_TYPE_RATIO`、P3の最初）

### 決定（2026-12-28。ロードマップP3「volatile・レジスタ・ビットフィールド・ビット演算」「固定幅型比率」のうち、ASTだけで決まる3つ。volatile・レジスタ（MMIO）・ISRは、ソース位置の列挙と判定根拠の記録（P3の完了条件）が要るので別に決める）

- 3つとも構成ごとに展開後のASTから求める（カタログのscope `EMB`は分類で、値のscopeは`E`）。マクロの展開から来たものも数える。`sizeof`・`_Alignof`・`typeof`の中など評価しない式は数えない（ADR-044と同じ）。可用性は、関数の値は同じ関数・構成の`E_COMPLEXITY`、recordの値は同じrecordの`TYPE_MEMBER_COUNT`のE（ADR-059）、ファイルの値は`FUNCTION_COUNT`のEと同じ。ヘッダーはADR-024のまとめ方。Sは作らない（`&`がアドレス取得かビット積か、型がtypedefの先で何かを字句では決められないため）。
- `BITWISE_EXPRESSION_COUNT`（関数）: 関数本体の二項`&`・`|`・`^`・`<<`・`>>`、複合代入`&=`・`|=`・`^=`・`<<=`・`>>=`、単項`~`の数（ADR-044の`STATE_MUTATION_COUNT`と同じ木）。論理演算子`&&`・`||`・`!`とアドレス取得の単項`&`は数えない。集計はunique-source additive（カタログのまま。ファイルの値は作らず、関数の値をグループで足す）。
- `BIT_FIELD_COUNT`（record）: その構成でClangが読んだ定義の、ビットフィールドの`FieldDecl`の数。名前のないビットフィールド（`unsigned : 3;`、`: 0`）も配置を決める宣言なので数える（`TYPE_MEMBER_COUNT`が数えないものも含む）。匿名の入れ子の中のビットフィールドは入れ子のrecordに属する。
- `FIXED_WIDTH_TYPE_RATIO`（file）: そのファイルに書かれた整数型の宣言のうち、固定幅型の宣言の割合。
  - 宣言: そのファイルに書かれた（位置のexpansion locationがそのファイルにある）変数（ファイルスコープ・ブロックスコープ・`extern`）、関数の仮引数（定義と宣言の両方）、構造体・共用体のmember。typedefの宣言と関数の戻り値の型は数えない。配列は要素の型で見る。ポインタは整数ではない。
  - 整数型の宣言: 型の正準型が`_Bool`以外の組み込み整数型（`char`の3種を含む）のもの。enumの型は含めない。
  - 固定幅型の宣言: そのうち、書かれた型からtypedefの連鎖をたどる途中に`int8_t`・`int16_t`・`int32_t`・`int64_t`・`uint8_t`・`uint16_t`・`uint32_t`・`uint64_t`のどれかの名前があるもの（`typedef uint32_t u32;`の`u32`は固定幅、`typedef unsigned int u32;`は固定幅でない）。
  - 値 = 固定幅型の宣言の数 / 整数型の宣言の数。整数型の宣言が0なら`not_applicable`。集計はカタログのまま（ratio）。
- カタログ: 3指標を`implemented`、scope `E`、構成必須true、entityは順に`function`・`record`・`file`。説明文を上の定義に置き換える。
- 保存: 新しい表は作らない。
- この決定に含めないもの: `VOLATILE_ACCESS_COUNT`・`REGISTER_ACCESS_COUNT`・ISR（次の決定）、ビットフィールドへのアクセスの数、`int_leastN_t`・`int_fastN_t`・`intptr_t`・`size_t`の扱い、Sの値、マクロごとの寄与。
- 補足（2026-12-28、S25の実装で決めた点）:
  - 宣言の型は書かれた型で見る。配列の仮引数`uint8_t p[2]`は要素の型`uint8_t`で見る（調整後のポインタではない）。
  - 仮引数は関数の宣言・定義の仮引数だけを数える。関数ポインタの型やtypedefの中の仮引数は数えない。名前のない仮引数（`f(int);`）は数える。
  - memberは`TYPE_MEMBER_COUNT`と同じ規則で数える（名前のないビットフィールドは数えない）。
  - 1つの翻訳単位がガードのないヘッダーを複数回読んだときは、（位置、固定幅か）ごとに、最も多く持つ読み込みの個数で数える（二重に数えない。マクロの1つの展開が複数の宣言を作ると位置が重なるので、個数で見る）。
  - マクロの引数から作られた宣言（`DECLARE(uint32_t, mm)`）は、位置のexpansion locationのファイル（使った側）で数える。

## ADR-065: volatileアクセスとレジスタ（MMIO）アクセス（`VOLATILE_ACCESS_COUNT`、`REGISTER_ACCESS_COUNT`、P3）

### 決定（2026-12-28。ロードマップP3「volatile・レジスタ」と完了条件「volatile/MMIOアクセスをソース位置で列挙できる」）

- 2つとも構成ごとに展開後のASTから求める（カタログのscope `EMB`は分類で、値のscopeは`E`。entityは`function`）。関数本体の評価される式（ADR-044と同じ木。`sizeof`・`_Alignof`・`typeof`の中など評価しない式は除き、文式の中は含む）を見る。マクロの展開から来たものも数える。Sは作らない（型と定数の値を字句では決められないため）。
- アクセス: 次の3種類を、それぞれ1つと数える。
  - 読み出し（`read`）: glvalueから値を読む変換（Clangの`ImplicitCastExpr`で`CK_LValueToRValue`）。
  - 書き込み（`write`）: 単純代入`=`の左辺。
  - 読み書き（`read_write`）: 複合代入（`+=`、`|=`など）の左辺と、`++`・`--`の対象。演算子1つで1アクセスとし、読み出しとは別に数えない（Clangの木に読み出しの変換が現れないため、二重に数えることもない）。
  - アクセスされる式（上の変換・代入・増減の対象のglvalue）を、そのアクセスの「対象」と呼ぶ。
- `VOLATILE_ACCESS_COUNT`: 対象の型がvolatile修飾されているアクセスの数（volatileな構造体のmemberは、Clangがmemberの型にvolatileを付けるので含まれる）。
- `REGISTER_ACCESS_COUNT`: 対象が固定アドレスにあるアクセスの数。volatileかどうかは問わない。固定アドレスは次のとおり判定する。
  - 対象から、member参照（`.`はその左辺へ、`->`はその左辺のポインタへ）、配列の添字（ポインタまたは配列の側へ）、単項`*`（その被演算子へ）をたどり、括弧とキャストを外す。たどった先が整数の定数式（`isIntegerConstantExpr`。マクロで書いた`GPIOA_BASE + 0x10`などの定数の演算を含む）なら固定アドレスとする。CMSISの`((GPIO_TypeDef *) GPIOA_BASE)->ODR`、`*(volatile uint32_t *)0x40021000`、`((volatile uint32_t *)0x4000)[i]`が当たる。アドレス0も例外にしない。
  - ポインタの変数・memberに入れた固定アドレスを通したアクセス（`volatile uint32_t *reg = (...)0x4000; *reg = 1;`）は、値の流れを追わないので数えない。リンカスクリプトやセクション属性、コンパイラ固有の配置（`@ 0x4000`など）で置いた変数も数えない。プロジェクト固有のレジスタ定義の登録は、この決定に含めない（品質プロファイルで注入する。Issue #78）。
- 可用性は同じ関数・構成の`E_COMPLEXITY`と同じ。ヘッダーの関数はADR-024のまとめ方で、一致の判定には2つの値と下の列挙を使う（列挙が食い違えば、値が同じでも`unknown/translation_unit_dependent`）。集計はカタログのまま（unique-source additive。ファイルの値は作らず、関数の値をグループで足す）。
- 列挙（完了条件）: volatileアクセスかレジスタアクセスであるものを、関数・構成ごとに記録する。どちらでもないアクセスは記録しない。
  - 1件は（構成、位置、種類（`read`・`write`・`read_write`）、`volatile`（真偽）、`register`（真偽）、`macro`、数）。位置・種類・2つの真偽・`macro`が同じものは1件にまとめて数を持つ（マクロの1つの展開が複数のアクセスを作ると位置が重なるため）。
  - 位置は対象の式の開始位置のexpansion location（行、列）で、関数のファイルの中にある。関数本体の中の`#include`から来たアクセスは、関数のファイルにあるその`#include`ディレクティブの位置とする。
  - `macro`は、対象の式がマクロの展開から来たとき、関数のファイルに書かれた最も外側のマクロの名前（ソース位置へのたどり。原則4）。展開から来なければnull。
  - スナップショットのJSONでは関数の`accesses`（構成ID、行、列、種類、`volatile`、`register`、`macro`の順に並べる）。SQLiteには新しい表を1つ作り、同じ形で保存して読み戻せるようにする（ADR-017）。ヘッダーの関数の列挙は、値が利用可能な構成のものだけを持つ。
- カタログ: 2指標を`implemented`、scope `E`、構成必須true、entity `function`。説明文を上の定義に置き換える。
- 版: エンジンの結果、スナップショットのスキーマ、SQLiteのスキーマを上げる。
- 補足（2026-12-28、E33の実装とレビューから）:
  - 固定アドレスの判定でたどる式に、ポインタの加減算（`+`・`-`で型がポインタのもの）を加え、ポインタの側の被演算子へ進む。`*((volatile uint32_t *)0x4000 + 1)`と`((volatile uint32_t *)0x4000)[1]`は同じ番地なので、添字と同じに扱う（添字と同じく、もう一方の被演算子が定数かどうかは問わない）。
  - 括弧とキャストは、暗黙・明示とも外す（`IgnoreParenCasts`）。`p->x`の`p`の読み出しの変換も外れるので、ポインタ変数で止まり、固定アドレスにならない。
  - 関数本体の中の`#include`から来たアクセスの位置は、そのディレクティブの`#`の位置（ADR-035のincludeの位置と同じ）。`macro`は最も外側の展開の名前とし、その展開がincludeされたファイルに書かれていても同じ（何のアクセスかを残すため）。
  - JSONでは位置を`position: [行, 列]`（ADR-035の`includes`と同じ形）、種類を`read`・`write`・`read_write`とする。
  - 2つの値と列挙は、エンジンの結果では関数の`effective`の中に置き、ADR-024の一致の判定に他のEの値と一緒に入れる。
  - ビットフィールドのmemberへのアクセスも、ほかのmemberと同じに数える。`effective_only`の関数も、他のEの値と同じく2つの値と列挙を持つ。
- この決定に含めないもの: ISR（次の決定）、ポインタの値の流れの追跡、リンカやコンパイラ固有の配置で置いた変数、プロジェクト固有のレジスタ定義、関数の外（ファイルスコープの初期化子）のアクセス、ビットフィールドへのアクセスの数、`lcm report`での列挙の表示。

## ADR-066: 再帰呼び出し数（`RECURSIVE_CALL_COUNT`、P3）

### 決定（2026-12-28。ロードマップP3「再帰」。ADR-046の呼び出しグラフから求める）

- グラフ（構成ごと）: ノードはADR-046の解析した関数のレコード、辺は`function`の辺（数つき）。`external`・`indirect`の辺はグラフに入れない（関数ポインタを通した再帰とライブラリからのコールバックは見ない。ADR-046のとおり推定しない）。
- `RECURSIVE_CALL_COUNT`（関数、構成ごと、`scope`は`I`）: その関数から、同じ強連結成分の関数（自分を含む）への`function`の辺の数の和（呼び出し箇所の数）。直接再帰（自分の呼び出し）と間接再帰（成分の中のほかの関数の呼び出し）を含む。成分に入らない関数は0。
- 可用性はこの順で決める。
  1. その関数・構成の`E_COMPLEXITY`が利用不可なら、その可用性と理由（`unknown/translation_unit_dependent`・`unknown/unresolved_effective_structure`も含む。辺の数がその値と同じ翻訳単位の結果から来るため）。
  2. その構成のどれかの翻訳単位の解析が完全でなければ、辺を見落とし得るので`unknown/incomplete_call_graph`（ADR-046の外部リンケージの`FAN_IN`と同じ条件）。
  3. `ambiguous`の辺を、その名前のすべての定義への辺としてグラフに足して同じ値を求め、値が変われば`unknown/ambiguous_call_target`（曖昧な呼び出しが、その関数を通る閉路を作り得るとき）。変わらなければ利用可能。
- カタログ: `implemented`、scope `I`、構成必須true、entity `function`。集計は`FAN_IN`・`FAN_OUT`と同じfunction distributionに改める（関数ごとの値で、グループのグラフを作り直す必要がないため）。説明文を上の定義に置き換える。
- 保存: 新しい表は作らない（辺はADR-046の表にある）。
- この決定に含めないもの: 関数ポインタを通した再帰、再帰の深さ・実行可能性（`RECURSIVE_CALL_FEASIBLE`、P4）、閉路の一覧の出力、ファイル・グループの値。

## ADR-067: heap APIとブロッキングAPIの呼び出し数（`HEAP_API_COUNT`、`BLOCKING_CALL_COUNT`、P3）

### 決定（2026-12-28。ロードマップP3「heap、再帰、ブロッキングAPI」の残り2つ。ADR-046の呼び出しの辺から求める）

- 2つとも関数の値（構成ごと、`scope`は`I`、entity `function`）。その関数のADR-046の辺のうち、呼び出し先の名前（`function`・`external`・`ambiguous`の辺の名前。`function`はClangの名前）が一覧にあるものの数（呼び出し箇所の数）の和。`indirect`（関数ポインタ）は数えない（推定しない）。マクロの展開から来た呼び出しは、展開後の名前で数える（`mem_malloc`がマクロで`malloc`になるなら`malloc`）。名前だけで見るので、プロジェクトが同じ名前の関数を定義していても数える。
- 一覧:
  - heap: 標準の`malloc`・`calloc`・`realloc`・`free`・`aligned_alloc`に、`lcm.toml`の`[embedded]`の`heap_apis`（名前の配列）を加えたもの。
  - ブロッキング: `lcm.toml`の`[embedded]`の`blocking_apis`（名前の配列）だけ。既定の一覧は持たない（何がブロッキングかはRTOSとプロジェクトで決まるため）。
  - 名前はCの識別子でなければ`invalid_config`（終了コード10）。`[embedded]`のほかのキーは、ADR-023のとおり拒否する。設定ファイルの内容はスナップショットにSHA-256で記録されている（ADR-023）ので、一覧の違いはそこで分かる。
- 可用性は同じ関数・構成の`FAN_OUT`と同じ（`E_COMPLEXITY`のとおり。その関数の辺はその関数の結果だけで決まるので、呼び出しグラフの完全性は問わない）。`BLOCKING_CALL_COUNT`は、`blocking_apis`がない（キーがない）とき、すべての関数で`not_available/missing_api_list`（新しい理由。一覧のないものを0で埋めない）。空の配列は一覧として扱い、値は0。
- カタログ: 2指標を`implemented`、scope `I`、構成必須true、entity `function`、集計はカタログのまま（unique-source additive。関数の値をグループで足す）。説明文を上の定義に置き換える。`lcm.toml.example`に`[embedded]`を足す。
- 保存: 新しい表は作らない（辺はADR-046の表にある）。版: スナップショットのスキーマを上げる（理由の追加）。
- 補足（2026-12-28、S27の質問への回答）: `not_available/missing_api_list`の値は、ADR-006の必須範囲の外とする（`missing_build_profile`と同じ扱い）。値は理由つきでそのまま出力するが、スナップショットの`status`と`--require-complete`の未完了には数えない。必須範囲は利用者が解析させたもの（ファイル・構成・metric）であり、一覧を登録していないプロジェクトにとって`BLOCKING_CALL_COUNT`は求めた範囲に入らないため。解析の不足（ヘッダーの欠落など）とは違う。一覧を登録すれば、その値は必須範囲に入る。
- 補足（2026-12-29、Issue #84。利用者の決定）: プログラムの作りで決まり、どの入力を足しても値にならない`unknown`も、ADR-006の必須範囲の外とする: `recursive_call_path`、`indirect_call_path`（ADR-075）、`unbounded_dynamic_stack`（ADR-074）、`external_call_path`（ADR-078）。値は理由つきでそのまま出力するが、スナップショットの`status`と`--require-complete`の未完了には数えない。`--require-complete`は解析が得られたはずのものを欠いたかを示すもので、再帰や関数ポインタを持つプロジェクトを常に落とすためのものではないため。`translation_unit_dependent`・`ambiguous_call_target`はこれまでどおり範囲に入る（見直さない）。ADR-074の補足の「`unbounded_dynamic_stack`（unknown）は範囲に入る」はこれで置き換える。
- 補足（2026-12-28、S27の実装から。可用性の順）: 値が数にならない関数（`E_COMPLEXITY`が利用不可。`missing_build_profile`、`unresolved_effective_structure`など）は、`blocking_apis`がなくても`E_COMPLEXITY`の可用性と理由を返す（`FAN_OUT`と同じ可用性を先に見る）。`missing_api_list`になるのは、一覧があれば数になる関数だけ。上の「すべての関数で」はこの意味に読む。
- この決定に含めないもの: 禁止API（P3の次の決定）、ラッパー関数を通した間接の使用（呼び出しグラフをたどる数）、関数ポインタの呼び出し先、ISRの中だけでの数。

## ADR-068: 割り込みハンドラの判定と根拠（`ISR_COUNT`、`ISR_COMPLEXITY`、P3）

### 決定（2026-12-28。ロードマップP3「ISR属性・ISR複雑度」と完了条件「ISR判定根拠を記録できる」。FR-016「コンパイラ固有属性を使う指標はターゲット設定を検証し、不明な場合は未算定とする」）

- 判定は構成ごとに、展開後のASTで、解析した関数の定義について行う（Sは作らない。属性がマクロで書かれることが多く、ターゲットで意味が変わるため）。次の根拠のどれかがあればISRとし、あったすべての根拠を記録する。
  - `attribute`: その構成のターゲットでClangが割り込みハンドラの属性として受け付けたもの（ASTの`ARMInterruptAttr`、`RISCVInterruptAttr`、`AnyX86InterruptAttr`、`MSP430InterruptAttr`、`AVRInterruptAttr`、`AVRSignalAttr`、`M68kInterruptAttr`）。根拠の詳細は属性の名前と引数（`interrupt("IRQ")`、`signal`など）。avr-libcの`ISR(vector)`のようにマクロで書かれた属性も、展開後なので含まれる。
  - `name`: 関数のClangの名前が、`lcm.toml`の`[embedded]`の`isr_names`（`*`だけを特殊文字とするパターンの配列。例: `["*_IRQHandler", "*_Handler"]`）のどれかに合うもの。根拠の詳細は合ったパターン。既定のパターンは持たない（CMSISのようにベクタ表がアセンブリやリンカで決まり、名前の慣習はプロジェクトで違うため）。パターンは識別子の文字と`*`だけからなり、そうでなければ`invalid_config`。
- ターゲットの検証: 関数の宣言に書かれた属性を、その構成のClangが知らない・そのターゲットでは無視したと警告した場合（`-Wunknown-attributes`・`-Wignored-attributes`の診断が、その関数の宣言の位置にある）、その関数がISRかどうかは決められないので、下の値を`unknown/unsupported_language_extension`とする（推定しない）。ほかの根拠（`name`）でISRと決まる場合も、属性の分が不明なので同じく`unknown`とする。
- `ISR_COMPLEXITY`（関数、構成ごと、`scope`は`E`）: ISRなら、その関数・構成の`E_COMPLEXITY`の値と可用性。ISRでなければ`not_applicable`。上のターゲットの検証で決められなければ`unknown/unsupported_language_extension`。集計はカタログのまま（function distribution）。
- `ISR_COUNT`（ファイル、構成ごと、`scope`は`E`）: そのファイルに定義のある関数のうちISRであるものの数。可用性はファイルの`FUNCTION_COUNT`のEと同じで、そのファイルに判定が`unknown`の関数があれば`unknown/unsupported_language_extension`。集計はカタログのまま（unique-source additive）。
- ヘッダーの関数はADR-024のまとめ方（判定と根拠も一致を求め、違えば`unknown/translation_unit_dependent`）。
- 根拠の記録（完了条件）: ISRと判定した関数・構成ごとに、根拠の一覧（種類`attribute`・`name`と詳細）を記録する。スナップショットのJSONでは関数の`isr_evidence`（構成ID、種類、詳細の順）。SQLiteには新しい表を1つ作り、同じ形で保存して読み戻せるようにする（ADR-017）。
- カタログ: 2指標を`implemented`、scope `E`、構成必須true、`ISR_COUNT`はentity `file`、`ISR_COMPLEXITY`はentity `function`。説明文を上の定義に置き換える。`lcm.toml.example`の`[embedded]`に`isr_names`を足す。
- 版: エンジンの結果、スナップショットのスキーマ、SQLiteのスキーマを上げる。
- 補足（2026-12-28、E34の実装とレビューから）:
  - `attribute`の根拠の詳細は、書いた字面ではなくClangが受け付けた意味（ASTの値）で書く。RISC-Vで引数を省けば`interrupt("machine")`、ARMで種類がなければ`interrupt`。前の宣言から受け継いだ属性も含む。
  - 「関数の宣言の位置」: その関数のどれかの宣言の範囲（マクロは展開の位置。前置きの`__attribute__`を含む）。定義では本体（`{`から）を含めない（本体の中の局所的な宣言や文の属性の警告で、関数をunknownにしない）。割り込みの属性に限らず、宣言のどの属性の警告でも当たる。
  - 判定（属性、属性の警告、名前）はEの値に依存しない。Eが利用不可・未解決の関数も判定し、ISRならその根拠を記録し、`ISR_COMPLEXITY`はEの値か、Eの可用性と理由をそのまま持つ。ヘッダーの関数は、判定と根拠だけで翻訳単位の一致を見る（Eが翻訳単位で違っても、判定が一致すれば`ISR_COUNT`は数えられる）。`ISR_COUNT`は、判定が`unknown`か`translation_unit_dependent`の関数があるときだけ、その理由でunknownになる。
  - `name`は、その構成でその関数にClangが付けた名前（ヘッダーではそれを読んだ単位の名前）で照らし、合ったパターンごとに1件の根拠とする。空のパターンは`invalid_config`、同じパターンは1つにまとめる。根拠の順は構成、種類（`attribute`、`name`）、詳細。
- この決定に含めないもの: ベクタ表（アセンブリ、リンカスクリプト、配列の初期化子）からの判定、IARの`__interrupt`などClangが受け付けないキーワード、ISRから呼ばれる関数への伝播（呼び出しグラフをたどる判定）、ISRの中だけのheap・ブロッキングの数、ネストした割り込みの優先度。

## ADR-069: 規則の検出（finding）の記録と最初の規則（禁止API、Clangの警告）

### 決定（2026-12-28。ロードマップP3「禁止API」「未初期化、NULL、境界候補」「書式文字列不一致」と完了条件「診断ルールに規格・エディション・ルールIDを保持できる」「除外理由をスナップショットへ記録できる」「診断がないメトリクスを推測値で埋めない」。metric-catalog §10。ADR-007のとおり規則はコンパイル時に登録し、外部のプラグインは読み込まない）

- finding（規則の検出1件）を、解析の診断（`diagnostics`、解析の不足や警告）とは別のものとして記録する。1件は次を持つ。
  - `rule`: `standard`（規則の出どころ。`lcm`または`clang`）、`edition`（`lcm`は`1`、`clang`はClangの版`18.1.8`）、`rule_id`。
  - `severity`（`error`・`warning`・`note`）、`build_profile_id`、位置（解析したファイルのパスと行・列。マクロの展開から来たものはその展開の位置（関数のファイルの中）と、最も外側のマクロの名前`macro`。ADR-065と同じ形）、含む関数のID（関数の外ならnull）、`message`。
  - `suppression`: 除外に当たればその除外の`reason`と、`lcm.toml`の何番目の除外か。当たらなければnull。除外したfindingも消さずに記録する。
- 規則（この決定で登録するもの）:
  - `lcm` / `banned-api`: `lcm.toml`の`[rules]`の`banned_apis`（名前の配列。Cの識別子でなければ`invalid_config`）にある名前の関数の、直接の呼び出し1つごとに1件（severity `warning`）。ADR-046の直接の呼び出しと同じもの（展開後の名前。関数ポインタは含めない）。エンジンは呼び出し先が直接決まる呼び出しの位置を出し、照合はRust側で行う。
  - `clang` / 警告オプション名: 構成ごとに、Clangの次の警告を、コンパイルコマンドの`-W`・`-w`・`-Werror`にかかわらず警告として有効にし、出たものを1件ずつ記録する。未初期化: `-Wuninitialized`、`-Wsometimes-uninitialized`、`-Wconditional-uninitialized`。書式文字列: `-Wformat`、`-Wformat-security`、`-Wformat-extra-args`、`-Wformat-insufficient-args`。NULL・境界: `-Wnonnull`、`-Wnull-dereference`、`-Warray-bounds`、`-Warray-bounds-pointer-arithmetic`。`rule_id`はそのオプション名（`-Wformat-security`など）。これらは解析の状態（`analysis_status`、値の可用性）を変えず、`diagnostics`にも重ねて出さない。コマンドの`-Werror`でエラーにしない（解析を止めない）。
  - MISRA・CERTの規則IDへの対応付けは、この決定ではしない（規格本文のライセンスと判定の正確性を確かめてから別に決める）。
- 除外: `lcm.toml`の`[[rules.exclusions]]`（`rule`（`standard:rule_id`の形）、`paths`（ADR-023と同じglobの配列）、`reason`（空でない文字列、必須））。ほかのキーは拒否する。findingの規則とパスが合えば、最初に合った除外を`suppression`に記録する。
- 推測で埋めない: findingの有無は、構成・ファイルごとに「調べたか」を持つ。そのファイル・構成の`FUNCTION_COUNT`のEが利用不可なら、そのファイル・構成のfindingは「調べていない」（`findings_availability`をその可用性と理由で記録）とし、0件とは読まない。ヘッダーはADR-024のまとめ方（同じfindingが複数の翻訳単位で出たら1件。翻訳単位で違えば、出た翻訳単位の分をすべて記録する）。
- 記録: スナップショットのJSONではファイルの`findings`（構成ID、位置、規則の順）と`findings_availability`（構成ごと）。SQLiteには新しい表を作り、同じ形で保存して読み戻せるようにする（ADR-017）。
- 数の値: この決定ではmetric IDを作らない（カタログ§11のdiagnostic集計は、`lcm report`での表示と合わせて別に決める）。`lcm gate`の規則にもしない。
- 版: エンジンの結果、スナップショットのスキーマ、SQLiteのスキーマを上げる。`lcm.toml.example`に`[rules]`と`[[rules.exclusions]]`を足す。
- 補足（2026-12-28、S28の実装とレビューから）:
  - Clangの警告を出すため、エンジンは`IgnoreWarnings`を使わず、既定でエラーでない警告と拡張を1つずつ無視に写像する（`-w`と同じ結果）。この決定の11個（とADR-027の`-Wundef`）だけを残す。ソースの`#pragma clang diagnostic`があっても、Eとfindingは変わらない。
  - findingは呼び出し1つにつき1件（マクロの1つの展開が同じ関数を2回呼べば、同じ位置に2件）。位置が解析したファイルの外（システムヘッダーなど）にあるClangの警告は記録しない。severityは両方の規則で`warning`とし、`note`は記録しない。findingは解析したファイルのパスを持つ。
  - 組み込み関数の名前（ADR-067にも適用）: `_FORTIFY_SOURCE`を使うヘッダー（macOSのSDK、glibc）は、`memcpy`・`strcpy`・`sprintf`などをマクロで`__builtin___memcpy_chk`のような組み込み関数に置き換える。ADR-046は`__builtin_`の呼び出しを辺にしないため、そのままではこれらが`banned_apis`にも`heap_apis`にも当たらず、ホストの構成で禁止APIを見落とす。そこで、名前の一覧と照らす呼び出しは、ADR-046の辺ではなく、エンジンが出す直接の呼び出しの一覧（組み込み関数を含む）とし、呼び出し先が`__builtin_<名前>`または`__builtin___<名前>_chk`なら`<名前>`として照らす。`HEAP_API_COUNT`・`BLOCKING_CALL_COUNT`もこの一覧から数える。ADR-046の辺と`FAN_OUT`・`FAN_IN`は変えない。
- この決定に含めないもの: Clangの静的解析器（scan-build、`core.NullDereference`など）、clang-tidy、MISRA・CERTの規則ID、ソースのコメントによる除外（`// NOLINT`など）（Issue #80）。SARIFへの出力、`lcm report`での集計、`lcm gate`の規則（Issue #79）。ISRの中だけの禁止API。

## ADR-070: findingの一覧・集計・判定（`lcm findings`）とSARIF

### 決定（2026-12-28。Issue #79。ロードマップP2完了条件「SARIFで元ソース位置へ診断を対応付けできる」、P3のfinding（ADR-069）、カタログ§11「diagnostic」、FR-030「真偽値や診断: 件数と該当対象一覧」）

- 保存したスナップショットのfindingを読む新しいコマンド`lcm findings --db PATH [--snapshot ID] [--base ID] [--allow-incompatible] [--config PATH] [--format json|sarif|csv|html]`を作る。解析は再実行しない。`lcm gate`・`lcm report`は変えない。
  - 理由: findingは位置を持つ1件ずつの記録で、metricの値（エンティティごとの数）ではない。`lcm gate`の行（metric、`max`、`value`）や除外（`expires`付き、symbolとmetricで一致）、`lcm report`の行（集計単位ごとの統計）と形が違い、同じ表に入れるとCSV（ADR-038: 1行は1つの形）が二種類の行を持つことになる。除外はADR-069の`[[rules.exclusions]]`が解析時に決めて`suppression`に記録しており、`[[gate.exceptions]]`を二つめの除外の仕組みにしない。
  - metric IDは作らない（ADR-069のとおり）。カタログ§11の「diagnostic」の集計は、このコマンドの`counts`とする。
- 失敗の判定: `--config`の`lcm.toml`の`[rules]`の`fail_on`（`standard:rule_id`の配列。登録された規則でなければ、また同じ規則を二度書けば`invalid_config`）。`suppression`がnullで、規則が`fail_on`にあり、`status`が`existing`でないfindingを「失敗に数える」。1件以上あれば終了30、なければ0。`--config`がなければ何も失敗に数えない（一覧と集計だけ）。`lcm analyze`・`lcm gate`・`lcm report`は`fail_on`を受け付けて使わない。
- 行（`result.findings`）: スナップショットのすべてのfinding（除外済みも）。キーは`path`、`build_profile_id`、`line`、`column`（ADR-004のバイト位置）、`macro`、`rule`（`standard`・`edition`・`rule_id`）、`severity`、`entity_id`（含む関数のID。関数の外ならnull）、`symbol`（含む関数の名前。名前がnullの関数と関数の外ではnull）、`arm_names`（名前がnullの関数のアームの名前、ADR-025 R3。ほかはnull）、`message`、`suppression`（`reason`と`exclusion`（何番目の除外か、0から））、`status`、`failing`。順はパス、構成ID、行、列、規則の`standard`・`rule_id`、`message`で、ファイルごとに読んで書き出し、全体をメモリに持たない（ADR-015）。
- 集計（`result.counts`）: スナップショットに現れる（構成ID、`standard`、`rule_id`、`severity`）ごとに`findings`（件数）、`suppressed`、`failing`。件数はADR-024でまとめた後のfinding（同じfindingを複数の翻訳単位が出しても1件）なので、カタログ§11の「重複抑制後unique finding count」になる。`result.unexamined`: 構成IDと理由ごとに、findingを調べていないファイル（ADR-069の`findings_availability`が利用不可）の数。調べていないファイルを0件とは数えない。
- `--base ID`（PRで足したfindingだけで落とす）: findingを（パス、構成ID、`standard`、`rule_id`、関数の名前（名前がnullの関数は`arm_names`、関数の外はnull）、`macro`、`message`）のキーでまとめ、headの件数nとbaseの件数mを比べる。n ≤ mならそのキーのheadのfindingはすべて`existing`、n > mならすべて`new`（同じ関数で同じfindingが1件増えたとき、位置ではどれが増えたものか決められないので、そのキーのものをすべて`new`とする）。位置と関数のIDをキーに入れないので、行がずれても本体を編集しても`existing`のまま。改名した関数のfindingは`new`（改名の推測はしない。ADR-054と同じ）。baseでそのファイル・構成を調べていなければm = 0（`lcm gate`の「baseに対応する値がない」と同じ）。`--base`がなければ`status`はnull。
  - 版の照合: スナップショットのスキーマ版が違えば、または両方にある規則の`edition`が違えば（Clangの版を上げた後など）、終了32の`base_snapshot_mismatch`。`--allow-incompatible`（`--base`と一緒にだけ）なら実行し、`result.incompatibilities`と警告`incompatible_base`に残す（§2.6と同じ）。
- SARIF（2.1.0、封筒ではなくログそのもの）: `runs[0].tool.driver.name`は`lcm`。`rules`は行に現れる規則ごとに一つ（`id`は`lcm/banned-api`・`clang/-Wformat-security`のような`standard/rule_id`、`properties`に`standard`・`edition`・`rule_id`）。findingごとに`result`（`ruleId`・`ruleIndex`、`message.text`（`message`、マクロの展開ならそのマクロ名、構成ID）、`locations[0].physicalLocation`は`artifactLocation`（`uriBaseId: "SRCROOT"`、ルート相対のパス）と`region.startLine`。列は出さない（`lcm gate`と同じ理由: SARIFにバイトの列種別がない））。`level`は失敗に数えるものが`error`、ほかは`severity`のまま（`warning`）。除外済みは`suppressions`（`kind: "external"`、`justification`は`reason`）。`--base`のときだけ`baselineState`（`new`→`new`、`existing`→`unchanged`）。`invocations[0]`は`executionSuccessful: true`、`exitCode`、警告は`toolExecutionNotifications`。
- CSV・HTML（ADR-038、ADR-048）: 行は`result.findings`の1件。列はスキーマの行のキーの名前順で、入れ子は`_`でつなぐ（`rule_edition`、`rule_rule_id`、`rule_standard`、`suppression_exclusion`、`suppression_reason`）。`arm_names`はJSONテキスト。`counts`と`unexamined`はCSVに出さず、HTMLでは行の表の後に`<table id="counts">`・`<table id="unexamined">`として出す。
- エラーと終了コードは`lcm gate`と同じ（設定・オプション10、版の不一致32、DB40、失敗に数えるfindingがあれば30）。`result`は`schemas/findings.schema.json`。
- CIの例（ADR-045）: `lcm-pr-gate.sh`は最後の引数をSARIFのディレクトリとし、`lcm gate`の`gate.sarif`と`lcm findings --base`の`findings.sarif`を書く。どちらかが30なら30で終わる。GitHub Actionsの例はSARIFを二つ、別の`category`（`lcm-gate`・`lcm-findings`）でアップロードする（同じツールの二つのrunを一度にアップロードしない）。
- 補足（2026-12-28、S30の実装から）: `edition`は、baseとheadの両方にfindingがある規則についてだけ比べる（findingが0件の規則の`edition`はスナップショットに残らない）。違いは`incompatibilities`の新しい種類`rule_edition`とし、その行は規則を`rule`（`standard/rule_id`の文字列）で指し、`metric_id`はnull。`rule`はこの種類の行にだけあるキーで、`lcm compare`・`lcm gate`の出力のバイトは変わらない（両方のスキーマに任意のキーとして足す）。
- この決定に含めないもの: findingの集計単位（ディレクトリ・モジュールごと。必要になったら`lcm report`の集計単位と合わせて別に決める）、`fail_on`の規則ごとの許容件数、`expires`付きの一時的な除外、SARIFの`partialFingerprints`。

## ADR-071: プロジェクト固有のレジスタ定義（`[embedded]`の`register_types`・`register_variables`）

### 決定（2026-12-28。Issue #78。ロードマップP3の主なリスク「MMIO型のプロジェクト固有定義」。ADR-065の`REGISTER_ACCESS_COUNT`を補う）

- ADR-065の固定アドレスの判定（整数の定数式にたどり着く）に加えて、`lcm.toml`の`[embedded]`に書いた2種類の登録で、アクセスをレジスタアクセスとする。値の流れは追わない（登録した名前で決める）。既定の登録は持たない。
  - `register_types`（パターンの配列）: ADR-065と同じたどり方（member参照、添字、単項`*`、ポインタの加減算、括弧とキャストを外す）でたどる途中の式のうち、その式が表すオブジェクトの型が、登録したパターンに合う名前を持つもの（`->`の左辺ではそのポインタが指す型）があればレジスタアクセス。型の名前は、型の糖衣（typedefの連なり）に現れるtypedefの名前と、構造体・共用体のタグ名（修飾を除く）。CMSISの`GPIO_TypeDef *gpio = GPIOA; gpio->ODR = 1;`が`register_types = ["*_TypeDef"]`で当たる。
  - `register_variables`（パターンの配列）: たどった先が変数の参照で、その変数の名前がパターンに合えばレジスタアクセス。リンカスクリプトやセクション属性で置いた`extern volatile uint32_t PORTA;`、固定アドレスを入れたポインタ変数`volatile uint32_t *const UART_DR = ...; *UART_DR = c;`が当たる。
  - パターンはADR-068の`isr_names`と同じ（識別子の文字と`*`だけ、`*`は0文字以上、名前の全体と比べる。空・ほかの文字は`invalid_config`。同じパターンは1つにまとめる）。
- 根拠（Issue #78「どの規則が当たったか」）: ADR-065の列挙の1件に`register_rule`を足す。レジスタアクセスでなければnull。そうであれば`address`（定数のアドレス）、`type`、`variable`のどれかと、`type`・`variable`では合ったパターン`register_pattern`（`address`ではnull）。複数が当たれば`address`、`type`、`variable`の順で最初のもの、同じ種類で複数のパターンが合えば名前順で最初のもの。列挙をまとめるキー（ADR-065）にこの2つを加える。
- 判定はエンジンで行う（たどる式の型と変数はASTにしかない）。パターンは構成の解析の要求に入れて渡す（要求の版を上げる）。
- キャッシュ（ADR-056）: `effective`の1段目のキーに、この2つの登録（まとめて名前順に並べたもの）を加える。登録を変えれば解析し直す（同じ結果を返さない）。
- 可用性、ヘッダーの一致（ADR-024。列挙が`register_rule`まで一致することを求める）、集計はADR-065のまま。カタログの`REGISTER_ACCESS_COUNT`の説明に2つの登録を足す。`lcm.toml.example`の`[embedded]`に2つのキーを足す。
- 版: エンジンの結果、構成の解析の要求、スナップショットのスキーマ、SQLiteのスキーマ（列挙の表に2列を足す）を上げる。
- 補足（2026-12-28、E35の実装から）: たどり方が1歩も進まず、対象の型がポインタであるアクセス（ポインタ変数の値そのものの読み書き。`*UART_DR = c`の`UART_DR`の読み出し）には、`register_types`・`register_variables`のどちらも当てない。レジスタはポインタが指す先で、ポインタの値はレジスタではないため。`*UART_DR = c`は1、`extern volatile uint32_t PORTA; PORTA = 1;`は1、`UART_DR[i]`・`UART_DR->x`は当たる。それ自体がポインタ型で宣言されたレジスタ（`extern volatile uint32_t *DMA_SRC; DMA_SRC = buf;`）は、名前では数えない（既知の限界）。
- 補足（2026-12-28、E35の実装から）: キャッシュの1段目のキーには、2つの登録を混ぜずに、`register_types`と`register_variables`をそれぞれ名前順に並べて別々に入れる（上の「まとめて名前順」はこの意味）。1つに混ぜると、同じパターンを型から変数へ移しても同じキーになり、結果が変わるのに前の結果を返すため。「たどる途中の式」は、外す括弧とキャストの各層を含む（`((GPIO_TypeDef *)addr)->ODR`は`addr`が定数でなくてもキャストの型で`type`）。`->`の左辺では各層の指す型だけを見て、左辺のポインタ型そのものの名前は見ない。それ以外の途中の式は、その式自身の型を見る。`register_variables`の変数は局所変数と引数を含む（名前で決める）。ADR-065の`register`は残し、`register_rule`がnullでないことと同じ値になる。照合の規則（ADR-068の`isr_names`と同じ）は、照合するエンジンにも同じ規則で書く。
- この決定に含めないもの: アドレスの範囲による登録（ポインタの値の流れが要る）、マクロの名前による登録（マクロの展開から来た式は、展開後の型と変数で上の登録に当たる）、レジスタの読み書きの属性（読み出し専用など）の検査。

## ADR-072: ファイルをまたぐ台帳の観測を解析のデータベースに置く（NFR-003、Issue #11）

### 決定（2026-12-28。C35・C36の実測と、コードから特定した原因による）

- 問題: ファイルをまたいで値を決める台帳（マクロの参照と呼び出し（ADR-026など）、呼び出しの観測（ADR-046、ADR-067の名前別の数）、シンボルのview（ADR-055）、型の参照先（ADR-062）、finding（ADR-069）、ヘッダーの一致（ADR-024）と翻訳単位の一覧）が、全入力の観測をメモリに持つ。C36で出力の実体化と重複を除いた後も、エンジンを呼ばない2回目（キャッシュをすべて再利用）で234〜245 MiBあり、100万LOC・2構成でどの`--jobs`も閾値256 MiB（テスト戦略 §8）を守れない。台帳の状態が入力に比例して増えることが原因で、P2・P3の指標が増えるたびに悪化してきた（E18の後はjobs 6で149 MiB）。ADR-015の「全結果をメモリに蓄積しない」の趣旨から外れている。
- 閾値（256 MiB）とADR-028の既定値の規則は変えない。閾値を上げる、ジョブ数を下げる、SQLiteの設定だけを変える、のどれもしない。
- 決定: 入力に比例する観測（関数ごと、参照・呼び出しごと、viewごと、findingごと）は、届いた順に、その解析のSQLiteデータベース（`--db`のファイル、なければ一時データベース）の作業用の表に書く。ファイルをまたぐ値は、最後の翻訳単位の後に、ファイル順の問い合わせで1ファイル分ずつ求めて保存へ流す（ADR-015の逐次の書き出し）。
  - 作業用の表は公開するスキーマに含めない（`TEMP`の表。一時の格納先はファイルで、メモリではない）。公開するスナップショットの表と版は変えない。
  - メモリに置いてよいのは、ファイル・関数の数に比例する整数の索引と、強連結成分（ADR-046、ADR-062、モジュールの循環）を求めるための整数のグラフ（節と辺を整数の組で持つもの）だけ。観測ごとに文字列（パス、名前、メッセージ）を持たない。文字列は作業用の表に一度だけ置き、整数で指す。
  - 出力（JSON・SQLite）はバイト単位で今と同じ。`--jobs`とジョブの完了順にかかわらず同じ（NFR-004）。
- 進め方: 実装の前に、台帳ごとの計画（どの観測をどの作業用の表に書くか、メモリに残すものとその上限、ファイルごとの問い合わせ）をIssue #11に書き、リードが承認してから実装する。台帳ごとに出力の一致を確かめながら進める。終わったら同じベンチマークで既定値をADR-028の規則で決め直す。
- 補足（2026-12-28、C37の計画（Issue #11 comment 8142410346）の承認）:
  - 作業用の表の置き場所: `TEMP`の表は作った接続からしか見えず、スナップショットを書く接続は保存スレッドにある。そこで、台帳を持つ解析スレッドが、自分の無名の一時データベース（SQLite自身の一時データベース。接続を閉じると消える）を持ち、観測の書き込みと終わりの問い合わせはそこだけで行う。値は今と同じく保存スレッドへ流す（ADR-015の解析と保存の分離を保つ）。上の「`TEMP`の表」はこれで置き換える。一時の格納先の空きが足りなければ、保存の失敗と同じ経路で失敗にする（黙って値を落とさない）。
  - SQLは`lcm-storage`の作業用のモジュールに置き、`lcm-cli`の台帳には合意・決定の規則だけを残す。
  - 同じ単位の観測の重複は、正規化した観測のSHA-256で一度だけ書く（足し算の台帳は個数を持って掛ける）。ヘッダーの一致は、単位の観測を入力順に読み直して今と同じ手続きで畳み直す。
  - 台帳ごとに1段階ずつ着地させる（呼び出し、マクロ、ヘッダーの一致と繰り返しの警告、シンボル、finding、型の順）。各段階は古い実装をその段階で消す（二つの経路を残さない）。除外したパスの集合と、単位のないファイルを待つ結果（`Waiting`）は、6段階の後に残ったメモリを見て決める。
- 補足（2026-12-29、6段階の着地後。残した状態の判断）:
  - `Waiting`（どれかの構成に単位のない入力ファイルの、S/Pとほかの構成の結果）は、最後の単位まで結果そのものを持ち、入力に比例して増えるので、この決定に反する。結果は届いた時に作業用の表へ書き、最後の単位の後に1ファイルずつ読み戻す。単位が1つもないファイルは結果を持たないので、番号だけを残す。
  - `Analyzer.paths`（入力の番号からパス）は、作業用の表`file`の番号とパスと同じ事実なので消し、表から引く。
  - `Excluder`の除外したパスの集合は残す。除外したファイルの数だけに比例し、入力の一覧（コンパイルコマンドのパスと引数）が既に同じ桁の文字列を持つので、移しても上限の桁は変わらない。
  - 処理中の結果は、エンジンの呼び出し（`--jobs`個）、順番待ちの窓（`--jobs`の2倍）、保存待ち（4件）で数を限っており、上限はジョブ数と最大の翻訳単位で決まって入力の量では増えない。同じバイナリのピークが回ごとに違うこと（180〜349 MiB）の原因は確かめていない（窓の結果か、大きい単位のエンジンの作業メモリが重なることか）。大きさで縛る仕組みは、窓の結果が主因だと分かるまで足さない。
  - 既定のジョブ数は、上の2つを直した後に、ADR-028の規則で決め直す。回ごとにぶれるので、判定には各ジョブ数5回の最大を使う。
- この決定に含めないもの: エンジンの1呼び出しの作業メモリ（翻訳単位ごと、約25〜30 MiB。ジョブ数の規則で扱う）、公開後の読み出し（`lcm report`など）の経路。

## ADR-073: MISRA・CERTの規則ID、Clangの静的解析器、clang-tidy、ソースのコメントによる除外（Issue #80）

### 決定（2026-12-28。ロードマップP3「MISRA/CERT等の診断プラグイン」と主なリスク「診断規格ライセンス」「ルール判定の正確性」。ADR-005、ADR-007、ADR-011、競合分析「既存ツールを置換しない」）

- Clangの静的解析器（経路を追う検査）とclang-tidyの検査を、エンジンに組み込まない。理由: 経路を追う検査は翻訳単位ごとの時間とメモリを大きく増やし、NFR-003（ADR-072で対処中）と両立しない。利用者はこれらのツールをすでに自分のビルドで動かしており、置き換える必要がない。
- 外部ツールの検出は、P4の外部証跡としてSARIFで取り込む（ADR-011の`lcm-evidence`のSARIF importのアダプター。基本設計§13）。取り込んだ検出はADR-069のfindingとして記録し、`lcm findings`（ADR-070）で一覧・集計・判定できるようにする。形と規則の名前の付け方は、そのアダプターの決定（別のADR）で決める。Clang（`-fdiagnostics-format=sarif`、静的解析器のSARIF出力）、GCC、cppcheck、商用のMISRA検査ツールのSARIFが対象になる。
- MISRA C・CERT Cの規則IDへの対応付けを`lcm`自身はしない（`lcm`の規則が規格の規則をどこまで正確に判定するかを保証できず、規格本文の使用条件もある。ADR-005: 準拠の主張は1.0の範囲外）。取り込んだ検出は、ツールが付けた規則IDをそのまま持つ。
- ソースのコメントによる除外（`// NOLINT`など）は作らない。`lcm`の規則の除外は`[[rules.exclusions]]`（ADR-069）だけとする（除外の仕組みを二つにしない）。取り込むSARIFの`suppressions`は、取り込みの決定で`suppression`に写す。
- Issue #80は閉じ、SARIFの取り込みはP4の外部証跡の一つとして別のIssueで扱う。

## ADR-074: 外部証跡の取り込みの土台と、コンパイラのスタック使用量（`STACK_ALLOCATION_ESTIMATE`、P4）

### 決定（2026-12-28。ロードマップP4「コンパイラスタック情報」と完了条件「推定値と測定値を区別できる」「証跡のツール・バージョン・入力ハッシュを保持できる」「証跡がない場合に未知として返せる」。ADR-011、基本設計§13 Evidence Ledger、カタログ§9）

- 外部証跡は`lcm analyze`の時に、構成ごとに取り込む（スナップショットは公開後に変えないため、後から足すコマンドは作らない）。取り込みのコードはRustの`lcm-evidence`（ADR-011）。
- 最初の証跡は、GCC・Clangの`-fstack-usage`が翻訳単位ごとに書く`.su`ファイル。
  - 指定: `lcm.toml`の`[[profiles]]`の`stack_usage`（ディレクトリの配列。設定ファイルからの相対パス。その下の`*.su`をすべて読む）と、`lcm analyze`の`--stack-usage NAME=DIR`（繰り返し可。`--system-include NAME=DIR`と同じく、指定した構成について設定の`stack_usage`を置き換える）。`--compile-commands`のときも使える。
  - 1行の形は`パス:行[:列]:関数名<TAB>バイト数<TAB>種類`（種類は`static`、`dynamic`、`dynamic,bounded`）。行の右から関数名・列・行を取り、残りをパスとする（Windowsのドライブ名の`:`を含めるため）。形が違う行は`invalid_evidence`（終了10。ファイルと行番号を示す）とし、黙って飛ばさない。
  - パス: 絶対パスなら`--root`からの相対に直す。相対パスなら、その構成のコンパイルコマンドの`directory`のそれぞれからたどり、解析したファイルにちょうど一つ当たればそれとする。
  - 関数との対応: そのファイルで、その構成でのClangの名前が関数名と同じ関数が一つならそれ。複数なら、頭の範囲（頭の開始から本体の`{`まで）に行が入るもの。ちょうど一つに決まらなければ対応しない。
  - 対応しなかった行（解析していないファイル、除外したファイル、システムヘッダーなど）は捨て、構成ごとの件数を警告`evidence_unmatched`（構成ID、ファイルの種類`stack_usage`、件数）に出す。
- `STACK_ALLOCATION_ESTIMATE`（関数、構成ごと、`scope`は`EXT`、単位bytes）: その関数自身のフレームの大きさ（呼び先を含めない。呼び出しの経路での最悪値は、コールグラフの指標と合わせて別に決める）。
  - `static`・`dynamic,bounded`: その数を値とし、推定値（`estimated: true`）。
  - `dynamic`（上限なし）: `unknown/unbounded_dynamic_stack`（新しい理由）。
  - その構成に`stack_usage`が指定されていない: `not_available/missing_evidence`（新しい理由）。指定されているが、その関数に対応する行がない（インライン化などで出力されなかった）: `not_available/missing_evidence`。
  - その関数のE_COMPLEXITYが利用できない構成（コンパイルされたか分からない）: E_COMPLEXITYと同じ可用性と理由。
  - ヘッダーの関数: 同じ構成の複数の`.su`に行があれば、すべて同じ値なら値とし、違えば`unknown/translation_unit_dependent`（ADR-024と同じ考え方）。
  - 集計の分類はカタログの`artifact size`から`extrema`（max・min）に移す（関数ごとのフレームの和には意味がない）。カタログを`implemented`、scope `EXT`、entity `function`、構成必須trueにする。
- Evidence Ledger（完了条件）: スナップショットに、取り込んだ証跡の入力の一覧`evidence_inputs`（ID、種類`stack_usage`、構成ID、パス（`--root`の中ならroot相対、外なら書かれたまま）、内容のSHA-256、`tool`、`tool_version`）を記録する。`.su`はツールと版を書かないので、`tool`・`tool_version`はnull（推定しない）。証跡から作った値は`estimated: true`（推定）または`measured: true`（測定）と、その値の元になった入力のIDの配列`evidence_inputs`を持つ。SQLiteには新しい表を作り、同じ形で保存して読み戻せるようにする（ADR-017）。
- 版: スナップショットのスキーマ、SQLiteのスキーマを上げる。エンジンの結果は変えない（取り込みはRust側で、エンジンの結果の後に行う）。キャッシュ（ADR-056）のキーも変えない。
- 補足（2026-12-28、S31の実装から）:
  - 可用性の順: E_COMPLEXITYが利用できなければその可用性と理由、構成に`stack_usage`がなければ`missing_evidence`、対応する行がなければ`missing_evidence`、`dynamic`なら`unbounded_dynamic_stack`、それ以外は値。
  - `missing_evidence`はADR-006の必須範囲の外とする（`missing_build_profile`・`missing_api_list`と同じ。`stack_usage`を使わない解析の`--require-complete`を落とさない）。指定したのに行がない場合も同じ。`unbounded_dynamic_stack`（unknown）は範囲に入る。
  - どの構成にも`stack_usage`がなくても、構成のある解析ではすべての関数・構成に値を作る（ほかのEの指標と同じく、構成ごとの可用性を常に出す）。
  - `evidence_inputs`のIDは0から、構成ID・パスの順に振る。`estimated: true`と`evidence_inputs`は、行から作った値（値、`unbounded_dynamic_stack`、`translation_unit_dependent`）にだけ付ける。`measured`は、測定の証跡を取り込むまで作らない。
  - 対応しなかった行の数は、警告`evidence_unmatched`ではなく、その行のあった入力の`evidence_inputs`の`unmatched_lines`（関数に対応しなかった行の数。すべて対応すれば0）として記録する（件数はどのファイルの診断でもなく、その入力の性質であるため）。上の「警告`evidence_unmatched`」はこれで置き換える。
  - パスの解決（S31のレビューから）: `.su`のパスは、コンパイルコマンドのファイルのパスと同じ一つの規則でroot相対に直す（二段の試行はしない）。相対パスは、その構成のコンパイルコマンドの`directory`のそれぞれからたどり、`--root`の下に実在するファイルにちょうど一つ当たればそのファイルとする（値はファイルを保存する時に作るので、その時点で分からない「解析したかどうか」ではなく、実在で数える）。解析していないファイルに当たった行は使われず、`unmatched_lines`に数える。値は各ファイルを保存する時に作り、`.su`の行は解析の作業用の表に置く（ADR-072）。
- この決定に含めないもの: 呼び出しの経路での最悪のスタック量、`-fcallgraph-info`、リンカマップ・カバレッジ・実行時測定・SARIFの取り込み（それぞれ別に決める）、`.su`のファイルの中の関数の重複の扱い以外の推測（名前からの推定など）。

## ADR-075: 呼び出しの深さ（`CALL_CHAIN_DEPTH`、`REALTIME_PATH_DEPTH`、P4）

### 決定（2026-12-28。Issue #82の一部。ロードマップP4「コールグラフ・コールチェーン」。ADR-046の呼び出しグラフ、ADR-066の再帰、ADR-068のISRの判定から求める。外部の証跡は使わない）

- グラフ（構成ごと）: ADR-046の辺のうち、`function`の辺で解析した関数のレコードをノードにし、`external`の辺の行き先（名前だけのノード）を葉とする。`indirect`の辺は行き先がない。`ambiguous`の辺は下の可用性で扱う。
- `CALL_CHAIN_DEPTH`（関数、構成ごと、`scope`は`I`）: その関数から辺をたどる経路のうち、最も長いものの辺の数。呼び出しのない関数は0、ライブラリ関数を1つ呼ぶだけの関数は1（`external`のノードは葉で、その先は数えない）。
- 可用性はこの順で決める（最初に当たったもの）。
  1. その関数・構成の`E_COMPLEXITY`が利用不可なら、その可用性と理由（ADR-066の1と同じ）。
  2. その構成のどれかの翻訳単位の解析が完全でなければ`unknown/incomplete_call_graph`（ADR-066の2と同じ）。
  3. その関数から`function`の辺でたどり着く関数（自分を含む）のどれかが`ambiguous`の辺を持てば`unknown/ambiguous_call_target`（行き先の定義によって経路が変わるため）。
  4. たどり着く関数のどれかが、ADR-066の再帰の強連結成分（2つ以上の関数の成分、または自分への辺を持つ関数）に入っていれば`unknown/recursive_call_path`（新しい理由。経路の長さに上限がない）。
  5. たどり着く関数のどれかが`indirect`の辺を持てば`unknown/indirect_call_path`（新しい理由。関数ポインタの先の経路は推定しない。ADR-046）。
  6. それ以外は値。
- `REALTIME_PATH_DEPTH`（関数、構成ごと、`scope`は`EMB`）: ADR-068の判定でISRなら、その関数・構成の`CALL_CHAIN_DEPTH`の値と可用性。ISRでなければ`not_applicable`。判定が決められなければ`ISR_COMPLEXITY`と同じ`unknown`の理由。ISRから到達する経路の長さを、ISRの関数の値として持つ（ISRの判定と同じ単位）。
- 求める場所: ADR-066の`RECURSIVE_CALL_COUNT`と同じく、構成のすべての関数の辺がそろった後に、同じグラフから求める（ADR-072の作業用の表の辺を読む）。新しい表、エンジンの変更、キャッシュのキーの変更はない。
- カタログ: 2指標を`implemented`、構成必須true、entity `function`。`CALL_CHAIN_DEPTH`はscope `I`、`REALTIME_PATH_DEPTH`はscope `EMB`。集計は`extrema`（max・min）のまま。説明文を上の定義に置き換える。
- 版: エンジンの結果は変えない。新しい理由と指標でスナップショットのスキーマを上げる（SQLiteは値の表に入るので変えない）。
- この決定に含めないもの: 呼び出しの経路での最悪のスタック量（Issue #82の残り。`external`の呼び出し先にスタックの証跡がない場合の扱いを利用者と決める）、`RECURSIVE_CALL_FEASIBLE`（真偽値の指標の集計の形を決めていない）、関数ポインタの行き先の推定、最長経路の一覧の出力、ファイル・グループの値。

## ADR-076: 外部ツールの検出をSARIFで取り込む（P4、Issue #81）

### 決定（2026-12-29。ADR-073の「SARIFで取り込む」の形。ADR-074の外部証跡の土台、ADR-069のfinding、ADR-070の`lcm findings`）

- 指定: `lcm.toml`の`[[profiles]]`の`sarif`（規格の名前からディレクトリの配列への表。例`sarif = { cppcheck = ["out/cppcheck"], gcc = ["out/gcc-sarif"] }`。設定ファイルからの相対パス。その下の`*.sarif`をすべて読む）と、`lcm analyze`の`--sarif NAME=STANDARD=DIR`（繰り返し可。指定した構成について設定の`sarif`を置き換える。ADR-074の`--stack-usage`と同じ）。`--compile-commands`のときも使える。
  - 規格の名前（取り込んだfindingの`rule.standard`）は利用者が付ける。ツールが書く`tool.driver.name`は版や言語を含むことがあり（GCCの`GNU C17`など）、規則の名前に使うと版を上げるたびに変わるため。名前は英小文字・数字・`-`・`_`（先頭は英小文字か数字）で、`lcm`・`clang`は使えない。違えば`invalid_config`。
- 1つのファイルはSARIF 2.1.0のJSON（`version`が`2.1.0`）。そうでなければ`invalid_evidence`（終了10。ファイルとJSONの位置を示す）。`runs`の1つが証跡の入力1つ（ADR-074の`evidence_inputs`に、種類`sarif`、規格の名前`standard`、ファイルの中の位置`run`（0から）を足す。`tool`は`tool.driver.name`、`tool_version`は`tool.driver.version`）。`tool.driver.version`がなければ`invalid_evidence`（findingの`edition`になり、ADR-070の版の照合に使うため。推定しない）。
- 結果1つ（`results`の1件）から、finding（ADR-069）を1件作る。
  - 対象: `kind`が`fail`（ない場合の既定）で、`level`が`none`でないもの。ほかの結果（`pass`・`review`など）はfindingにせず、その入力の`other_kinds`（件数）に数える。
  - 規則: `standard`は規格の名前、`edition`は`tool_version`、`rule_id`は結果の`ruleId`、なければ`rule.id`、なければ`rule.index`・`ruleIndex`が指す`tool.driver.rules`の`id`（SARIFが規則を示す方法の順。§3.27.5）。どれもなければ`invalid_evidence`。
  - `severity`: `level`（`error`・`warning`・`note`）。なければ規則の`defaultConfiguration.level`、それもなければ`warning`（SARIFの既定。§3.27.10）。
  - `message`: `message.text`。なければ`message.id`を規則の`messageStrings`、次に`tool.driver.globalMessageStrings`で引き、`{n}`を`arguments`で置き換える（§3.11）。どれもなければ`invalid_evidence`。
  - 位置: `locations`の最初のもの（検出した場所。§3.27.12）の`physicalLocation`。パスは`artifactLocation`の`uri`（`index`なら`artifacts`のそれ）。`file:`の絶対URIはそのパス、`uriBaseId`のある相対URIは`originalUriBaseIds`で絶対パスに直す。基準のない相対URIは、ADR-074の`.su`と同じ一つの規則（その構成のコンパイルコマンドの`directory`のそれぞれからたどり、`--root`の下に実在するファイルにちょうど一つ当たる）で決める。行は`region.startLine`、列は`region.startColumn`（なければ1。§3.30.5）を、`run.columnKind`（既定は`utf16CodeUnits`）に従い、そのファイルの行の内容からADR-004のバイト位置に直す。`macro`はnull（展開の情報がない）。
  - 対応しない結果: 位置がない、行がない、パスが決まらない、解析したファイルでない、行・列がそのファイルの範囲の外（ツールが別の版のソースを見た）。findingにせず、その入力の`unmatched`（件数）に数える。ADR-074の`unmatched_lines`は、種類によらない`unmatched`（`.su`では対応しなかった行の数）に名前を改める。
  - 含む関数: その構成で、そのファイルの関数のうち、レコードの範囲（関数の開始から本体の終わりまで）に位置が入るもの。なければnull。
  - 除外: `[[rules.exclusions]]`（ADR-069）を取り込んだfindingにも同じく当てる（`rule`は`cppcheck:nullPointer`の形）。当たらず、結果の`suppressions`に`status`が`accepted`（ない場合の既定）のものがあれば、`suppression`は`reason`がその`justification`（なければnull）、`exclusion`がnull。`[[rules.exclusions]]`の`rule`の規格は、`lcm`・`clang`か、その解析のどれかの構成に指定した規格の名前でなければ`invalid_config`。
  - 同じfinding: 同じ構成・規格で、（パス、行、列、`rule_id`、`message`）が同じ結果は、1つの入力の中では件数のまま、複数の入力にあれば件数の最大を取る（翻訳単位ごとのログがヘッダーの同じ結果を重ねて書くため。ADR-024と同じ考え方）。findingは`evidence_input`（その結果のあった入力のID。複数なら最小。`lcm`・`clang`のfindingではnull）を持つ。
- 可用性: 取り込みは解析の状態（`analysis_status`、`--require-complete`）とADR-069の`findings_availability`を変えない（`findings_availability`は`lcm`・`clang`の規則が調べたかを表す）。`lcm`は外部ツールがどのファイルを調べたかを知らないので、取り込んだ規格のfindingがないファイルを「調べて0件」とは言わない。`lcm findings`の`counts`は取り込んだ規格の結果をそのまま数え、`unexamined`は変えない。
- `lcm findings`の`fail_on`（ADR-070）: 取り込んだ規格の`standard:rule_id`も書ける。規格が`lcm`・`clang`でなく、読むスナップショットの`evidence_inputs`のどの`sarif`の規格でもなければ`invalid_config`（`rules.fail_on[i]`）。取り込んだ規格の`rule_id`は照らさない（ツールの規則の一覧を`lcm`は持たない）。
- 読み方: ログは1つずつ読み、結果をパスごとに解析の作業用の表（ADR-072）に置き、各ファイルを保存する時にfindingにする（ADR-074の`.su`と同じ）。
- 版: スナップショットのスキーマ、SQLiteのスキーマ（`evidence_input`の列、findingの`evidence_input`）、`lcm findings`の出力のスキーマを上げる。エンジンの結果とキャッシュのキーは変えない。`lcm.toml.example`に`sarif`を足す。
- 補足（2026-12-29、S32の実装とレビューから）:
  - `uriBaseId`があっても`originalUriBaseIds`に定義のない相対URI（`%SRCROOT%`など、読む側が基準を与える前提のログ）は、基準のない相対URIと同じ一つの規則で決める（`lcm`はその基準を知らないので、基準がないのと同じ）。`file:`以外のスキームと、`localhost`以外のホストの`file:`は、パスが決まらないので`unmatched`。
  - `message`の`{n}`の置き換え（§3.11.5）は、`text`から取った場合も`messageStrings`から取った場合も同じく行う（`arguments`がなく`{n}`もなければそのまま。`{n}`に対応する引数がなければ`invalid_evidence`）。
  - `rule.standard`はスキーマでは文字列（`lcm`・`clang`・利用者の名前）。`suppression`は`reason`と`exclusion`のどちらもnullを取り得る（SARIFの除外で理由のないもの）。
  - `evidence_inputs`のIDは、構成、種類（`stack_usage`、`sarif`の順）、パス、`run`の順に0から振る。`standard`・`run`・`other_kinds`は`stack_usage`ではnull。
  - 指定したディレクトリがなければ`invalid_sarif`（終了10。`--stack-usage`の`invalid_stack_usage`と同じ）。`region.startLine`が0なら行がないとして`unmatched`。UTF-8でない行で列が1でなければ、列をバイト位置に直せないので`unmatched`。
  - 含む関数は、その構成でコンパイルされた関数のうち、記録の範囲（両端を含む）に位置が入るもので、複数なら開始が最も後のもの。取り込んだfindingは、その構成の`findings_availability`が利用不可のファイルにも付ける（外部ツールが調べた結果で、`lcm`が調べたかとは別）。
  - `[[rules.exclusions]]`の規格の検査は、構成の`sarif`の規格が決まる`lcm analyze`の時に行う（設定を読むだけの時は形だけを見る）。
  - 波括弧（2026-12-29、OASISの仕様§3.11.5を確かめて）: `text`にもプレースホルダを置ける（上のとおり）。同じ節が`{`・`}`を`{{`・`}}`と書くと決めているので、`arguments`の有無によらず元に戻す（左から1回だけ読む）。`arguments`がないときの`{0}`と、組にならない波括弧は、書かれたまま残す（Cの`{0}`を書き写すツールがあるため）。
- この決定に含めないもの: `codeFlows`・`relatedLocations`・`fixes`・`partialFingerprints`・`baselineState`の取り込み、`taxonomies`（MISRAなどの規格への対応付け。ADR-073）、2つめ以降の`locations`、外部ツールを`lcm`から起動すること、取り込んだ規格の規則の一覧の検査。

## ADR-077: カバレッジの取り込み（`COVERAGE_LINES`、`COVERAGE_BRANCHES`、P4）

### 決定（2026-12-29。ロードマップP4「gcov等のカバレッジ」と完了条件「推定値と測定値を区別できる」。ADR-074の外部証跡の土台）

- 形式はLCOVのトレースファイル（`*.info`）だけとする。gcov（`lcov`・`gcovr`）とLLVM（`llvm-cov export -format=lcov`）のどちらからも作れるため、コンパイラごとのアダプターを作らずに済む。`lcm`はテストもこれらのツールも起動しない。
- 指定: `[[profiles]]`の`coverage`（ディレクトリの配列。その下の`*.info`をすべて読む）と`--coverage NAME=DIR`。規則はADR-074の`stack_usage`・`--stack-usage`と同じ。ディレクトリがなければ`invalid_coverage`（終了10）。
- 読むもの: `SF`から`end_of_record`までの`DA`（行、実行回数）と`BRDA`（行、ブロック、枝、通った回数。`-`は0回）。形式にあるほかのキーは使わない。形式にないキーと、形の違う行は`invalid_evidence`（ファイルと行番号を示す）。
- パスはADR-074の一つの規則で決める。同じ構成の中で同じファイルの記録が複数あれば（翻訳単位ごと、テストごと）、同じ行、同じ枝（行・ブロック・枝）の回数を足す。
- 対応しない記録: 解析したファイルでないもの、行がファイルの範囲の外のもの。その入力の`unmatched`に、`DA`と`BRDA`の行の数で数える。
- 値（構成ごと、`scope`は`EXT`、entityは`function`と`file`、比率。分子と分母を保存する）:
  - `COVERAGE_LINES`: 分母は`DA`のある行の数、分子はそのうち回数が1以上の行の数。関数では、関数のレコードの範囲（開始から本体の終わりまで）にある行。
  - `COVERAGE_BRANCHES`: 分母は`BRDA`の枝の数、分子はそのうち回数が1以上の枝の数。範囲は同じ。
- 可用性（最初に当たったもの）:
  1. 関数は同じ構成の`E_COMPLEXITY`、ファイルは同じ構成の`FUNCTION_COUNT`のEが利用できなければ、その可用性と理由。
  2. その構成に`coverage`がない、または範囲に`DA`がなければ`not_available/missing_evidence`（実行されなかったのか、計測されなかったのかを区別できないため、0にしない）。
  3. `COVERAGE_BRANCHES`で、範囲に`BRDA`がない場合: そのファイルのどこにも`BRDA`がなければ`not_available/missing_evidence`（枝を出力しない設定と区別できない）、あれば`not_applicable`（分岐がない）。
  4. それ以外は値。
- 値は`measured: true`と、元になった入力のIDの`evidence_inputs`を持つ（`estimated`は付けない）。`evidence_inputs`の種類は`coverage`、`tool`・`tool_version`はnull（LCOVは書かない）。IDの種類の順は`stack_usage`、`sarif`、`coverage`。
- 集計は比率（`sum(分子) / sum(分母)`、ADR-040）。ファイル・ディレクトリの集計はファイルの値から作る（関数の値と二重に数えない）。
- 記録は届いた順に解析の作業用の表に置き、値は各ファイルを保存する時に作る（ADR-072、ADR-074と同じ）。
- 版: スナップショットとSQLiteのスキーマを上げる。エンジンの結果とキャッシュのキーは変えない。カタログの2指標を`implemented`にし、`lcm.toml.example`に`coverage`を足す。
- 補足（2026-12-29、geninfoの文書「TRACEFILE FORMAT」を確かめて）:
  - 使わないキー（`TN`、`VER`、`LF`・`LH`、`BRF`・`BRH`、`FN`・`FNDA`・`FNF`・`FNH`・`FNL`・`FNA`・`FNM`・`FNC`・`FNCF`・`FNCH`、`MCDC`・`MCF`・`MCH`）、`#`で始まる行、空行は、どこにあっても中身を見ない。`KF`は`SF`と同じ。ほかのキー、区間の外の`DA`・`BRDA`・`end_of_record`、区間の中の`SF`、閉じていない区間は`invalid_evidence`。
  - `SF:[番号,]パス`: 先頭の「数字とカンマ」は番号として除く。
  - `DA:行,回数[,[チェックサム][,終わりの行]]`: チェックサムと終わりの行は使わず、`行`だけを数える。
  - `BRDA:行,[e][f][U]ブロック[^位置],枝,回数`: 枝は文字列のことがありカンマも含むので、回数は最後のカンマの後ろから読む。同じ枝は（行、ブロック、位置、枝）が同じもの。`e`（例外）と`f`（fallthrough）は普通の枝として数える。`U`（到達しない）がどれかの記録に付く枝は、分母にも分子にも入れない（除いた後に範囲に枝がなければ、上の3の「範囲に`BRDA`がない」と同じ）。
- 補足（2026-12-29、S33の実装から）: `measured: true`と`evidence_inputs`は値（available）にだけ付ける。値の`evidence_inputs`は、その分母に数えた記録のある入力。作業用の表は回数ではなく「1回以上か」を持つ。「ファイルに`BRDA`があるか」は`U`の枝も数える（枝を出力する設定だと分かるため）。行0、負の回数、数でない終わりの行は`invalid_evidence`。
- この決定に含めないもの: 関数の実行の有無（`FN`・`FNDA`）、MC/DC、gcovのJSONと`.gcda`・`.profdata`の直接の読み込み、ログと解析したソースの版の一致の検査、テストごとの値。

## ADR-078: 呼び出しの経路での最悪のスタック量（`STACK_PATH_ESTIMATE`、P4、Issue #82）

### 決定（2026-12-29。利用者の決定（#82のA）。ADR-074の`STACK_ALLOCATION_ESTIMATE`とADR-075のグラフから求める）

- `STACK_PATH_ESTIMATE`（関数、構成ごと、`scope`は`EXT`、単位bytes、新しい指標）: その関数自身のフレーム（`STACK_ALLOCATION_ESTIMATE`）と、`function`の辺の呼び出し先それぞれの`STACK_PATH_ESTIMATE`のうち最大のものの和。呼び出しのない関数は自分のフレーム。値は推定値（`estimated: true`）で、`evidence_inputs`はたどり着く関数（自分を含む）の値の入力の和集合（IDの順）。
- 可用性はこの順で決める（最初に当たったもの）。
  1. その関数・構成の`STACK_ALLOCATION_ESTIMATE`が利用不可なら、その可用性と理由。
  2. ADR-075の可用性の2〜5（`incomplete_call_graph`、`ambiguous_call_target`、`recursive_call_path`、`indirect_call_path`）を同じ規則で。
  3. たどり着く関数（自分を含む）のどれかが`external`の辺を持てば`unknown/external_call_path`（新しい理由）。ライブラリ関数のフレームは`.su`にないため。ライブラリもソースごと解析し`.su`を渡せば、その呼び出しは`function`の辺になり値が出る。
  4. たどり着く関数（自分を除く）のどれかの`STACK_ALLOCATION_ESTIMATE`が利用不可なら、`unknown/unbounded_dynamic_stack`、`not_available/missing_evidence`、それ以外（`unknown/incomplete_stack_evidence`、新しい理由）の順で、当たる種類のうち最初のもの。
  5. それ以外は値。
- 必須範囲: `external_call_path`は外（ADR-006の補足、#84）。`incomplete_stack_evidence`は範囲に入る。
- 求める場所: ADR-075と同じく、構成のすべての関数がそろった後に同じグラフで求める。関数ごとの`STACK_ALLOCATION_ESTIMATE`（値・可用性・入力）は、各ファイルを保存する時に作業用の表に置いて読む（ADR-072）。
- カタログ: `STACK_PATH_ESTIMATE`を足す（P4、`implemented`、scope `EXT`、entity `function`、構成必須true、単位bytes、集計は`extrema`）。
- 版: スナップショットのスキーマを上げる（新しい理由と指標）。SQLite、エンジンの結果、キャッシュのキーは変えない。
- この決定に含めないもの: 割り込みの入れ子によるスタックの重なり、ISRごとの合計、ライブラリ関数のフレームを設定で与えること（#82のC）、関数ポインタの行き先の推定、最悪の経路の一覧の出力。

## ADR-079: リンク後のELFから読む領域サイズ（`TEXT_SIZE`、`DATA_SIZE`、`BSS_SIZE`、`BINARY_SIZE`、P4）

### 決定（2026-12-29。ロードマップP4「リンカマップ」「text、BSS、data領域」、FR-017、ADR-074の外部証跡の土台）

- 入力はリンカマップではなく、リンクした結果のELFファイルとする。
  - リンカマップは形式がリンカごとに違い、公開された共通の形式がない。リンカごとのアダプターと、セクション名を種類に直す表が要り、表にない名前は間違うか分からないままになる。
  - ELFは、組み込みで使うコンパイラの多くが出力し、セクションの種類が名前ではなくフラグで書かれている。一つの読み取りで済み、名前の表が要らない（ADR-076のSARIF、ADR-077のLCOVと同じ考え方）。
  - マップにしかないもの（オブジェクトファイルごとの内訳）は、カタログの4指標には要らない。
  - ロードマップP4とM5の「リンカマップのセクション名を正規化できる」は、「ELFのセクションを、名前によらずtext・data・bssに分類できる」に置き換える。
- 指定: `[[profiles]]`の`artifacts`（ELFファイルの配列。設定ファイルからの相対パス）と`--artifact NAME=FILE`（繰り返し可。指定した構成の`artifacts`を置き換える。ADR-074の`--stack-usage`と同じ規則）。ファイルがない、または同じ構成に同じファイルが二度あれば`invalid_artifact`（終了10）。
- 読み取りはRustの`lcm-evidence`に書き、依存を増やさない。32・64ビット、リトル・ビッグエンディアンのELFヘッダー、セクションヘッダー、セクション名の表だけを読む（セクション数・名前の表の番号が拡張形式のものも含む）。ファイル全体をメモリに置かず、ハッシュは流しながら求める。
  - ELFでない（PE、Mach-O、HEX、アーカイブなど）、セクションヘッダーがない、ヘッダーの位置や大きさがファイルに収まらない場合は`invalid_evidence`（ファイルと理由を示す）。
- 分類: `SHF_ALLOC`の付いたセクションだけを、この順で分ける。
  1. 種類が`SHT_NOBITS`なら`bss`。
  2. `SHF_EXECINSTR`が付くか、`SHF_WRITE`が付かなければ`text`（読み取り専用データを含む）。
  3. それ以外は`data`。
- 値（構成ごと、`scope`は`EXT`、単位bytes、entityは新しい種類`artifact`）: `TEXT_SIZE`・`DATA_SIZE`・`BSS_SIZE`はその分類のセクションの大きさの和。`BINARY_SIZE`は`TEXT_SIZE + DATA_SIZE`（ファイルの中身から実機に置かれる量）。ELFファイル自体の大きさは、デバッグ情報の有無で変わるので使わない。セクションの間の詰め物は含めない。
  - 値は`measured: true`と、そのファイルを指す`evidence_inputs`を持つ。該当するセクションがなければ0（セクションの一覧があるので、ないことが分かる）。
  - `artifacts`の指定がない構成には`artifact`がなく、値も作らない（ほかのentityと同じ。`--require-complete`には影響しない）。
- entity `artifact`: IDは`evidence_inputs`と同じ規則のパス、同一性は（パス、構成）。スナップショットの最上位に`artifacts`（構成ID・パスの順）を足し、それぞれが`evidence_input`のID、`sections`（`SHF_ALLOC`のもの。ファイルの順に名前・大きさ・分類）、`values`（ほかのentityと同じキー）を持つ。`evidence_inputs`の種類は`artifact`（種類の順の最後）、`tool`・`tool_version`はnull（ELFはリンカの版を決まった形で書かない）、`unmatched`は0。
- SQLite: `artifact`とそのセクションの表を足し、値は`metric_value`に、関数・マクロ・型と同じ形で置く（ソースファイルに属さない値になる）。
- 使えるところ: `lcm compare`（パスと構成で対応させる）、`lcm gate`の規則のentity `artifact`（ROM・RAMの上限の検査。例外は`path`と`metric`で指定し、`symbol`は付けない）、それらのCSV・HTML・SARIF。
- 集計: `lcm report`では集計しない（`no group aggregate`。要求されたら今の未対応の指標と同じエラー）。一つの構成の複数の成果物は、別々に書き込むものか、同じものの別の形か分からず、和に決まった意味がないため。カタログの`artifact size`の行から4指標を移す。
- 版: スナップショットとSQLiteのスキーマを上げる。エンジンの結果とキャッシュのキーは変えない。カタログの4指標を`implemented`、entity `artifact`、構成必須trueにし、`lcm.toml.example`に`artifacts`を足す。
- 補足（2026-12-29、S34の実装から）:
  - 受け付けるのは`e_type`が`ET_EXEC`か`ET_DYN`のものだけで、ほかは`invalid_evidence`。リンク前のオブジェクト（`ET_REL`）では、COMMONシンボルの領域がまだセクションになく、`BSS_SIZE`が小さく出ることがあるため。同じ`ET_REL`のカーネルモジュール（`.ko`）も対象にしない。
  - セクション名の表がない（`e_shstrndx`が`SHN_UNDEF`）ファイルは受け付け、`sections`の名前は空文字列とする（分類は名前を使わない）。
  - `SHF_ALLOC`の付いた`SHT_NOBITS`でないセクションの中身がファイルに収まらなければ`invalid_evidence`（切れたファイル）。
  - デバッグ情報だけを分けたファイル（`objcopy --only-keep-debug`）は、割り当てるセクションが`SHT_NOBITS`になるため、`BSS_SIZE`に入る。書かれているとおりに読み、見分ける仕組みは作らない。`lcm.toml.example`に、書き込むELF本体を指定すると書く。
- この決定に含めないもの: リンカマップ、オブジェクトファイル・関数ごとの内訳、メモリ領域（ROM・RAMの範囲）との対応、起動時にRAMへコピーされる`data`を二重に数えること、ELF以外の形式、ELFと解析したソースの版の一致の検査。

## ADR-080: struct/unionの配置の証跡（`clang_record_layout`、Issue #10の残り）

### 決定（2026-12-29。ADR-008「size/alignment/member offsetはprofileのClang target layoutから`clang_record_layout`証跡として出力する」、FR-039）

- `record`エンティティ（ADR-054）に、構成ごとの配置の配列`clang_record_layout`（構成の順）を持たせる。指標ではなく証跡なので、カタログには足さない。項目名に`clang`を付け、Clangの計算であることが値だけを見ても分かるようにする。
- 要素: `build_profile_id`、`availability`、`unavailable_reason`、`size_bytes`、`alignment_bytes`、`members`。利用不可なら`size_bytes`・`alignment_bytes`・`members`はnull（0や推定値で埋めない）。
  - `size_bytes`・`alignment_bytes`はClangの`ASTRecordLayout`の大きさと配置の境界（`packed`・`aligned`、`#pragma pack`、`-fpack-struct`など、Clangが解釈したものを反映する）。
  - `members`は定義の`FieldDecl`の順。それぞれ`name`（匿名の入れ子と名前のないビットフィールドはnull）、`offset_bits`（このrecordの先頭から）、`size_bits`（ビットフィールドは宣言した幅、ほかは型の大きさ。可変長の末尾配列は0）、`bit_field`（真偽）。配置を決める宣言をすべて出すので、`TYPE_MEMBER_COUNT`が数えない名前のないビットフィールドも含む。匿名の入れ子の中のmemberは、入れ子のrecordに属する。
- 可用性: 同じrecord・構成の`TYPE_MEMBER_COUNT`のEと同じ（ADR-059）。加えて、読んだ翻訳単位によって配置のどこかが違えば`unknown/translation_unit_dependent`（同じヘッダーを違う`#pragma pack`の下で読んだ場合など。memberの数が同じでも配置は違い得る）。
- 必須範囲（ADR-006）: `clang_record_layout`は指標ではないので、`status`と`--require-complete`には数えない。
- 商用コンパイラ・GCCの配置との一致は主張しない。`docs/agent-integration.md`とスキーマの説明にそう書く。
- 異なる構成の配置を比べる・集計する出力は作らない。`lcm compare`・`gate`・`report`・CSV・HTMLの対象にしない（`lcm analyze`のJSONと`--db`だけ）。
- 保存: SQLiteに配置とそのmemberの表を足し、同じ形で読み戻せるようにする（ADR-017）。翻訳単位の観測は解析の作業用の表に置く（ADR-072）。
- 版: エンジンの結果、スナップショット、SQLiteのスキーマを上げる。エンジンの結果の版はキャッシュのキーに入っているので、古い結果は再利用されない（ADR-056）。
- この決定に含めないもの: 詰め物の量や並べ替えの提案、配置の変化の検出、構成の間の比較、マクロの中に書かれた定義と解析対象の外の型の配置、enumの大きさ、DWARFとの照合。

## ADR-081: 1.0より前は互換性のためのコードを持たない

### 決定（2026-12-29、利用者の指示）

- 1.0を出すまで、古い版のデータ・入力・出力を読むためのコード（移行、旧い項目の読み替え、別名、版ごとの分岐）を持たない。0.xの間は、開発元のほかに利用者がいない。残すほど、変更のたびに直す場所と試験が増える。
- SQLite（ADR-017の改訂）: スキーマは`crates/lcm-storage/src/schema.sql`の1つだけとする。変えるときはこのファイルを直し、`SCHEMA_VERSION`を上げる。ツールの版と違う版のファイルは、古くても新しくても、1バイトも変えずに終了コード40で拒否し、新しいファイルへ解析し直すよう示す。版1から23までの移行は削除する。
  - 表は実際に書く形で定義する。移行のためだけにあった既定値、null可の列、一部の行だけに掛かる索引は持たない（関数・マクロのIDの一意性は表の`UNIQUE`にする）。
- 拒否は互換性のコードではないので残す: SQLite・設定・要求・キャッシュの版の検査と、版の違うスナップショットの比較の拒否（`lcm compare`・`gate`・`findings`の終了32）。違う版を黙って読めば、誤った値になるため。
  - `--allow-incompatible`も残す。古い形を読む機能ではなく、保存済みの2つのスナップショットの間で、式や外部ツールの版が違うことを承知で比べる指定である。
- リリースノートに、前の版のデータベースを開けないことと、解析し直す手順を書く。
- 1.0から後の互換性（移行を持つか、どの版から読むか）は、1.0を出す前に決める。製品化マイルストーン§9・§10のスキーマ移行の試験は、1.0の後の版から掛ける。

## ADR-082: 定義と同じ宣言で付けたtypedefの別名を記録する（`aliases`、Issue #10の残り）

### 決定（2026-12-29。ADR-008・FR-039のtypedef alias）

- 組み込みのCでは`typedef struct { … } GPIO_TypeDef;`のようにタグのない定義が多く、`name`がnullになって、どの型か出力から分からない。`record`エンティティ（ADR-054）に`aliases`を足す。
- 範囲: 本体を持つ定義が、宣言指定子に`typedef`のある宣言に書かれているとき、その宣言の宣言子のうち、名前だけのもの（ポインタ・配列・関数の宣言子でないもの）の名前。読む順で、同じ名前は一度。例: `typedef struct { int v; } a_t, *p_t;`は`["a_t"]`。全条件アームの名前を含む（ADR-054と同じ）。
  - 本体の中に書かれた入れ子の定義は、外側の宣言の別名を持たない。
  - 別の宣言で付けた別名（`typedef struct foo foo_t;`、`typedef foo_t bar_t;`）は記録しない。これらの定義はタグか、同じ宣言の別名で見分けられる。どの定義を指すかは展開前には決まらない（ADR-054の`TYPE_NESTING_DEPTH`と同じ理由）。
- 形: 名前の配列。別名がなければ空の配列。展開前に決められなければnull（推測しない）。決められないのは、宣言の終わり（`;`）や宣言子の区切りがアームによって違うとき、一つの宣言子に裸の識別子が二つ以上あって、どれが名前か分からないとき（`} PACKED a_t;`）。`__attribute__((…))`のような、識別子と括弧のグループは読み飛ばす（ADR-054の`name`と同じ規則）。
- 求める場所: 展開前の走査（ADR-054）だけ。構成によらず一つで、`compile_commands.json`がなくても出る。
- 出すところ: スナップショットの`records[]`と、`lcm report --group-by record`の行の`record`（JSON・HTML・CSV）。
- `lcm compare`・`lcm gate --base`・`gate`の例外など、recordをタグの名前で対応・指定する所では、タグがnullで`aliases`に名前があれば、その最初の名前を名前として使う。`name`の値は変えない（タグと別名を混ぜない）。
- 版: エンジンの結果、スナップショット、SQLiteのスキーマを上げる。`report`の出力のスキーマも直す。
- この決定に含めないもの: 別の宣言で付けた別名、`enum`・関数ポインタの別名、マクロの展開で現れる定義、別名をノードや別entityにすること。

## ADR-083: 一つの翻訳単位が同じ関数定義を複数回読むときのE（Issue #86）

### 決定（2026-12-29。ADR-022・ADR-024の抜けを埋める）

- 背景: `#define`を変えて同じファイルを二度`#include`し、一つの本体から名前の違う関数を作る書き方がある（Betaflightの`gyro.c`が読む`gyro_filter_impl.c`）。Clangの定義は二つだが、本体の`{`と`}`の物理位置は同じである。ADR-022は「同じ位置の定義は一つしかない」としながら、一つの翻訳単位に二つ現れる場合を決めていなかった。エンジンは対応を一つに決められず、S関数を`unmatched_function`とし、同じ位置の`effective_only`を二件返す。台帳（ADR-024、ADR-058）は一つの翻訳単位が一つの定義を一度だけ観測する前提なので、翻訳単位を二度記録し、解析の最後に保存が失敗して全ファイルの結果が失われた。
- 規則: 本体の`{`と`}`がどちらもファイル上に書かれていて、その物理位置が同じClangの定義は、一つの翻訳単位にいくつあっても一つの関数とする（ADR-022と同じ同一性）。S関数があればそれに対応させ、`effective_only`を別に作らない。S関数がなければ`effective_only`を一件にする。
- 値: まとめるのはエンジンで、一つの翻訳単位は一つの定義について一件だけを返す。翻訳単位の一致を判定する値（ADR-024のEの値一式と`MACRO_TRACE_COVERAGE`の分子・分母）が、すべての読み込みで同じならその値。違えば、その翻訳単位のEを`unknown/inclusion_dependent`（新しい理由。同じ翻訳単位の中で、読み込みによって値が違う）とし、違う値とClangの名前を示す警告の診断を出す。最大や最初の値は選ばない。
  - 翻訳単位をまたぐ規則は変えない。どれかの翻訳単位が`inclusion_dependent`なら、ADR-024の「利用不可の翻訳単位があればその理由」に当たる。
  - 主ファイルの関数（ファイルが自分自身を読む場合）にも同じ規則を使う。
- 名前: Clangの名前が読み込みで違えば、構成で違うときと同じく`effective_name`はnullとし、警告の診断を出す（ADR-022）。
- 関数の列挙（呼び出し、アクセス、ISRの根拠、finding、マクロの寄与）と、それから求める値は、ヘッダーの関数を複数の翻訳単位が読んだときの各ADRの規則を、読み込みごとに当てる。呼び出し先としては、どの名前で呼ばれてもこの一つの関数を指す。
- `compiled`（ADR-058）は、翻訳単位を一度だけ記録する。台帳と保存の側で重複を捨てる処理は足さない（食い違いを隠すため）。
- 必須範囲（ADR-006）: `inclusion_dependent`は`translation_unit_dependent`と同じく範囲に入る。
- 保存の一意性の違反（内部エラー）は、どのファイルのどの関数かを示す（ADR-025の`DuplicateEntity`と同じ）。
- 版: 理由が増えるので、エンジンの結果とスナップショットのスキーマを上げる。
- この決定に含めないもの: 読み込みごとの値の出力、読み込みごとの別entity、マクロ展開から来る波括弧の定義（位置と名前で分かれる。ADR-024の補足のまま）。

## ADR-084: ARMのベアメタル用GCCのコマンドでは、enumの大きさをGCCの既定に合わせる（Issue #87）

### 決定（2026-12-29。ADR-016の、GCCのコマンドを受け付ける範囲の補足）

- 背景: `argv[0]`が`arm-none-eabi-gcc`なら、Clangのドライバーと同じく接頭辞からターゲットを決めている。しかし、このGCCはenumを値の入る最小の整数型にし（AAPCS）、Clangは同じターゲットでもintの大きさにする。GCCが通すコード（enumを返す関数と`unsigned char`を返す関数の型の一致）が`frontend_error`になり、その翻訳単位が読むヘッダーの関数まで利用不可になる。エラーにならなくても、`sizeof`とenumを含む構造体の配置（ADR-080）が実際のビルドと違う。
- 規則: 次をすべて満たすとき、Clangに`-fshort-enums`を渡す。コマンドの引数より前に置き、コマンドに`-fshort-enums`・`-fno-short-enums`があればそれに従う。
  1. `argv[0]`のプログラム名が、ターゲットの接頭辞の付いたGCC（`gcc`、`gcc-13`、`gcc.exe`など）である。Clangのコマンドはそのまま（Clangの既定が実際のビルドである）。
  2. そのターゲットがARM（Thumbを含む）のEABIで、OSがない（`arm-none-eabi`など。`arm-linux-gnueabi`はintの大きさ）。
  3. コマンドに`-mabi=`がないか、最後の`-mabi=`が`aapcs`である。
- 推測ではなく、GCCがこのターゲットについて決めている既定である。設定で切り替える項目は作らない（コマンドの引数で指定できる）。
- 合わせるのはこの一つだけとする。GCCとClangでほかに違う既定（`int32_t`の元の型がGCCでは`long`、`int_fast8_t`・`int_fast16_t`の大きさなど）は、Clangに指定する方法がないので、`docs/agent-integration.md`に既知の違いとして書く。
- ほかのターゲットの既定の違いは、実際のコードで誤った結果になる例が見つかったときに、それぞれ決める。
- 版: 同じコマンドの結果が変わるので、エンジンの結果の版を上げる（キャッシュの古い結果を使わない）。出力の形は変えない。
- この決定に含めないもの: GCCを起動して既定を調べること（ADR-005）、GCCの定義済みマクロの取り込み、フロントエンドのエラーがヘッダーの関数に及ぶ範囲（ADR-024のまま）。

## ADR-085: ファイルスコープの変数の参照の記録と、変更の影響範囲（`variable`、`lcm impact`、Issue #89の1段目）

### 決定（2026-12-29。FR-041。ADR-044・ADR-046・ADR-055の次。分類はADR-086）

- 背景: 関数の`GLOBAL_ACCESS_COUNT`は数だけ、`symbol_references`の`data`はファイル単位で読み書きの区別がない。どの関数がどの変数を書き、どの関数がそれを読むかが分からないので、変数を通した影響（呼び出しのグラフに現れないつながり）を答えられない。
- 進め方: 関数と変数の参照を事実として保存し、影響範囲も分類も保存した事実から求める。解析は再実行しない。
- 参照の観測（構成ごと、展開後のAST）: ファイルスコープの変数（`extern`宣言とファイルスコープの`static`を含む。関数内の`static`は含めない）を名前で参照する式。集める場所はADR-055と同じ（関数の本体の評価される木と、ファイルスコープの変数・`static`のローカル変数の初期化子）。
- 使い方（`usage`）: 参照の式から外側へ、括弧、member参照`.`、配列型への添字、`*&`の組をたどり、最後にその値がどう使われるかで決める。
  - `read`: 値を読む変換（ADR-065の読み出し）。値を捨てる式（`(void)x;`）も含む。
  - `write`: 単純代入の左辺。
  - `read_write`: 複合代入の左辺と、`++`・`--`の対象。
  - `address_const`: アドレス（配列のポインタへの変換を含む）が、`const`の付いた型へのポインタに、そのまま暗黙に変換されるもの（`const`のポインタを受け取る関数へ渡す、など）。
  - `address`: それ以外の形でアドレスを取るもの。
  - ポインタの変数を通した先（`p->x = 1`）は、`p`の`read`である。ポインタの指す先の変数は推定しない。
  - 構造体の変数は、memberごとではなく変数全体で一つとする。
- 記録: （構成、参照する関数。初期化子ならnull、変数の名前、参照先の種類、参照先のファイル、使い方）の異なる組を1件とする。数は持たない。参照先の決め方と種類（`file`・`external`・`ambiguous`）はADR-055の規則のまま。ヘッダーの関数は、翻訳単位ごとの組の和を取る（ADR-046の辺と同じ）。
  - ファイルの`variable_references`としてJSONとSQLite（新しい表）に同じ形で持つ。
  - ADR-055の`symbol_references`の`data`は同じ事実なので消し、`symbol_references`には関数の`address`だけを残す。`DATA_COUPLING`・`EXTERNAL_SYMBOL_COUNT`の値と、モジュールのグラフ（ADR-057）の`data`の辺は変わらない。モジュールのグラフは新しい表から読む。
- entity `variable`: 解析したファイルにある、ファイルスコープの変数の定義（仮定義を含む。ADR-051で集めるもの。内部リンケージのものも集める）。同一性は（ファイル、名前）。ファイルの`variables`に、ID、名前、定義の位置、構成ごとの性質を持つ。
  - 構成ごとの性質: 内部リンケージか、`const`か（最も外側の型。配列は要素の型）、`volatile`か（同じ）、`kept`（`used`・`retain`・`weak`の属性のどれかがある。名前の参照がなくても外から使われ得る）、`copied`（内部リンケージの定義がヘッダーにあり、その構成の2つ以上の翻訳単位が読む。翻訳単位ごとに別の実体になる）。
  - 指標（`scope`は`I`、構成ごと、単位count）: どれもその変数を参照先とする`file`の参照から数える。
    - `VARIABLE_FUNCTION_COUNT`: 参照する異なる関数の数。
    - `VARIABLE_FILE_COUNT`: 参照が書かれている異なるファイルの数（初期化子を含む）。
    - `VARIABLE_WRITER_FILE_COUNT`: `write`か`read_write`の参照が書かれている異なるファイルの数。名前で書くものだけを数える（アドレスを通した書き込みは含まない。`address`の参照があるかは記録で分かる）。
  - 可用性（最初に当たったもの）: その構成でコンパイルされなければ`not_applicable`または`not_available/missing_build_profile`（ADR-059と同じ）。その名前への`ambiguous`の参照があれば`unknown/ambiguous_definition`。外部リンケージで、その構成のどれかの翻訳単位の解析が完全でなければ`unknown/incomplete_symbol_references`（ADR-046の`FAN_IN`と同じ考え方。内部リンケージは、定義を読む翻訳単位だけを見る）。それ以外は値。
  - `lcm compare`・`lcm gate`・`lcm report`では、ほかのentityと同じに扱う（集計はfunction distributionと同じ分布）。`lcm gate --base`で「複数のファイルから書く変数を増やさない」を検査できる。
- コマンド`lcm impact --db PATH [--snapshot ID] (--variable [FILE:]NAME | --function [FILE:]NAME) [--config PATH] [--format json|csv|html]`: 変更の影響範囲を、根拠とともに一覧にする。
  - `--variable`: その変数を参照する関数・初期化子を1行ずつ。解析したファイルに定義のない変数（`external`）も名前で引ける。
  - `--function`: 次の二つを1行ずつ。
    - `relation: "caller"`: その関数を直接呼ぶ関数（ADR-046の辺）。
    - `relation: "variable"`: その関数が`write`・`read_write`・`address`で参照する変数を、`read`・`read_write`・`address_const`・`address`で参照するほかの関数・初期化子。根拠として変数と、両側の使い方を持つ。
  - 行のキー: `relation`、`build_profile_id`、`path`、`entity_id`、`symbol`、`module`（`--config`の`[[modules]]`。ADR-040。なければnull）、`variable`・`variable_path`、`usages`（行の側の使い方の一覧）、`changed_usages`（指定した関数の側の使い方の一覧。`--variable`と`caller`ではnull）。順は構成ID、`relation`、変数、パス、関数。
  - `result.counts`: 構成ごとの、行に現れる異なる関数・ファイル・モジュールの数。
  - `result.limits`: 構成ごとの、見落としがあり得る理由と該当するものの一覧。解析が完全でない翻訳単位、`ambiguous`の名前、対象の変数のアドレスを取る関数（その先の読み書きは追わない）、`copied`の変数、関数ポインタで呼ばれ得ること（指定した関数に`address`の参照がある）。空なら、解析した範囲では見落としの原因が見つかっていないという意味になる。
  - たどるのは1段だけとする。グローバル変数の多いプロジェクトでは、何段もたどると大半の関数に届き、答えにならない。次の段は、行の関数を指定してもう一度調べる。
  - 名前に当たる変数・関数がなければ`unknown_entity`（終了10）。同じ名前が2つ以上のファイルにあれば`ambiguous_entity`（終了10）として候補を示し、`FILE:`での指定を求める。
- ADR-056との関係: ここで出すのは人とエージェントが読む一覧で、解析し直す範囲を決めるためには使わない。ADR-056は変わらない。
- 値の決め方: 参照の観測は作業用の表（ADR-072）に置き、最後の翻訳単位の後にファイル順に求める。
- 版: エンジンの結果、スナップショットのスキーマ、SQLiteのスキーマを上げる。カタログに3指標とentity `variable`を足す。
- 補足（2026-12-29、E41の実装前の質問から）:
  - `address_const`の判定: 参照の式から、括弧とキャスト（暗黙・明示とも）をたどり、最後の型が`const`の付いた型へのポインタなら`address_const`とする（上の「そのまま暗黙に変換されるもの」はこれで置き換える）。`const`の配列や`&c`のように初めから指す先が`const`のもの、`memcpy(d, a, n)`の`a`、`strlen((const char *)a)`の`a`が当たる。`(int *)(const int *)a`、`(uintptr_t)a`、`a + 1`は`address`。明示のキャストも含めるのは、暗黙の変換と同じく、その型を通しては書けないことが書かれているため。
  - `asm`の被演算子: 出力の`=`は`write`、出力の`+`は`read_write`、読む変換のない入力（`"m"(x)`など）は`read`。
  - 関数の中の`extern`宣言の変数も参照に入れる（ADR-055と同じ）。
  - ヘッダーの参照は、翻訳単位で集合が違っても和をそのまま保存し、モジュールのグラフにも入れる。Eが利用できない関数の参照も、ADR-046の`calls`と同じく記録する。これまでは、集合が違うヘッダーの参照を保存せず、モジュールのグラフの`data`の辺を黙って落としていた。「変わらない」は、翻訳単位で参照が違わないファイルについての約束である。`DATA_COUPLING`・`EXTERNAL_SYMBOL_COUNT`の値と可用性は、どの場合も変わらない。
  - 定義の位置: 構成の中では、初期化子のある定義、なければ最初の仮定義。構成で違えば、最初の構成のもの。
  - ヘッダーの変数の性質（内部リンケージ、`const`、`volatile`、`kept`）が翻訳単位で違えば、違う性質だけnullとし、警告`translation_unit_dependent`を出す。内部リンケージが違えば、3指標を`unknown/translation_unit_dependent`とする。一つの翻訳単位の中では、同じ名前のファイルスコープの変数は一つしかなく、性質も一つに決まるので、`inclusion_dependent`（ADR-083）の扱いは作らない。
- 補足（2026-12-29、E41の実装中の質問から）:
  - 変数に戻る書き方: アドレスにした後（`&x`、配列のポインタへの変換）、括弧と、修飾子を除いて元と同じ型へのポインタへのキャスト、整数を足し引きする`+`・`-`のポインタの側をたどって`*`・`->`・添字に着けば、その変数（の一部）に戻ったとみなし、外側をたどり続ける（上の「`*&`の組」を置き換える）。`*a = 1`、`a->x = 1`、`*(a + 1) = 1`、`(&s)->x = 1`、`*(volatile int *)&x = 1`は、どれも`write`になる。Cでは`a[i]`は`*(a + i)`と同じ意味で、書き方によって書き込みが落ちてはいけないため。
  - 途中で指す型が変わるもの（`*(char *)&x`）、整数や変数を経るもの、条件式やコンマ式を経るものは`address`のまま。`*`・`->`・添字に着かない`a + 1`も`address`のまま。
  - 可用性の`unknown/ambiguous_definition`は、外部リンケージの変数だけに当てる。`ambiguous`の参照は外部リンケージの名前への参照で、`static`の変数を指さないため。
  - `symbol_references`は関数の`address`だけになるので、いつも同じ値になる`symbol_kind`と`usage`を消す。
- この決定に含めないもの: 構造体のmemberごとの参照、ポインタの指す先の推定、アセンブリ・リンカスクリプトからの参照、関数内の`static`変数、参照の位置の一覧、2段以上の影響の追跡、グラフの図。

## ADR-086: グローバル変数を、減らすのに要る作業で分ける（`lcm variables`、Issue #89の2段目）

### 決定（2026-12-29。FR-041。ADR-085の記録から求める）

- 目的: 数が多くて一つずつ見られないグローバル変数を、直すのに要る作業ごとに分け、件数と一覧で「どこから減らすか」を示す。総合点は作らない（重みに根拠がないため）。
- コマンド: `lcm variables --db PATH [--snapshot ID] [--base ID] [--config PATH] [--kind KIND]... [--format json|csv|html]`。保存したスナップショットを読み、解析は再実行しない。
- 1行はentity `variable`一つとする。直す対象はソースなので、その変数がコンパイルされるすべての構成の参照の和で分ける。ある構成で使わなくても、別の構成で使えば使うものとする。解析した構成の外のことは分からないので、結果に解析した構成のIDを並べる。
- 分類`kind`（上から見て最初に当たったもの一つ。「書く」は`write`・`read_write`、「参照」は名前の参照すべて）:

  | `kind` | 条件 | 要る作業 |
  |---|---|---|
  | `constant` | すべての構成で`const` | なし（書き換わらない） |
  | `multiple_writer_files` | 書くファイルが2つ以上 | 持ち主を決める設計の見直し |
  | `undetermined` | 下の理由のどれかがある | 理由を取り除いて解析し直すか、人が確かめる |
  | `unreferenced` | 参照がない | 消す候補 |
  | `never_written` | 書く参照と`address`がなく、`volatile`でない | `const`を付ける候補 |
  | `never_read` | 参照がすべて`write`で、`volatile`でない | 書き込みごと消す候補 |
  | `single_function` | 参照がすべて同じ一つの関数にある（初期化子からの参照がない） | 関数の中へ移す候補 |
  | `file_private` | 内部リンケージ | なし（すでにファイルに閉じている） |
  | `single_file` | 参照が一つのファイルだけ | そのファイルへ移して`static`にする候補 |
  | `single_writer_file` | 書くファイルが一つで、`address`がない | 読む側を関数経由にする候補 |
  | `writer_unknown` | 残り。`address`がある（アドレスを渡した先が書き得る）か、名前で書く所のない`volatile`（ハードウェアなどが書き得る） | 誰が書くかを人が確かめる |

  - `writer_unknown`の`reasons`は`address`・`volatile_without_write`のうち当たったもの。
  - `undetermined`の理由: `incomplete_symbol_references`、`ambiguous_definition`（ADR-085の可用性）、`kept`（属性で外から使われ得る）、`copied`（翻訳単位ごとに別の実体）、`translation_unit_dependent`（変数の性質のどれかがnull。ADR-085の補足）。当たった理由をすべて`reasons`に持つ。ほかの`kind`の`reasons`は空。
  - `multiple_writer_files`を`undetermined`より先に見るのは、見落とした参照が増えても、書くファイルが2つ以上であることは変わらないため。ただし`ambiguous_definition`・`copied`の変数と、内部リンケージがnullの変数は、書く相手が同じ実体と決まらないので`undetermined`とする。
  - 分類は候補であり、変えて安全であることの証明ではない。アセンブリ・リンカスクリプト・解析していない構成からの使用は見えない。出力の説明と文書にそう書く。
- 割り込みとの共有`isr_shared`（分類とは別の列）: 割り込みハンドラ（ADR-068）から`function`の辺でたどり着く関数（ハンドラ自身を含む）を「割り込みの側」、それ以外の関数と、そこからたどり着く関数を「通常の側」とする（両方に入る関数もある）。両方の側から参照され、`const`でなければtrue。
  - 割り込みハンドラが一つも見つからない構成だけなら、判定できないのでnull。割り込みの側の関数に`indirect`・`ambiguous`の辺があり、trueと決まらないときもnull。それ以外はfalse。
- 組`group`（入れる変数はADR-095で改めた）: 参照が書かれているファイルの集合が同じ変数を、一つの組とする。IDは、そのファイルのパスを並べた列のSHA-256の先頭12桁。`result.groups`に、組ごとのファイルの一覧と、変数の数、`kind`ごとの数を持つ。
  - 関数の集合ではなくファイルの集合を使うのは、組が一緒に直す単位になるようにするため。関数の集合が完全に同じ変数は少なく、似ている度合いで集めると閾値と順序で結果が変わる。
- 行のキー: `path`、`line`、`entity_id`、`symbol`、`module`、`kind`、`reasons`、`internal_linkage`、`volatile`、`isr_shared`、`group`、`writer_files`・`files`（パスの一覧）、`function_count`、`status`。順は、書くファイルの数、参照のあるファイルの数、関数の数の多い順、次にパスと名前。
- 件数`result.counts`: （モジュール、`kind`）ごとの変数の数と、そのうち`isr_shared`がtrueの数。全体の行も持つ。`external_names`に、定義が解析したファイルになく分類していない変数の名前の数を持つ（黙って落とさない）。
- `--base ID`: 変数を（パス、名前）で対応させ、`status`を`new`・`changed`（`kind`が違う。`base_kind`を持つ）・`existing`とする。`counts`にbaseの数を足し、なくなった変数は`result.removed`に並べる。版と構成が違うときの扱いは`lcm compare`と同じ。
- 判定で落とす機能は持たない。増やさない検査は`lcm gate`とADR-085の指標で行う。
- `--format html`: ADR-048の形で、件数の表、組の表、変数の表の順に置く（人に見せて説明する順）。CSVは変数の行だけ。
- 版: スナップショットもSQLiteも変えない。`schemas/variables.schema.json`を足す。
- 補足（2026-12-29、E43の実装前の質問から）:
  - 変数がコンパイルされる構成のどれかで、定義のあるファイルの解析が失敗し、性質も参照も分からなければ`undetermined`（理由は`incomplete_symbol_references`）とする。その構成でも`const`とは言えないので`constant`にもしない。`multiple_writer_files`は規則どおり先に見る。
  - `isr_shared`: 構成ごとに決め、どれかの構成でtrueなら行もtrue、trueがなくnullがあればnull、それ以外はfalseとする。ハンドラが一つも見つからない構成は、ほかの構成にハンドラがあれば見ない。`const`の変数はハンドラの有無によらずfalse。次の構成では、trueと決まらなければnullとする: ハンドラかどうかが決まらない関数（`unsupported_language_extension`・`translation_unit_dependent`）がある、解析が完全でない翻訳単位がある。初期化子からの参照は、プログラムの開始前に済むので、どちらの側にも数えない。
  - trueは、両方の側からの参照が見つかったことを示す。通常の側とした関数が、見えない呼び出し（関数ポインタなど）で割り込みからだけ呼ばれることはあり得る。文書にそう書く。
  - 参照のない変数の`group`はnullとし、`result.groups`にも入れない（一緒に直す単位ではないため）。
  - `inclusion_dependent`は、ADR-085の補足のとおり変数では起きないので、理由から除く。
  - 構成で性質が違う変数: `volatile`はどれかの構成で付けばtrue。`file_private`はすべての構成で内部リンケージのときだけ。行の`internal_linkage`は構成で違えばnullとするが、これだけでは`undetermined`にしない（`undetermined`にするのは、一つの構成の中で決まらないとき）。
  - 定義のファイルをコンパイルしない構成からの参照は、その構成では別の実体を指し得るので、行の値に入れない。その参照を黙って落とさないよう、`external_names`には、定義の見つからない構成が一つでもある`external`の名前を、名前ごとに1と数える（ほかの構成に同じ名前の定義があっても数える）。
  - `--kind`は変数の行だけを絞り、`counts`・`groups`・`removed`は全体のままとする。
  - `--base`は`lcm compare`と同じ`--allow-incompatible`と`result.incompatibilities`を持つ。式の版は`VARIABLE_*`の3指標だけを比べる。baseのモジュールも、今の`--config`で割り当てる。
- この決定に含めないもの: 総合点・優先順位の点数、直した後のコードの生成、似た変数のあいまいな集約、構造体のmemberごとの分類。

## ADR-087: 指標ごとに要る入力をカタログに持つ（`inputs`、Issue #88）

### 決定（2026-12-29。FR-036・FR-037。AIエージェントが、解析する前に、渡すべき入力を知るため）

- カタログの各指標に`inputs`を足す。`{"required": [...], "optional": [...]}`で、それぞれ下の名前の配列（この表の順）。
  - `required`: ないと、その指標の値がどのentityでも利用できない入力。
  - `optional`: なくても値は出るが、あると値が変わるか増える入力。SとEの両方を持つ指標（`FUNCTION_COUNT`、`TYPE_MEMBER_COUNT`など）では、Sの値は構成なしで出るので、`compile_commands`は`optional`になる（Eの値が増える）。
- 名前は、渡す方法と一対一にする。

  | 名前 | 渡し方 |
  |---|---|
  | `compile_commands` | `--compile-commands`・`[[profiles]]`の`compile_commands` |
  | `stack_usage` | `--stack-usage`・`stack_usage`（コンパイラの`.su`） |
  | `coverage` | `--coverage`・`coverage`（LCOV） |
  | `artifacts` | `--artifact`・`artifacts`（リンク後のELF） |
  | `modules` | `[[modules]]` |
  | `isr_names`・`heap_apis`・`blocking_apis`・`register_types`・`register_variables` | `[embedded]`の同じ名前のキー |

- `build_profile_required`は消す（1.0より前なので残さない。ADR-081）。「値のどれかが構成を要る」という意味だったが、それは`inputs`のどちらかに`compile_commands`があることと、`scopes`から分かる。`docs/metric-catalog.md` §1と`docs/basic-design.md`の説明も`inputs`に置き換える。
- 他の指標の値から求める指標は、元の指標の入力も含める（`STACK_PATH_ESTIMATE`は`compile_commands`と`stack_usage`）。
- SARIFと`[rules]`は指標ではなくfinding（ADR-069・ADR-076）の入力なので、カタログには入れず、Skillの表に書く。
- 試験: `required`の各入力について、それだけを外した解析で、その指標の値がどれも`available`にならず、全部を渡した解析では`available`の値があることを、実装済みの全指標で確かめる。指標の一覧はカタログから取り、試験の中に写しを持たない。
- 値の作り方、スナップショット、SQLiteは変えない。カタログのスキーマだけが変わる。
- この決定に含めないもの: 入力を探す・作る機能、利用不可の値に「次に渡すもの」を付けること（理由から渡すものへの対応はSkillの表に書く）。

## ADR-088: 解析結果の要約（`lcm analyze --summary`）と、作らない拡張の仕組み（Issue #7・#8の残り）

### 決定（2026-12-29。FR-036・FR-038。ADR-007の拡張の項を置き換える）

- 背景: Issue #7・#8の完了条件を今のコードと照らすと、文書にあって実装のないものが残っていた。使う人に要るものは作り、要らないものは文書から消す。

**作るもの: `lcm analyze --summary`**

- 理由: `lcm analyze`は全entityの値をstdoutに出す。エージェントのshellは長い出力を途中で切るので、後の命令に要る`snapshot_id`と、完全かどうかの`status`が読めなくなる。
- `--db`と一緒にだけ使える（なければ`usage_error`。省いた詳細を後から読む所がないため）。保存するスナップショット、終了コード、`--require-complete`の動作は、付けないときと同じ。
- `result`は次だけを持つ（`schemas/analyze-summary.schema.json`）。
  - `snapshot_id`、`profiles`、`cache`は今と同じ形。
  - `files`: 解析したファイルの数。
  - `values`: 可用性（`available`・`not_applicable`・`not_available`・`unknown`）ごとの値の数。
  - `unavailable`: （構成ID、理由）ごとの、値の数とファイルの数。`not_available`と`unknown`だけ。
  - `diagnostics`: （構成ID、`severity`、`code`）ごとの件数。
- 封筒の`diagnostics`は空にする（件数は上にあり、内容は保存したスナップショットにある）。`status`は今と同じ。
- 数は保存したスナップショットから求める。

**作らないもの**

- `lcm analyze`の`--changed-only`・`--metric`と、`result.omitted_count`: 変わった値だけを見るのは`lcm compare`、指標を選ぶのは`lcm report --metric`・`lcm compare --metric`ですでにできる。
- 内部インターフェースの版（`interface_version`）とcapabilityの宣言: 実装はすべて同じバイナリに入り、型で合っていることをコンパイラが確かめる。版が食い違う相手がいない。エンジンとの境界には`result_version`がある。
- 宣言型derived metric: 要る指標はカタログに定義して実装する。利用者が式を書く要望はまだない。要望が出たら、そのとき決める。
- `lcm-capability`・`lcm-config`・`lcm-report`のクレート: 判定・設定・出力は`lcm-cli`にあり、分ける利用者がいない。文書を今の構成に合わせる。
- ADR-007の「任意native pluginの読み込みと任意コード評価はしない」「MCP serverは実装しない」は変わらない。

**Issue #7の試験**

- `argv[0]`のコンパイラを起動しないこと（ADR-005・ADR-016）は、実行されると印のファイルを作るプログラムを`argv[0]`に置いて解析し、印がないことで確かめる。

## ADR-089: 一つの翻訳単位での`lcm`の誤りを、その単位に閉じ込める（Issue #90）

### 決定（2026-12-29。ADR-006の「別ファイルの失敗に関わらず出力する」を、`lcm`自身の誤りにも当てる）

- 背景: ヘッダー不足やコンパイルエラーは、その翻訳単位だけが利用不可になる。しかし、エンジンの内部エラーと、契約に合わないエンジンの結果は、解析全体を終了20か40で止める。Issue #86では、一つの単位の結果に同じ定義が二件あったことに、全単位を集めた後の保存で初めて気づき、全ファイルの結果を失った。
- 境界は、一つの構成の一つの翻訳単位とする。失敗した単位は、`frontend_error`と同じ範囲（主ファイルと、その単位が読んだヘッダー）のEを`not_available/internal_error`（新しい理由）とする。ほかの単位の結果は、そのまま使う。値をまたいで求める指標（`FAN_IN`など）は、完全でない単位があるときの今の規則に従う。
- 見つける所は二つ。
  1. エンジン: 構成の解析中の内部エラーは、構文解析の前も後も、エンジンがその単位のEをすべて止めて返す（ほかの理由で止めるときと同じ形。読んだヘッダーの一覧を持つ）。
  2. 受け取り: Rust側は、エンジンの結果（キャッシュから読んだものを含む）を、台帳に一つも書く前に契約と照らす。照らすのは、一つのファイルで同じ定義・同じ記録が二件ないこと、番号が結果の中のものを指すこと、必ずあるはずの項目があることである。合わなければ、その単位を1と同じ形に置き換える。結果の一部だけを使うことはしない。
- 診断: 失敗した単位ごとに、`severity: error`、`code: internal_error`、ファイル、構成、何が合わなかったかを一件出す。`lcm`の誤りであることと、報告先（このリポジトリのIssue）を文に書く。結果は`partial`・終了0、`--require-complete`では終了30。
- 失敗した単位の結果はキャッシュに置かない（ADR-056）。
- 台帳に入れた後の誤り（単位をまたぐ計算、保存の一意性）は、今と同じく解析全体を止める。どの単位の値が誤っているか決められず、続けると誤った値を正しい値として出すおそれがあるため。止めるときは、分かる範囲でファイルと関数を示す（ADR-083）。
- 契約の検査は、台帳の中に散っている「エンジンの結果が契約に合わない」という誤りの検査を受け取りの一か所に移す。同じ検査を二か所に残さない。
- 版: 理由が増えるので、エンジンの結果とスナップショットのスキーマを上げる。
- 補足（2026-12-29、E42の実装前の質問から）:
  - （ADR-097で置き換えた）読んだヘッダーの範囲が分からない失敗（ヘッダーの一覧自体が契約に合わない、結果がJSONとして読めない、版が違う、エンジンの呼び出し全体が失敗した）では、今と同じく解析全体を止め、ファイルと構成を示す。主ファイルだけを止めて続けると、その単位が読んだヘッダーの関数を「全単位が一致」と誤って出し得るため。
  - 構文解析の前の内部エラーでは、読んだヘッダーはないので、エンジンは空の一覧で返す。
  - （ADR-097で置き換えた）S/Pの索引の内部エラーは、閉じ込めの対象にしない。索引だけの失敗を伝える経路が今はなく、エンジンの呼び出し全体の失敗になるため、上の規則で全体を止める。
  - キャッシュから読んだ結果が契約に合わなければ、読めない結果と同じく捨てて解析し直す（ADR-056の`cache_corrupt`）。新しい結果も合わないときに、その単位を止める。
  - ヘッダーのSの索引との照合は、単位の結果だけではできないので、台帳に入れた後の誤りとして扱う。
  - 検査の置き場所の一覧は、Issue #90のコメントのとおりとする。
  - コンパイル用のディレクトリ（`compile_commands.json`の`directory`）が無い、または入れないエントリは、`lcm`の誤りではなく入力の問題である。今はエンジンが要求の誤りとして返し、一つの古いエントリで解析全体が止まる。その単位だけを`not_available/frontend_error`とし、ディレクトリを文に示すエラーの診断を一件出す。判定は、エンジンの構成の解析がそのディレクトリに入る所の一か所だけに置く（2026-12-29、E42のレビューで追加）。
- この決定に含めないもの: Clangがプロセスごと落ちる場合（Issue #91）、失敗した単位の自動の再試行。

## ADR-090: CのASTの全種類について、評価の扱いを決める（Issue #92）

### 決定（2026-12-29。ADR-004・ADR-019・ADR-020の「評価する範囲」を、書き方ごとの追加から全種類の決定に改める）

- 背景: エンジンは、扱いを決めた種類の式・型・宣言だけを通し、ほかが一つでもあれば、その関数のEをすべて`unknown/unresolved_effective_structure`にする。推定しないためには正しいが、決めていない種類が残っていても誰も気づかない。`asm`（ADR-019）、文式（Issue #76）に続き、`__typeof__`・`__auto_type`・`__atomic_*`（Issue #92）で同じことが起きた。Cの規則で扱いが決まっているのに出せない関数が残る。`__func__`、`__builtin_types_compatible_p`、`_Atomic(T)`、`_Complex`、`vector_size`の型も、今は同じ理由で止まる。
- 規則: 使っているClang（ADR-012で18.1.8に固定）でCの入力から作られ得る式・文・型（`TypeLoc`）・ブロックの中の宣言の全種類について、次のどれかを決める。
  - 評価する: 子を通常どおり数える。`__atomic_*`（`AtomicExpr`）、`__builtin_shufflevector`・`__builtin_convertvector`、指示付き初期化子を重ねた形（`DesignatedInitUpdateExpr`・`NoInitExpr`）など。どれも自分は点にならない。
  - 評価しない: 点にならず、中も数えない。`__func__`、`__builtin_types_compatible_p`、`__builtin_LINE`など、`__label__`の宣言。
  - 選ばれた側だけ評価する: `_Generic`と`__builtin_choose_expr`。後者は今も選ばれた側だけをたどりながら`unknown`にしているので、`unknown`をやめる。
  - 決めない: 今と同じ`unknown/unresolved_effective_structure`。Cの規則にない別の実行のしかたを持つもの（OpenMP、SEH、Blocks、MSのproperty）と、誤りの回復のための式だけとする。
- `typeof`:
  - `typeof(式)`（`__typeof__`、C23の`typeof`・`typeof_unqual`を含む）の式は評価しない。式の型が可変長（variably modified）なら評価する（GCCの規定。Clangも同じ）。`sizeof`の式オペランドの今の扱いと同じ所を使う。
  - `typeof(型)`の中の型は、そこに直接書かれた型と同じに扱う。
  - `__auto_type`・C23の`auto`は点を含まない。初期化子は通常どおり評価する。
- 型: `_Atomic(T)`は中の`T`を同じに扱う。`_Complex`、`_BitInt(N)`、`vector_size`は点を含まない（大きさは定数式）。
- 漏れを残さない仕組み: 種類の一覧はClangが持つ一覧（`StmtNodes.inc`、`TypeLocNodes.def`、`DeclNodes.inc`）から取り、扱いを決めていない種類があれば、ビルドか試験が失敗するようにする。C++・Objective-Cだけの種類は、Cの入力から作られないものとしてまとめてよい。Clangの版を上げたときにも、新しい種類がここで分かる。
- 指標は、数えるものが「評価されるもの」か「書かれたもの」かで分ける。
  - 評価されるもの: `E_COMPLEXITY`とその内訳、`NESTING_DEPTH`のE、呼び出し・参照・アクセスの列挙とそれから求める値、`EXIT_POINT_COUNT`（ADR-061）。この決定の判断を一か所に置いて使い、写しを持たない。`EXIT_POINT_COUNT`は今、自分の写しで判断しているので置き換える。可変長の`sizeof`の中の戻らない呼び出しのように、写しがADR-061と違っていた所は、値が正しいほうに変わる。
  - 書かれたもの: `STATEMENT_COUNT`・`LOCAL_VARIABLE_COUNT`・`CONTINUATION_COUNT`のE、`M_STATEMENT_CONTRIBUTION`・`M_EXPRESSION_CONTRIBUTION`・`M_CONTINUATION_CONTRIBUTION`（ADR-030の補足「関数本体に書かれたものはすべて数える」）と、`COGNITIVE_COMPLEXITY`のE（ADR-039。読む人の負担を表し、Sも書かれた演算子をすべて数える）。`sizeof(a && b)`の`&&`も数える今の動きが正しいので、変えない。
- 値が変わるのは、今まで`unknown`だった関数（と、その関数が決まらないために`unknown`だった値）と、上の`EXIT_POINT_COUNT`だけである。利用可能だった値が変わる種類が見つかったら、実装の前に知らせる。式の版は上げない。エンジンの結果の版は上げる（キャッシュの古い結果を使わない）。
- この決定に含めないもの: `unknown`の原因になった書き方を診断に出すこと（全種類を決めれば、残るのは上の「決めない」ものだけになるため）、大きさが可変の型へのキャスト（ADR-004のまま）。

## ADR-091: 使えないエントリは、その単位だけの失敗にする（Issue #93）

### 決定（2026-12-29。ADR-006・ADR-089の「一つの失敗でほかの結果を失わない」を、`compile_commands.json`のエントリの選び方にも当てる）

- 背景: 解析するファイルをデータベースの全エントリから決めるとき、ソースファイルが使えないエントリ（消したファイル、無くなったビルドディレクトリからの相対パス、`--root`の外）が一つでもあれば、解析全体が`source_path_invalid`・終了10で止まる。`file`は相対パスで書かれることが多いので、`directory`が無い古いエントリも、ADR-089の補足の`frontend_error`になる前にここで止まる。
- 規則: 誰がファイルを名指ししたかで分ける。
  - 利用者が名指ししたファイル（位置引数、`--source-list`）が使えなければ、今と同じく`source_path_invalid`・終了10とする。
  - データベースから選んだファイルが使えなければ、そのエントリだけを失敗とし、ほかを解析する。理由（`missing`・`not_a_file`・`outside_root`・`not_utf8`・`io`）で扱いを変えない。
- 診断: 使えないエントリごとに、`severity: error`、`code: source_path_invalid`、構成、データベースに書かれたパス、理由を一件出す。`--root`の中のファイルではないので、`files`には入れない。
- 完全さ: その構成に、解析が完全でない翻訳単位が一つあるものとして扱う。`status`は`partial`・終了0、`--require-complete`では終了30。全単位を必要とする値（`FAN_IN`など）は、完全でない単位があるときの今の規則に従う（少ない数を正しい値として出さない）。
- 使えるエントリが一つも無ければ、解析するものが無いので、今と同じく終了10で止める。
- 補足（2026-12-29、S37の実装前の質問から）:
  - 保存: ファイルを持たない診断として保存する（`diagnostic`の`source_file_id`をNULL可にする）。「この構成に使えないエントリがある」の記録はこの診断（`code`が`source_path_invalid`）だけとし、解析中の判断、`status`、`--require-complete`、`summary`、`report`のモジュールのグラフは、同じ一つの判定を使う。
  - 診断の`path`はデータベースの`file`の文字列、`message`は`directory`と結合したパスと理由を示す。
  - 理由を持つ値（`INCLUDE_FAN_IN`、`HEADER_COUPLING`など、単位の失敗の理由をそのまま出す指標）は`not_available/frontend_error`とする（ADR-089の、ディレクトリが無い単位と同じ）。
  - `TYPE_FAN_IN`・`TYPE_CYCLE_COUNT`と`CIRCULAR_DEPENDENCY_COUNT`は、辺を見落とし得るので`unknown/incomplete_dependency_graph`とする。
  - `EXTERNAL_SYMBOL_COUNT`・`DATA_COUPLING`・`CONTROL_COUPLING`は、解析したファイルの参照だけで決まる定義（ADR-055）なので変えない。
  - 設定の`exclude`に当たるエントリは、使えなくても診断を出さず、完全さにも数えない。ある構成のエントリが全部使えなくても、ほかの構成に使えるものがあれば止めず、その構成を完全でないとする。
- この決定に含めないもの: 使えないエントリを黙って除く設定。

## ADR-092: 割り込みと関係しないと決まっているGCCの属性（Issue #94）

### 決定（2026-12-29。ADR-068の「ターゲットの検証」を改める）

- 背景: ADR-068は、Clangが知らない属性が関数の宣言に一つでもあれば、割り込みかどうかを`unknown`にする。Betaflightの実例（Issue #85）では、F7の`FAST_CODE`に入っている`optimize`だけで、69関数の`ISR_COMPLEXITY`と21ファイルの`ISR_COUNT`が出なかった。`optimize`は意味がGCCのマニュアルで決まっていて、関数を割り込みハンドラにしない。
- 規則: GCCのマニュアルの「Common Function Attributes」（すべてのターゲットに共通の関数の属性）にある名前は、割り込みの判定に関係しない。Clangが知らない、または無視したと警告しても、判定を`unknown`にしない。`__optimize__`のような前後に`__`の付く書き方は同じ名前とする。
- それ以外の属性（ターゲットごとの属性、マニュアルにない名前）の警告は、今と同じく`unknown/unsupported_language_extension`とする。`interrupt`・`signal`・`isr`など、ターゲットごとの節にある名前は一覧に入れない。
- 一覧はエンジンの一か所に置き、元にしたGCCの版を書く。利用者が足す設定は作らない。
- 診断: 判定を`unknown`にした属性ごとに、`severity: warning`の診断を一件出し、属性の名前と位置を示す。警告なので`complete`の判定は変えない（ADR-006）。
- 版: エンジンの結果の版を上げる（キャッシュの古い結果を使わない）。式の版は上げない。

## ADR-093: 読んだファイルが全部は分からない単位と、ヘッダーの値（Issue #96）

### 決定（2026-12-29。ADR-091の「少ない数を正しい値として出さない」を、ヘッダーを読んだ単位だけで決めていた値に当てる）

- 背景: 解析に失敗した翻訳単位は、読んだヘッダーを記録しないまま止まることがある。ヘッダーのマクロの参照は、そのヘッダーを読んだと記録のある単位だけで数えるので、失敗した単位だけが使うマクロが「参照0・未使用」と出る。信じて消すと、ビルドが壊れる。
- 判定: エンジンが、単位ごとに`reads_complete`（その単位が読むファイルを全部記録したか）を返す。解析を最後まで終え、致命的な診断も字句・前処理の誤りも一つもなかったときだけtrueとする。`frontend_error`でも、構文や型の誤りだけならtrue。判定する所はエンジンの一か所だけとする。データベースの使えないエントリ（ADR-091）はfalseと同じに扱う。
- 規則: 構成に`reads_complete`がfalseの単位があれば、その構成で自分のエントリを持たないファイル（ヘッダー）の次の値を利用不可とする。
  - マクロ定義の構成ごとの値すべてと`M_UNUSED_COUNT`: 入力順で最初のその単位の理由（使えないエントリは`frontend_error`）。どの単位も`#if`で飛ばした定義の`not_applicable`も、見えない単位が有効にし得るので同じ。
  - 内部リンケージの関数の`FAN_IN`: `unknown/incomplete_call_graph`。
  - 内部リンケージの変数の`VARIABLE_*`: `unknown/incomplete_symbol_references`。
- そのヘッダーを読んだと記録のある単位が失敗したときの規則は変えない。`reads_complete`がtrueの単位の失敗は、読んだファイルだけに影響する（一つの失敗で関係のない値を失わない）。
- 自分のエントリを持つファイルは、今と同じく読んだ単位だけで決める。別の単位が`#include "x.c"`で取り込んでいて、その単位が失敗した場合の見落としは残る。塞ぐには全ファイルを利用不可にするしかなく、値の損失が大きいため。文書に書く。
- 変えないもの: ヘッダーの関数のEなど、読んだ単位の間の一致で決まる値。読んだと分かっている単位についての値であり、数え漏れではない。失敗した単位があることは診断と`status`で分かる。include の値（`INCLUDE_FAN_IN`など）は、失敗した単位のincludeを記録しないので、今の規則（失敗した単位があれば利用不可）のままとする。
- 版: エンジンの結果の版を上げる。式の版、スナップショット、SQLiteは変えない。

## ADR-094: 集計の要らない行は、どの指標でも出す（Issue #95。ADR-031・ADR-040・ADR-055の「未対応」を改める）

### 決定（2026-12-29。FR-024。困りごと別の順位を、エージェントが`lcm report`の出力だけから作れるようにする）

- 背景: 構成をまたぐ統計（`E_RANGE`・`E_MAX`など）とdistinct set（`M_UNUSED_COUNT`など）は、粗い単位へまとめる方法が決まっていないため、`lcm report`がどの単位でも`unsupported_aggregation`とする。一つの行に値が一つしかなく、何もまとめない単位でも断るので、保存した値を表で読めない。
- 規則: 保存した値を持つエンティティそのものの単位（関数の値は`--group-by function`、ファイルの値は`--group-by file`、マクロ定義は`macro`、struct/unionは`record`、変数は`variable`）では、どの集計区分の指標も行を出す。統計の決まっている集計区分（distribution、ratio、extrema、additiveなど）は、今の行と`--stats`のまま変えない。まとめ方の決まっていない集計区分（構成をまたぐ統計、distinct set、グラフから出す値）は、保存した値・可用性・理由をそのまま1行に出す。その`stat`は、これまでのファイルごとの行（ADR-055）と同じ`sum`とする（値が一つなので、値そのもの）。
- それより粗い単位では、今と同じく集計区分の規則に従い、まとめ方のない区分は`unsupported_aggregation`とする。関数の値しかない指標を`file`で求めた場合も同じ。
- ファイルごとの行だけを許す指標の一覧（`FILE_ROWS`）はやめ、この規則に置き換える。指標ごとの例外は持たない。
- 統計の決まっている集計区分まで`sum`だけの行にそろえることはしない。`--stats max`や`[[gate.rules]]`の`max`で関数ごとの値を読む使い方が、名前と違う統計を返すことになるため。
- 構成をまたぐ値の行の`build_profile_id`はnull。
- 版: 保存する形は変えない。`report`のスキーマは、形が変わらなければ上げない。

## ADR-095: 変数の一覧を、直す順番を決めるのに使える形にする（Issue #97。ADR-048・ADR-085・ADR-086を改める）

### 決定（2026-12-30。Betaflightの実例`docs/case-study-betaflight.md` §9.6で、変数が多いときに詰まった所から）

- 組`group`は、一緒に直す単位である。直す作業のない変数を入れると、大きい組ほど作業のない変数で埋まる。
  - 分類が`constant`と`file_private`の変数は組に入れない。行の`group`はnullとし、`result.groups`にも数えない。ADR-086の「参照のない変数の`group`はnull」はそのまま。
  - `result.groups`の各組に`members`を足す。組の変数の`path`・`symbol`・`kind`を、パスと名前の順に並べる。組から変数名へ、行を自分で絞らずに進めるため。組で絞るオプションは作らない（`members`で足りる）。
- 割り込みとの共有を決められない理由`result.isr_limits`: 構成ごとに、`isr_shared`をnullにした理由と、該当するものの一覧を持つ。`lcm impact`の`limits`と同じ形とする。
  - 理由: 割り込みハンドラが見つからない（ほかの構成にハンドラがあれば、判定に使わない構成として示す）、割り込みの側の関数に`indirect`の呼び出しがある、同じく`ambiguous`の呼び出しがある（この二つは関数の一覧を持つ）、ハンドラかどうかが決まらない関数がある、解析が完全でない翻訳単位がある。
  - 一つの構成の理由は、その構成のほとんどの行に同じように効く。行ごとに繰り返さず、構成ごとに1回だけ出す。
  - `isr_shared`の決め方は変えない。関数ポインタの呼び先を「アドレスを取られた関数」に絞れば、falseと言える変数は増える。しかし、タスクを関数の表で起動するファームウェアでは大半の関数がそこから届き、効果が小さいので作らない。
- マクロが作る変数`macro`: 変数の名前のトークンがマクロの展開から来るとき（引数として渡した名前と、`##`で作った名前の両方）、いちばん外側の展開のマクロ名を持つ。そうでなければnull。
  - マクロが作る変数は一つずつ`static`にしたり消したりできず、直す場所はマクロである。分類`kind`は変えない（使われ方は事実のまま）。
  - エンジンが構成ごとの性質として`variables`の`profiles`に記録する。ヘッダーの変数で翻訳単位によって違えば、マクロ名のうちバイト順で最初のものとする（nullは「マクロが作らない」だけを表す。使われ方の判定には関わらないので、警告も`undetermined`の理由も足さない）。`lcm variables`の行は、構成の順で最初のnullでないマクロ名とする。
  - 指定子だけがマクロのもの（`STATIC int x;`）は、名前がマクロから来ないのでnull。
- HTML（ADR-048）: 表のセルの文字列はCSVと同じとしてきたが、文字列の配列はJSONのままでは人が読めない。HTMLでは、配列の要素を1行ずつ並べる。すべてのコマンドのHTMLに当てる。CSVは変えない。`lcm variables`の組の表の`kinds`と`members`も1件1行とし、変数の表に見出しを付ける。
- 版: エンジンの結果、スナップショットのスキーマ、SQLiteのスキーマを上げる（`macro`）。`schemas/variables.schema.json`を直す。
- この決定に含めないもの: 総合点、`--group`、パスやモジュールで絞るオプション（ベンダーのコードは`[[modules]]`で分けられる）、関数ポインタの呼び先の推定。

## ADR-096: 配布物のコード署名と公証はしない（M6）

### 決定（2026-12-30。プロダクトオーナーの判断。ADR-042の「M6」を置き換える）

- WindowsのコードサイニングとmacOSの署名・公証は、当面しない。有償の証明書と、その管理が要るため。M6と1.0の完了条件からも外す。
- 代わりに、今のとおり`SHA256SUMS`を置き、署名していないことと、初回の起動を許可する手順をリリースノートとREADMEに書く。
- 見直すとき: プロダクトオーナーが署名すると決めたとき。

## ADR-097: エンジンを子プロセスで動かし、異常終了を一つの単位に閉じ込める（Issue #91）

### 決定（2026-12-30。ADR-089の境界を、プロセスごと落ちる失敗にも当てる。C ABI（ADR-010）は変えない）

- 背景: Clangを`lcm`と同じプロセスで動かしているので、メモリ違反、スタックの使い切り、`abort`、メモリ不足による強制終了が一つの単位で起きると、全ファイルの結果が失われ、どのファイルで起きたかも出ない。Clangの`#pragma clang __debug crash`を書いたファイル一つで、今でも同じことが起きる。
- 方式: エンジンの呼び出しは、すべて子プロセスで行う。
  - 子は同じ実行ファイル`lcm`を、ヘルプに出さない内部の命令で起動したものとする（配布物は一つのまま。ADR-042）。
  - `--jobs`の一つにつき一つを起動し、翻訳単位ごとに作り直さず使い続ける。キャッシュだけで済み、エンジンを呼ばないジョブのためには起動しない。
  - 要求と結果は、今のC ABIのJSONを、長さを付けて標準入出力で渡す。子の起動時に`engine_version`を照らし、違えば解析を始めずに終了40とする。
  - 子は親の標準入力が閉じれば終わる。エンジンを動かすスタックの大きさは、今のワーカーと同じにする。Windowsでは、異常終了のダイアログを出さない。
  - 同じプロセスで動かす経路は残さない（二つの経路を持たない）。
- LLVMの`CrashRecoveryContext`は使わない。壊れたメモリのまま同じプロセスで続けるので、ほかの単位の値が黙って誤るおそれがあり、メモリ不足による強制終了は防げない。
- 子が落ちたとき、またはエンジンの呼び出しから読める結果が得られないとき:
  - その単位を`not_available/internal_error`とし、子を起動し直して残りを続ける。同じ単位の自動の再試行はしない（ADR-089）。結果はキャッシュに置かない。
  - 読んだヘッダーは分からないので、一覧を空、`reads_complete`をfalseとする。ヘッダーの値はADR-093の規則に従う（データベースの使えないエントリ、ディレクトリの無い単位と同じ形）。このため、ADR-089の補足の「読んだヘッダーの範囲が分からなければ全体を止める」はやめる。
  - 主ファイルのS/Pは、展開前だけの要求（`source_only`）で別に求める。落ちるのはほとんどが構文解析で、展開前の走査は字句だけを読むため。
  - 診断は、`severity: error`、`code: internal_error`。ファイル、構成、終わり方（シグナルか終了コード）、報告先を示す。
- 展開前の要求でも落ちたファイルは、値を作れないので`files`に入れず、ADR-091の使えないエントリと同じ扱い（ファイルを持たない`internal_error`の診断、その構成の解析は不完全、`partial`・終了0、`--require-complete`で終了30）とする。利用者が名指ししたファイルでも同じ（入力の誤りではないため）。使えるファイルが一つも残らなければ、今と同じく全体を止める。
- 子を起動できない、起動した直後に続けて落ちるなど、入力によらない失敗は、解析全体を終了40で止める。
- 出力は`--jobs`の数によらず同じとする（NFR-004）。落ちた単位があっても同じ。
- メモリの閾値（[テスト戦略 §8](testing.md#8-大規模ベンチマーク)）は、親と子の合計で見る。`--jobs`の既定値はADR-028の規則（閾値を守れる最大）のまま、子プロセスでの測定で決め直す。閾値は変えない。
- 試験: `#pragma clang __debug`の`crash`・`llvm_fatal_error`と、深く入れ子にした式（単項の`-`を多数並べる）によるスタックの使い切りで、製品に試験用の口を足さずに落とす。`overflow_stack`は、固定したClangでは落ちずに終わらないので使わない。
- 版: 保存する形が変わらなければ、スナップショットとSQLiteの版は上げない。
- 補足（2026-12-30、E45の実装前の質問から）:
  - 主ファイルのS/Pを展開前の要求で求めるのは、そのファイルのどの構成の単位からもS/Pを得られなかったときだけとする。S/Pは構成によらず同じなので、一つの構成で落ちても、ほかの構成の単位の結果から取る。
  - どの単位も読んだと記録していないファイル（入力に挙げたヘッダーなど）が展開前の要求で落ちたら、`files`に入れず、ファイルを持たない`internal_error`の診断を出す。ほかのファイルの値は変わらない。
  - 単位が読んだと記録しているファイルが展開前の要求で落ちたら、解析全体を終了40で止め、そのファイルと終わり方を示す。読んだ単位の中で同じバイト列を同じ関数で走査し終えているので、入力によらない失敗（メモリ不足による強制終了など）である。結果から外すだけでは、そのファイルへの呼び出しや型の参照を数え落とした値が正しい値として出る。
  - 落ちたファイルに対応する構成がないとき（構成のない解析、どの構成にもエントリのないファイル）は、診断の`build_profile_id`をnullとする。`partial`・終了0、`--require-complete`で終了30（`details.files`にそのパス）は同じ。
  - 使えるファイルが一つも残らず、その理由に落ちたファイルが含まれるときは、入力の誤りではないので終了40とする。
  - エンジンがソースファイルを開けないと返したときは、落ちたときの扱いにせず、今の動き（`analysis_failed`・終了20）のままとする。
  - 起動の失敗は、子を起動できないか、版の照合が終わる前に子が終わったこととする。照合の後に落ちたら、そのとき解析していた単位の失敗とする。
  - メモリの「親と子の合計」は、使っている物理メモリの合計とする。複数のプロセスが共有する書き換えのないコードのページは1回だけ数える（1プロセスで測ってきた値と同じ数え方。ADR-028の表と比べられる）。子がN個のとき、RSSの合計から「(N−1)×子1つのコードのページの常駐」を引く。親はエンジンを動かさず、常駐するコードのページが子と同じとは限らないので、親との重なりは引かない（多めに見積もる側）。単純なRSSの合計も一緒に記録する。
- この決定に含めないもの: 終わらない解析の打ち切り（時間の上限は、環境で結果が変わる）、落ちた単位の自動の再試行、子の標準エラーの保存、子の権限の制限。

## ADR-098: 内部のC ABIの互換性は約束しない（M6）

### 決定（2026-12-30。プロダクトオーナーの判断。ADR-010の「1.0以降の非互換変更はメジャーバージョン変更とする」を置き換える）

- C ABI（ADR-010）は、一つの実行ファイル`lcm`の中のRustとC++の境界である（ADR-037）。ヘッダーもライブラリも配布しないので、利用者がこのABIに依存することはなく、壊れる相手がいない。
- M6・1.0・リリースのゲートから、ABIの互換テストを外す。ABIの変更だけを理由に`lcm`のメジャーバージョンを上げない。
- 残すもの: ABIの変更で`LCM_ABI_VERSION`を上げること、ブリッジが起動時に版を照らすこと、子プロセスとの`engine_version`の照合（ADR-097）。食い違ったまま動かないためのもので、互換性のためではない。
- 1.0で互換性を管理するのは、CLI、JSON・SQLiteのスキーマ、メトリクスの式である。その規則は1.0の前に決める（ADR-081）。
- 見直すとき: エンジンをライブラリとして配布すると決めたとき。

## ADR-099: 脆弱性と秘密情報の検査はGitHubの機能で行う（M6）

### 決定（2026-12-30。プロダクトオーナーが設定の有効化を承認）

- リポジトリで、Dependabotの脆弱性の警告、秘密情報の検出（secret scanning）、秘密情報を含むpushの拒否（push protection）を有効にした。検査の道具やCIのジョブは自作しない。修正のPRの自動作成（Dependabot security updates）は使わない。
- リリースの前に、脆弱性と秘密情報の警告に未対応のものがないことを確かめる。あれば、直すか、影響しない理由を警告に書いて閉じてから出す。
- Dependabotが見るのは`Cargo.lock`などの依存の一覧で、CMakeで組み込むLLVM/Clang（ADR-012）は見ない。LLVM/Clangは、使っている版に公開された脆弱性がないかを、リリースの前に人が確かめ、結果をリリースのIssueに書く。

## ADR-100: 署名のない関数は、Clangの名前で対応させる（Issue #101。ADR-033のE23の補足の第4項を置き換える）

### 決定（2026-12-30。前提知識のない利用者役にcJSONで試してもらい、見つかった）

- 背景: `CJSON_PUBLIC(cJSON_bool) cJSON_Compare(...)`のように、展開前の走査が頭を読めない定義は`effective_only`になる。IDは本体の波括弧の位置だけ（ADR-022）で、対応もIDだけで行う。ファイルの上の方に1行足すだけで、その後ろの関数が全部`removed`と`added`になり、`lcm gate --base`は変わっていない値を`new`の違反として失敗する。E23が署名での対応をやめたのは、IDのパスを署名と読み違えていたためで、名前で対応させられない理由があったのではない。
- 規則:
  - `effective_only`の関数の同一性は、IDとClangの名前の両方とする。IDが同じで名前が違えば、別の関数として扱う（マクロ定義と同じ。C17）。
  - 残りのうち、同じファイルで同じ名前の`effective_only`が、baseとheadにそれぞれちょうど一つずつあれば、同じ関数として対応させる。Cでは、一つの翻訳単位に同じ名前の関数の定義は一つしかないので、名前は推測ではない。ADR-001の「関数名だけによる対応付けはしない」は、同じ名前の定義が複数のアームに書かれ得る`source`の関数の規則で、そのまま残す。
  - 本体の波括弧もマクロの展開から来る定義は、構成ごとに別のレコードで、IDに構成が入る（ADR-022）。この種類は、構成と名前の両方が同じものだけを「同じ名前」と数える。構成をまたいで1件にまとまるレコードとは対応させない。
  - 一意でなければ、今と同じく`added`・`removed`と`ambiguous`・`candidates`とする。
  - `base_entity_id`・`base_source_range`・`moved`の付け方は、ほかの関数と同じとする。
- 含めないもの: `source`の関数と`effective_only`の関数の対応（IDの軸も出る値の種類も違う）、改名の推測。
- 版: スナップショットもSQLiteも変えない。対応の結果が変わるだけで、式の版は上げない。

## ADR-101: 戻り値の型を包むマクロの後ろの名前を、関数の名前として読む（Issue #102。ADR-025のR4を広げる）

### 決定（2026-12-30。前提知識のない利用者役にcJSONで試してもらい、見つかった）

- 背景: `CJSON_PUBLIC(cJSON_bool) cJSON_Compare(const cJSON *a, ...) {`のように、公開の指定と戻り値の型をマクロで包む定義は、多くのCのライブラリにある。今は`unsupported_source_function_declarator`になり、S・Pの値が出ず、構成のない解析では関数そのものが結果に現れない。`int foo(void) ATTR(x) {`と形が似ているため、R4が対象から外していた。
- 規則: `N1(...) N2(...)`が隣り合うとき、次の三つが全部成り立てば、`N1(...)`を頭の前のマクロ呼び出し、`N2`を関数の名前とする。
  1. `N1`の前に、型になり得るものがない。あってよいのは記憶域などの語（`static`・`extern`・`inline`・`_Noreturn`・型修飾子）、属性、R4のマクロ呼び出しだけで、型の語、タグ、`*`、素性不明の識別子が一つでもあれば当てはまらない。
  2. `N2`の括弧の中が、`()`、`(void)`、または今の走査が読めるプロトタイプ形式の引数の並びである。識別子だけの並びは当てはまらない。
  3. `N2`の括弧の後ろが、属性を除いて本体の`{`である。
- 根拠: `N1`が関数の名前なら、戻り値の型がどこにも書かれていない。型のない関数定義はC99で廃止された。`int foo(void) ATTR(x) {`は1に、`foo(a) ATTR(x) {`は2に当たらないので、今の読み方のまま変わらない。マクロは展開しない。
- 知られた限界: C89の型を省いた定義の後ろに、引数の宣言と同じ形の引数を取るマクロを書いたもの（`foo(a) M(int a) {`）は、`M`を名前と読む。C99以降では書けない形なので、このための仕組みは作らない。
- もう一つの限界: 関数の頭を作るマクロの後ろに、引数が`()`・`(void)`・型つきのマクロが付いた形（`ISR(vec) ATTR() {`）は、`EXPORT(int) f(void) {`と字句の並びが同じなので、`ATTR`を名前と読む。`source`とClangの関数は本体の波括弧の位置で対応するので、二重には出ず、S・P・Eの値は本体のもので正しい。違うのは名前だけで、Clangの名前（`vec`）にならない。`ISR(vec) {`を`ISR`と読む今の扱いと同じ種類の限界で、起きにくい形のために`EXPORT(void) h()`を読めなくすることはしない。
- 三つのどれかが成り立たない形（`API EXPORT(int) foo(void) {`など）は、今のとおり値を出さず、診断を出す。
- 結果: この形の関数は`source`になり、IDは署名を持つ（ADR-022）。値の式は変えない。スナップショットとSQLiteの形も変えない。

## ADR-102: コンパイラが見なかった所に書かれた名前を示す（`uncompiled`、Issue #103。ADR-085・ADR-086の次）

### 決定（2026-12-30。前提知識のない利用者役の試用で見つかった）

- 背景: `lcm impact`と`lcm variables`は、解析した構成でコンパイルされたコードの参照だけから答える。FreeRTOSとlwIPの試用で、(1) どの構成も通らないアームの中、(2) マクロが捨てた引数の中（空に定義された`configASSERT(x)`）、(3) 構成のデータベースにないファイルの中、の使用が、何の知らせもなく抜けた。変更の影響を読む人は、抜けたことに気付けない。
- 規則: 解析したファイルに書かれた識別子の字句のうち、どの構成のどの翻訳単位でも、プリプロセスの後の字句の列に現れなかったものを「コンパイラが見なかった字句」とする。三つの原因を区別せず、この一つの規則で扱う。
  - 見た字句（宣言、`sizeof`の中、同じ名前のローカル変数、メンバー名を含む）は、Clangが意味を決めている。ADR-085の記録に参照がなければ、参照ではない。だから候補に入れない。
  - マクロの置換リストの中の字句は、そのマクロがどこかで展開され、字句が残れば、見たことになる。一度も展開されなければ、見なかった字句になる。
  - コメントと文字列の中、`#if`・`#include`などの指示の行（`#define`の置換リストを除く）、`.`・`->`の直後の字句は対象にしない。
- 記録: 見なかった字句のうち、綴りが、解析したファイルに定義のあるか、参照の記録のある、ファイルスコープの変数か関数の名前と同じもの。（ファイル、行、字句を含む関数。関数の外ならnull、名前）の異なる組を1件とする。構成は持たない（どの構成でも見なかったもののため）。内部リンケージで、定義がヘッダーにない名前は、定義のあるファイルの中だけを候補とする。
  - これは名前の一致であり、参照ではない。`variable_references`・`calls`とは別に持ち、指標の値、`kind`、`lcm gate`には使わない。
- 出力:
  - `lcm impact`: `result.uncompiled`に、指定した変数・関数の名前の記録を、パス、行の順で持つ（`path`、`line`、`entity_id`、`symbol`、`module`）。`--function`でも、その関数の名前について同じに出す。`rows`・`counts`には入れない。HTMLは`rows`の次に表を置く。CSVは`limits`と同じく警告としてstderrに件数を出す。
  - `lcm variables`: 行に`uncompiled_files`（その名前の記録があるファイルの一覧）を持つ。`kind`は変えない。HTMLとCSVにも列を出す。
  - 構成のない解析では、コンパイラが何も見ていないので、記録を作らない。
- 解析していないファイルの中は、この規則でも分からない。構成のデータベースにないファイルも、`--source-list`（`git ls-files '*.c'`など）で渡せば字句は読めるので、記録に入る。文書は、変更の影響を調べるときの手順としてこれを勧める。解析していないファイルがあり得ることは、出力の説明に書く。
- 完全でない翻訳単位: プリプロセスが途中で終わった翻訳単位では、見なかったのか分からない字句も候補に入る。漏らさない側に倒す。その翻訳単位は`limits`の`incomplete_translation_unit`に今も出る。
- この決定に含めないもの: 三つの原因の区別、使い方（読み書き）の推定、候補を使った分類、ルートの下にあって解析していないファイルを探すこと。
- 補足（2026-12-30、E47の実装前の確認から）:
  - 観測: 見た字句は、構文解析に渡る字句の綴りの位置から取る（引数は書かれた所、置換リストは`#define`の所を指す）。書かれた字句は展開前の走査がファイルごとに一度だけ出し、翻訳単位は見なかった字句をその一覧の番号の区間で返す。名前は、最後の翻訳単位の後に一度だけ照らす。
  - 展開されたマクロの名前の字句は、見たとする。同じ名前の関数を包むマクロ（`#define mem_free(p) mem_free_(p, __LINE__)`）があると、有効な呼び出しが全部候補になるため。
  - 置換リストの中の仮引数は対象にしない。
  - Eを出せなかった翻訳単位は、何も見なかったものとする（上の「プリプロセスが途中で終わった翻訳単位」を広げる）。参照と呼び出しが記録されないので、見たと数えると黙って抜ける。
  - 内部リンケージの名前の候補には、定義のあるファイルを翻訳単位として解析したときに読んだヘッダーの中も入れる。
  - 関数の名前は、解析したファイルに定義のあるものだけとする（`lcm impact --function`が引けるもの）。変数は、定義がなくても引けるので、参照の記録だけのものも入れる。
  - 展開前の走査が見つけた関数の、頭の名前の字句は対象にしない（使用ではなく定義で、`functions`にある）。どの構成も通らないアームの宣言は、字句だけでは使用と区別できないので残る。
  - 同じ名前の定義が複数のファイルにあるとき: 記録は宛先を持たない。`a.c`の`count`を引いたら、`count`の定義を自分で持つほかのファイルの記録を除いて出す。`uncompiled_files`も同じ。余分が出ることはあっても、抜けることはない。
  - `CAT(foo, _t)`や`#x`で使われた名前は、その綴りではコンパイラに渡らないので候補に出る。
- 版: エンジンの結果、スナップショットのスキーマ、SQLiteのスキーマを上げる。

## ADR-103: 要約と問い合わせが、次にすることを言う（Issue #104）

### 決定（2026-12-30。前提知識のない利用者役の試用で見つかった）

- `analyze --summary`:
  - `result.missing_headers`: 診断`missing_header`のヘッダーの名前ごとに、当たった翻訳単位の数。数の多い順、次に名前。件数を切らない（異なる名前は少ない）。
  - `result.incomplete`: `status`を`partial`にしたもの（`--require-complete`と同じ規則。ADR-006）を、理由ごとに数えたもの。空なら`complete`。
- 構成のないスナップショットに`lcm impact`・`lcm variables`を使ったら、`build_profile_required`（終了10）とし、`--compile-commands`を付けて解析し直すことをmessageに書く。変数の参照と呼び出しは構成の中の事実なので、空の結果や`unknown_entity`は答えにならない。
- `unknown_entity`のmessageに、探した範囲（名前、`FILE:`があればそのファイル、解析したファイルの数）と、解析したファイルにないか、どの構成でもコンパイルされていないかのどちらかであることを書く。
- 警告`unsupported_source_function_declarator`のmessageに、その関数の展開前の値が出ないことを書く。
- ヘルプ: `--root`は出力のパスの基準で、引数のファイルは現在のディレクトリからたどることを書く。`impact --function`は「その関数を呼ぶ関数」と書く。`--cache-dir`に既定の場所と`--no-cache`を書く。
- コードやキーを足すだけで、値と式は変えない。

## ADR-104: 文書とギャラリーをGitHub Pagesで公開する

### 決定（2026-12-30。プロダクトオーナーが承認）

- `main`の`docs/`を、そのまま https://tya5.github.io/legacy-c-metrics/ に出す。ギャラリーのHTMLは、GitHubの画面ではソースしか見えず、保存しないと開けないため。
- サイト用の別の原稿、生成の手順、テーマの設定は持たない。GitHubの既定の変換だけを使う。`docs/index.md`が入口になる。
- `docs/`の文書から`docs/`の外へのリンクは、GitHubのURLで書く（相対パスはサイトで切れるため）。

## ADR-105: 変数の宣言が書かれたファイルを行に示す（`declared_files`、Issue #105。ADR-085・ADR-086の次）

### 決定（2026-12-30。前提知識のない利用者役の試用で見つかった）

- 背景: `lcm variables`は、解析した範囲の使われ方だけで分ける。lwIPの`h_errno`は、利用者のプログラムが読むために`netdb.h`で宣言された変数だが、読む関数が解析した範囲にないので`never_read`になる。分類は規則どおりで正しい。足りないのは、外から使われ得ると気付くための材料である。
- 規則: 変数の定義ではない`extern`宣言（ファイルスコープと関数の中の両方）が書かれた、解析したファイルの一覧を、変数の行に`declared_files`として示す。
  - 公開ヘッダーかどうかは、プロジェクトの決まりなので推測しない。パスの名前（`include/`など）でも判断しない。`kind`は変えず、理由も足さない。読む人が、宣言の場所を見て決める。
  - `.c`に直接書かれた宣言も入れる。ヘッダーを通さない共有が分かり、`static`にするときに消す宣言の一覧にもなる。
- 結び付け: 外部リンケージの変数への参照と同じく、翻訳単位ごとに決める（ADR-055）。
  - 宣言を読んだ翻訳単位が、その変数を自分で定義していれば、その定義のもの。`common.h`の`extern int verbose;`を読む`prog1.c`と`prog2.c`が、それぞれ`verbose`を定義していれば、どちらの行にも`common.h`が出る。
  - 翻訳単位に定義がなければ、その構成で名前を定義するファイルが一つなら、その変数のもの。二つ以上なら、その宣言は決まらない。
  - 決まらない宣言のファイルが、行の決まった一覧にすべて入っていれば、一覧はそのまま正しい。入っていないファイルが一つでもあれば、`declared_files`は空や一部の一覧ではなくnull（決まらない）とする。欠けた一覧を信じて`static`にすると、残った`extern`とぶつかるため。
  - 内部リンケージの変数は空の配列。`kind`と`reasons`は変えない。
- 宣言の位置は、宣言の名前の字句が書かれた所のファイルとする。マクロが作った宣言は、展開された所のファイル（変数の定義の位置と同じ規則）。
- 構成: 行は構成の和なので（ADR-086）、`declared_files`も和とする。どの構成もコンパイルしない所の宣言は、ADR-102の`uncompiled_files`に出るので、ここには入れない。
- 出力: `lcm variables`の行（JSON・CSV・HTML）。パスの順。スナップショットは、ファイルごとに、書かれた宣言の名前を構成ごとに持つ。`lcm impact`には足さない（宣言は使用ではないため）。
- 文書: `never_read`・`unreferenced`は、`declared_files`にヘッダーがあれば、解析していない利用者が使い得るので、消す前に確かめると書く。
- 版: エンジンの結果、スナップショットのスキーマ、SQLiteのスキーマを上げる。
- この決定に含めないもの: 公開ヘッダーの指定（設定）、関数の宣言、宣言の行番号、宣言と定義の型の食い違い。
- 補足（2026-12-30、E48の報告から）: HTMLの空の配列（ADR-048・ADR-095）
  - ADR-095はHTMLの空の配列を空のセルとしたので、`declared_files`のnull（決まらない）と空の配列（宣言がない）が同じに見える。値がないことを、ないという事実と同じに見せてはいけない。
  - HTMLの空の配列のセルは、CSVと同じ`[]`とする。要素のある文字列の配列は、今のとおり1行ずつ並べる。nullと利用不可の値は、ほかの列と同じく空のセルのままとする。すべてのコマンドのHTMLに当てる。

## ADR-106: 件数の隣に、数えられなかった翻訳単位の数を出す（ADR-085・ADR-088・ADR-103の次）

### 決定（2026-12-31。0.4.0を使った、前提知識のない利用者役の試用で見つかった）

- 背景: FreeRTOSの試用で、設定の誤りで解析に失敗した構成が、`lcm impact`の`counts`では`functions: 0`と出た。理由は`limits`の`incomplete_translation_unit`にあるが、件数だけを読むと「使う関数はない」と読める。また、`lcm analyze --summary`は`frontend_error`の件数だけを出すので、何のエラーかを知るには、要約なしで解析し直す必要があった。
- `lcm impact`の`result.counts`の各行に、`incomplete_translation_units`（その構成の`limits`にある`incomplete_translation_unit`の数）を足す。0でなければ、`functions`・`files`・`modules`は「見つかった分」で、全部とは限らない。HTMLの件数の表にも列を足す。
  - `functions`などをnullにはしない。1つのファイルの失敗のために、読めたファイルから分かったことまで隠すことになるため。
- `lcm analyze --summary`の`result.diagnostics`の各行に、`first`（その種類の最初の診断そのもの。封筒の`diagnostics`の要素と同じ形で、スナップショットの順）を足す。全部の文は出さない（要約を短く保つ。ADR-088）。残りは保存したスナップショットにある。
- 行の表、`limits`、`status`、終了コード、指標の値は変えない。スナップショットとSQLiteの形も変えない。
- 作らないもの: `lcm gate`の`--snapshot`と`lcm compare`の`--head`の名前の統一（一つのスナップショットを読むコマンドは`--snapshot`、二つを比べるだけの`compare`は`--base`と`--head`で、決まりは揃っている）、変数の順位（ADR-086）。

## ADR-107: 保存するデータの配置が、版の間で変わったことを見つける（`lcm layout`、ADR-080の次）

### 決定（2026-12-31、利用者の要望。ファームウェアが不揮発メモリーに書いたデータを、次の版が読めなくなる問題を、出す前に見つける）

- 背景: 構造体をそのままフラッシュやEEPROMに書くファームウェアでは、メンバーの追加・並べ替え、配列の長さを決めるマクロ、中に含む構造体、`enum`の途中への値の追加が、前の版の書いたデータを読めなくする。`sizeof`の検査は、大きさの変わらない変化を見つけない。ADR-080は配置を保存するが、比べる出力を作らず、メンバーの型と`enum`の値を持たない。
- 進め方: 型の事実を保存し、比較は保存した事実だけから求める。解析は再実行しない。どの型が保存されるかはコードから決まらないので、利用者が名前で指定する。推測しない。

**1. 保存する事実（エンジンとスナップショット）**

- `clang_record_layout`の`members`の各要素に`type`を足す。typedefと修飾子を除いた型で、配列は要素まで外す。
  - `kind`: `signed_integer`・`unsigned_integer`・`boolean`・`floating`・`pointer`・`enum`・`struct`・`union`・`other`。`char`はターゲットの符号に従う。`_Atomic`・`_BitInt`・`_Complex`・ベクターなどは`other`。
  - `element_bits`: 要素の大きさ。`dimensions`: 配列の長さを外側から並べたもの（配列でなければ空、長さのない末尾の配列はnull）。
  - `spelling`: Clangの正準型の綴り（表示用。`other`どうしの比較にだけ使う）。
  - `target`: `enum`・`struct`・`union`なら、定義のエンティティのID。解析したファイルの中に書かれた定義でなければnull。
- `clang_record_layout`に`byte_order`（`little`・`big`）を足す。
- ファイルに`enums`を足す: そのファイルに書かれた`enum`の定義で、どれかの構成のClangが読んだもの。`id`は（ルート相対パス、`enum`キーワードの[行,列]）、`name`はタグ（なければ、その定義に付いた最初のtypedefの名前、それもなければnull）。構成ごとに`availability`・`unavailable_reason`・`size_bits`・`signed`・`constants`（宣言の順の`name`と`value`。64ビットに収まる値を落とさないよう、`value`は10進の文字列）。可用性はrecordのE（ADR-059・ADR-080）と同じ規則。展開前の走査は足さない。
- 指標ではないので、カタログ、`status`、`--require-complete`には入れない（ADR-080と同じ）。

**2. `lcm layout --db PATH --base ID --head ID [--type [FILE:]NAME]... [--config PATH] [--format json|csv|html]`**

- 調べる型: `--type`があればそれ、なければ設定の`[persistent]`の`types`、それもなければ、名前のある全部のrecord。名前はタグか`aliases`のどちらか。同じ構成で当たる定義が2つ以上あれば`ambiguous_entity`、baseにもheadにもなければ`unknown_entity`（どちらも終了10）。baseとheadの対応は名前で決める（定義のファイルや行が変わってよい）。
- 比べるもの: 中に値で含むrecordをたどって平らにした、メンバー（末端）の並び。末端は、名前の道筋（`in.x`、配列は`items[].x`。匿名の入れ子は道筋に入れない）、先頭からのビット位置、ビット幅、配列の長さと間隔、`kind`を持つ。名前のないビットフィールドは比べない。ポインタの先はたどらない。
  - 同じ末端とは、道筋・位置・幅・配列・`kind`が同じこと（`other`は`spelling`も）。`int`と`long`、typedefの名前の違いは、幅と符号が同じなら違いにしない。データの読み方が変わらないため。
  - headに同じ道筋がなく、同じ位置・幅・配列・`kind`の末端が、baseにない道筋で一つだけあれば、改名とみなす。
  - 末端の`enum`は、定数の名前と値も比べる。改名は、値が同じで名前だけ違う一組とする。
- 型・構成ごとの`status`:
  - `same`: 違いがない。
  - `renamed`: 改名だけ。
  - `extended`: baseの末端と定数が全部そのままか改名で残り、足されたものがある、または全体の大きさだけが違う。
  - `changed`: baseの末端か定数に、なくなったもの、位置・幅・配列・`kind`・値の変わったものがある。`byte_order`の違いもこれ。
  - `added`・`removed`: 片方のスナップショットのその構成にだけある。
  - `undecided`: 上の違いが見つからず、配置が利用不可か、たどる型の`target`がnullで中を確かめられない。理由を付ける。確かめられないことを`same`と言わない。
- 出力: 型ごとに、`status`、両側の大きさと定義の場所、違いの一覧（道筋、`change`の種類`added`・`removed`・`moved`・`resized`・`retyped`・`array`・`renamed`・`value`、両側の値）。型を指定しないときは、`same`は件数だけを出す。スナップショットの版の照合は`lcm compare`（ADR-033）と同じ。
- 「互換である」とは言わない。`renamed`でも意味が変わることはあり、`extended`では、前の版の書いたデータの足された所（詰め物を含む）に何が入っているかは決まらない。

**3. CIで止める**

```toml
[persistent]
types = ["nv_config_t", "src/calib.h:calib"]

[[persistent.exceptions]]
type = "nv_config_t"
reason = "版番号を3に上げ、migrate_v2()で読み替える。#123"  # 必須、空不可
expires = "2027-03-31"  # 必須。この日（UTC）を過ぎたら適用しない
```

- `[persistent]`の`types`に当たる型のどれかが`extended`・`changed`・`removed`・`undecided`で、除外が当たらなければ、終了30。`lcm findings`の`fail_on`と同じく、このコマンド自身が判定する。`lcm gate`は数値の指標と上限の検査なので、混ぜない。`--type`だけなら判定しない（終了0）。
- `extended`も止める。後ろに足しただけでも、前の版の短いデータを読む処理や、並べて書いたデータの間隔に響くため、人が見て決める。
- 除外の期限切れと、使われなかった除外は、`lcm gate`と同じ規則で警告する。
- 比べる相手は、直前のコミットではなく、**製品に入っている版**（リリースのタグ）とする。文書にそう書く。直前とだけ比べると、一度通した変更が次から見えなくなる。

**限界（文書に書く）**: 配置はClangの計算で、実際のコンパイラとの一致は確かめない（ADR-080）。`-fshort-enums`・`-fpack-struct`・`--target`は製品と揃える。値の意味（単位など）、`#define`の定数、手で組み立てたバイト列、圧縮や暗号化は見えない。

**作らないもの**: 保存される型の推測（書き込み関数の追跡）、互換かどうかの判定や点数、移行コードの生成、構成の間の比較、DWARFとの照合、`lcm gate`・`lcm compare`への組み込み。

- 版: エンジンの結果、スナップショット、SQLiteのスキーマを上げる。ADR-080の「比べる出力は作らない」は、構成の間についてだけ残す。
- 実装の順: (1) 保存する事実、(2) `lcm layout`（`--type`と全部）、(3) 設定・除外・終了30と、CIのガイド。
- 補足（2026-12-31、E51の実装前の確認から）:
  - `_Atomic`は修飾子と同じく外し、中の型の`kind`と`target`を出す。`element_bits`は`_Atomic`の付いた型の大きさ、`spelling`は`_Atomic(…)`のまま。`other`にすると、中のrecordや`enum`の変化が`same`になるため。
  - `spelling`には場所を出さない（`struct (unnamed struct)`など）。どの定義かは`target`で分かる。
  - `enum`キーワードがマクロの置換リストに書かれた定義は、recordと同じく（ADR-059）`enums`に入れず、`target`はnull。キーワードがファイルに書かれ、定数だけをマクロで並べたものは入れる。
  - `target`がnullになるのは、エンティティのない定義（マクロの中、解析したファイルの外、`exclude`で除いたファイル）。
  - ヘッダーが自身も翻訳単位のとき、その値は自身の翻訳単位だけで決まる（ADR-024）ので、`enum`の`target`が、`enums`にないIDを指すことがある。`lcm layout`は、見つからない`target`もnullと同じく`undecided`とする。
  - 展開前の走査をしないので、解析に失敗した翻訳単位の`enum`は、利用不可の要素としても出ない。`enums`にないことは、定義がないことの証明ではない。文書に書く。
  - 翻訳単位の一致は、`type`と`byte_order`を含む配置全体で見る。`enum`の`name`は一致に入れず、最初の構成の最初の翻訳単位のものとする。
  - 長さのない配列は、その段だけがnull（`int t[][4]`は`[null, 4]`）。`int a[0]`は`[0]`。ビットフィールドの`element_bits`は宣言した型の大きさ（幅は`size_bits`）。`enum`の`signed`はClangが選んだ整数型の符号で、`lcm layout`は`enum`の末端でこれも比べる。
- 補足（2026-12-31、E52の実装前の確認から。`lcm layout`の対応付け）:
  - 型の対応: タグか`aliases`のどれか一つが共通なら、同じ型とする（`struct cfg`と`cfg_t`の片方がなくなっても、`removed`と`added`にしない）。`--type`は調べる型を選ぶだけで、対応の規則は同じ。
  - 名前が重なるとき: `ambiguous_entity`（終了10）は`--type`で指定した名前だけに使う。全部を調べるときは、同じ構成で名前の重なる定義を、ファイルと名前の組で対応させ、それでも一対一に決まらなければ`undecided`（理由`ambiguous_name`）とする。別々のファイルが同じ名前の構造体を持つのは、Cでは普通であるため。
  - 全体の大きさ: baseより小さくなれば、末端が全部残っていても`changed`とする。`extended`の「全体の大きさだけが違う」は、大きくなったときだけ。小さくなると、前の版が書いた長さや、並べて書いた間隔が合わない。
  - その構成に定義がないとは、`not_applicable`（無効な`#if`の中）と`missing_build_profile`（その構成が読まない）をいう。片側だけなら`added`か`removed`、両側なら行を出さない。ほかの利用不可の理由は`undecided`とする。
  - 両側のどの構成でもコンパイルされていない型は、`--type`で指定されていれば、`build_profile_id`をnullとした`undecided`の1行を出す。全部を調べるときは対象にしない（どの版の製品にも入っていないため）。文書に書く。
  - 構成は構成IDで対応させる。共通の構成が一つもなければ、何も比べられないので`no_common_build_profile`（終了10）とし、messageに両側のIDと、`--compile-commands NAME=PATH`で名前を揃えることを書く。構成の名前の対応は推測しない。
  - 改名は、両側で一対一のときだけ。共用体の同じ位置の二つが一つになれば`changed`。`enum`の定数も同じ。
  - `target`を確かめられないメンバーは、両側ともそのメンバー全体を一つの末端として比べる。違いがなければ`undecided`。片側だけを開くと、定義をマクロに移しただけで`changed`になるため。
  - `enum`の型の符号が変わったメンバーは、改名とみなさない（位置と幅が同じでも、値の読み方が変わるため）。
- 補足（2026-12-31、E52とS45のレビューから。構成と判定）:
  - 比べるのは、両側のスナップショットにある構成だけ。片側だけの構成の型を`added`・`removed`とすると、解析の条件の違いが型の変化に見えるため。比べなかった構成は、`base_only_build_profile_ids`・`head_only_build_profile_ids`と、警告`build_profile_not_compared`に出す。上の「どの構成でもコンパイルされていない型」は「共通の構成のどれでもコンパイルされていない型」と読み替え、片側だけの構成がコンパイルしていれば、理由は`missing_build_profile`とする。
  - `--type`と`--config`は併用できない（`conflicting_options`）。`--config`に空でない`persistent.types`がなければ`invalid_config`。何も調べずに成功させないため。
  - `types`の名前は`--type`と同じ規則で当てる。二つの書き方が同じ型を選んでも、行は一つ。文字列の重複は`invalid_config`。
  - 除外の`type`も`[FILE:]NAME`で、行のbaseかheadの定義のタグか`typedef`の名前に当て、全部の構成に効く。複数が当たれば、設定の先頭のものを適用する。
  - `result`に`evaluated_on`（判定した日付、UTC）と`failing`（止める理由になった行の数）を持つ。`--config`がなければnull。行の`exception`は、適用した除外の`reason`と`expires`。警告は`layout_exception_expired`と`layout_exception_unused`。
  - `same`・`renamed`・`added`では止めない。`added`は新しい版にだけある型で、読めなくなるデータがないため。
- 補足（2026-12-31、0.5.0の試用から。Issue #115）:
  - `status`は、ほかのコマンドと同じ規則（ADR-006）で決める。行が`undecided`で、その理由が利用不可の事実（配置か中の定義の`unavailable_reason`。`not_applicable`と`missing_build_profile`を除く）か`unknown_target`なら、封筒は`partial`とする。`ambiguous_name`は、コードの書き方で決まるので含めない。終了コードは変えない（`--config`なしは0、ありは判定のとおり）。試用では、378型が`frontend_error`で`undecided`なのに`complete`・終了0で、結果を数えるまで気付かなかった。
  - `same`は、`types`に出したかにかかわらず、`same`の（型、構成）の数とする。`--type`・`--config`のときも数える（行にも出る）。0と出て「同じ型がない」と読まれたため。
  - `unknown_entity`は、見つからない名前を全部、一度に返す（`details.names`、指定の順）。最初の一つで止めると、どれがないかを知るのに名前ごとに実行することになる（試用で約13分）。

## ADR-108: 関数の頭を読めなかった本体を、黙って捨てない（Issue #106。ADR-101の次）

### 決定（2026-12-31。#102の作業中に見つかった。同日、S44の実装前の確認で、K&R形式だけの規則から改めた）

- 背景: ADR-101は`EXPORT(int) f(int a) {`を読めるようにしたが、K&R形式は対象外にした。今は`EXPORT(int) old_list(a) int a; {`が結果にも診断にも出ず、`EXPORT(T) old_t(a) T a; {`は名前を`EXPORT`と読む。
- 原因: 展開前の走査は、K&R形式と読めない頭を`;`で捨てる。続くファイル直下の`{`は頭のない塊になり、閉じていなければ診断を出すのに、閉じていれば何も言わずに飛ばす。K&R形式とマクロの組み合わせに限らない。
- 規則1（黙った抜け）: ファイル直下で、前に頭のない`{ … }`は、`unsupported_source_function_declarator`を出し、範囲は`{`から`}`とする。正しいCでは、ファイル直下の`{`の前には必ず頭があるので、これは頭を読めなかった本体である。`#if`の組み合わせの一つでも、同じ`{`に頭があれば、その読み方に従い、この診断は出さない。最後まで残らなかった組み合わせのものも出さない（ADR-025のR2）。
- 規則2（違う名前）: `N1(...) N2(...)`が隣り合い、`N1`の前に型になり得るものがなく（ADR-101の1）、その後ろに引数の宣言と本体が続くものは、`N1`を名前とせず、`unsupported_source_function_declarator`とする。`EXPORT(T) old_t(a) T a; {`と、型を省いた`foo(a) ATTR(x) T a; {`は字句の並びが同じで、マクロを展開しなければ区別できないため。後者は今は値が出るが、診断に変わる（型のない定義はC99で廃止された）。
- 知られた限界: `API EXPORT(T) old_t(a) T a; {`は、`int foo(a) ATTR(x) T a; {`と字句で区別できないので、名前を`EXPORT`と読む。このための仕組みは作らない。
- 構成があれば、Clangが見た関数とEの値は、これまでどおり出る。
- 変えないもの: 頭を読めている定義の名前と値、マクロのないK&R形式、ADR-101の形、値の式、スナップショットとSQLiteの形。頭のない塊のあるファイルは、ほかの読めない関数があるときと同じく、ファイル全体のSの値が証明できない扱いになる。

## ADR-109: 変数を使っている行を示す（`uses`、Issue #107。ADR-085を改める）

### 決定（2026-12-31。利用者が承認。前提知識のない利用者役の試用で見つかった）

- 背景: `lcm impact`は、変数を使う関数までを示し、行は示さない。lwIPの`ip_data`は`ip_current_netif()`などのマクロを通して使われるので、使う関数の本体に`ip_data`という文字がなく、名前で検索しても見つからない。変更の影響を確かめる人は、マクロの定義から逆にたどるしかなかった。
- ADR-085の「参照の位置の一覧は含めない」をやめる。ADR-085のほかの決定（参照の範囲、使い方、参照先、たどるのは1段だけ）は変えない。
- 記録: `variable_references`の1件（構成、関数、名前、参照先、使い方の組）に、その参照が書かれた所の一覧`positions`を足す。要素は`path`・`line`・`macro`で、異なる組を1つとし、パス、行、マクロ名（nullが先）の順。空になることはない。
  - 位置は、変数の名前の字句について、ファイルの中で読む人が見るべき所とする。名前がファイルに書かれていれば（マクロに渡した引数の中を含む）その行で、`macro`はnull。名前がマクロの置換リストか`##`から来ていれば、展開をさかのぼって最初に着く、ファイルに書かれたマクロの名前の行とし、`macro`はそのマクロの名前。
    - マクロの引数の中に書かれたマクロなら、引数に書かれたほうで、外側のマクロではない。`CHECK(`の次の行に`ip_current_netif() != NULL);`とあれば、その次の行と`ip_current_netif`。`CHECK`の定義には、変数への手がかりがないため。置換リストの中の入れ子では、ファイルに書かれた外側のマクロになる。
  - ADR-095の`macro`は引数として渡した名前にもマクロ名を持つが、こちらは持たない。ADR-095は「直す場所がマクロか」、こちらは「その行に変数の名前が書かれているか」を表すため。
  - `path`は、関数のファイルと違うことがある（関数の本体の中で`#include`した`.inc`など）。解析の対象でないファイルに書かれていれば、`#include`をさかのぼり、最初に着いた解析したファイルの`#include`の行とし、`macro`はnullとする。
  - ヘッダーの関数は、組と同じく、翻訳単位ごとの位置の和を取る。
- 出力: `lcm impact`の`relation: "variable"`の行に`uses`を足す。要素は`path`・`line`・`usage`・`macro`で、パス、行、使い方、マクロ名の順。`caller`の行ではnull。行の数、`usages`、`counts`、`limits`、`uncompiled`は変えない。
  - `--function`の行では、行の側（影響を受ける関数）の位置だけを出す。指定した関数の側の行は、その変数を`--variable`で引けば出る。
  - HTMLは`uses`を1件1行で並べる（ADR-095の`members`と同じ）。CSVはほかの配列と同じくJSONとする。
- 文書: 行は解析した時のソースのものなので、ソースを変えたら解析し直す。`macro`がある行には変数の名前が書かれていないことを、出力の説明に書く。
- 作らないもの: ソースの抜粋、列、マクロの展開の途中の段、関数の呼び出しの行（`caller`）、`lcm variables`への行の表示、ポインタの先の読み書き。
- 版: エンジンの結果、スナップショットのスキーマ、SQLiteのスキーマを上げる。`schemas/`の`impact`のスキーマを直す。

## ADR-110: 負債に詳しくない人のための、最初の見方（ガイド`first-look`）

### 決定（2026-12-31、利用者の要望。具体的な指示なしに「分析して」と頼まれたとき、困りごとを言葉にできない人にも役に立つ提案をする）

- 背景: ガイドとエージェント用の説明書（SKILL.md）は、困りごとから選ぶ作りで、負債の順位も「何に困っているか」を利用者が決めることから始まる。負債に詳しくない人は、その困りごとを言葉にできないので、入口がない。
- 決定: よくある負債の種類ごとに、意味、`lcm`での見え方、困ること、プロジェクトの上位の例を見せ、利用者が一つか二つ選ぶ、という手順をガイド（`docs/guides/first-look.md`）と説明書に書く。選んだ後は、今のガイドに進む。
  - 種類は六つ: 長く入り組んだ関数、マクロに隠れた処理、構成ごとに違うコード（`#if`）、グローバル変数、ファイル同士の絡み合い、調べられなかった所。どれも今ある指標と出力で見る。
  - 最初に、調べられなかった所（`partial`の理由）を示す。見えていない所を知らずに、ほかの結果を読まないため。
  - よく変えるファイル（`git log`）と重なる所を、先に勧めてよい。勧める理由を書き、決めるのは利用者とする。
- 作らないもの: 新しいコマンド、負債の点数、種類をまたいだ一つの順位、プロジェクト全体の良し悪しの判定。何が負債かはプロジェクトによるので、`lcm`は事実を出し、選ぶのは利用者とする（負債の順位のガイドと同じ考え）。
- 確かめ方: 目的を書かずに「分析して」とだけ頼む試用（前提知識のないスレッド）で、役に立つ提案が出るかを見る。

## ADR-111: GCCのコマンドでは、Clangであることを示すマクロを定義しない（Issue #113。ADR-016・ADR-084の補足）

### 決定（2026-12-31、利用者が決定。0.5.0の試用で見つかった）

- 背景: `lcm`はGCCのコマンドもClangで読むので、`__clang__`が定義され、`#if defined(__clang__)`のような分岐で、製品（GCCでビルドする）がコンパイルしないアームを選ぶ。Betaflightの`atomic.h`では、Clang用のアームのBlocks構文がエラーになった。エラーにならない書き方なら、製品と違うコードのE・D・Mの値が知らせなく出る。Eは「その構成で実際にコンパイルされるコード」の値であるという前提に反する。
- 規則: ADR-084の条件1と同じく、`argv[0]`のプログラム名がGCC（ターゲットの接頭辞が付いてもよい。`gcc`、`gcc-13`、`gcc.exe`など）のコマンドでは、Clangが自分を示すために定義する定義済みマクロ（`__clang__`、`__clang_major__`、`__clang_minor__`、`__clang_patchlevel__`、`__clang_version__`など、Clang 18.1.8が定義する`__clang`で始まるもの全部）を、コマンドの引数より前で取り消す。コマンドに`-D`でそれらがあれば、コマンドに従う。Clangのコマンドはそのまま。
  - 結果、GCC用のアームを読む。そのアームにClangが読めないGCCだけの書き方（入れ子の関数など）があれば、今と同じく`frontend_error`として利用不可になる。違うコードの値を出すより、出せないと言う。
  - 作る前に、Clangの組み込みヘッダー（`stddef.h`・`stdint.h`・`stdatomic.h`・`arm_acle.h`など、Clangが自分のリソースから読むもの）が、取り消すマクロに頼っていないかを確かめる。頼っているものがあれば、作らずに報告する。
- 変えないもの: `__GNUC__`などの値（Clangの値のまま。GCCの定義済みマクロの取り込みはADR-084のとおり対象外）、`__has_feature`・`__has_extension`・`__has_builtin`の答え（マクロではなくClangの組み込みの判定で、取り消せない。`docs/agent-integration.md`に既知の違いとして書く）。
- 版: 同じコマンドの結果が変わるので、エンジンの結果の版を上げる（キャッシュの古い結果を使わない）。出力の形は変えない。
- この決定に含めないもの: GCCの定義済みマクロの取り込み、GCCを起動して調べること（ADR-005）、設定で切り替える項目、GCC以外のコンパイラ（IAR・armccなど）の識別マクロ。
- 補足（2027-01-01、E58の差分の確認から）: macOSの`gcc`は、Appleの開発ツールがClangに付けた別名で、製品はClang用のアームをコンパイルする。プログラム名が接頭辞も版もない`gcc`で、コマンドの有効なターゲット（`-target`・`--target`、なければ実行しているホスト）がAppleのOSなら、GCCのコマンドとは見なさず、マクロを取り消さない。版の付いた名前（`gcc-14`。HomebrewのGCC）と接頭辞の付いた名前は、今までどおりGCCとする。

## ADR-112: Clangが読んだtypedefの名前を、構成ごとの配置に持たせる（`lcm layout`で型を選ぶ・対応させる。ADR-082・ADR-107の補足）

### 決定（2026-12-31、利用者が決定。0.5.0の試用で見つかった）

- 背景: `typedef struct { … } PG_PACKED x_t;`のように、宣言子の前に属性のマクロがあると、展開前の字句では名前が決められず、`aliases`はnull（ADR-082）。タグもなければ名前のない型になり、`lcm layout`の全部を比べる出力から黙って抜け、`--type x_t`は「解析したファイルにない」と誤って言う。BetaflightのEEPROMのヘッダー`configHeader_t`などが、これで比べられなかった。一方、`lcm layout`が比べる配置（ADR-080）はClangが読んだ構成ごとのもので、Clangはその構成で`x_t`が名前であることを知っている。
- 決定: `clang_record_layout`の要素（構成ごと）に、`typedef_names`を足す。そのrecordの定義を宣言指定子に含む`typedef`の宣言で、Clangが読んだ宣言子のうち名前だけのもの（ADR-082と同じ範囲。ポインタ・配列・関数の宣言子は除き、別の宣言で付けた別名は含まない）の名前を、読む順に、同じ名前は一度。マクロの展開後に読むので、属性のマクロがあっても決まる。別名がなければ空の配列、配置が利用不可ならnull。`aliases`（展開前、構成によらない）は変えない。
- `lcm layout`での使い方:
  - 名前（`--type`、`[persistent]`の`types`、版の間の対応）は、タグ、`aliases`、その構成の`typedef_names`のどれか。対応の規則（一つでも同じなら同じ型、決まらなければ同じファイル同士、それでも決まらなければ`ambiguous_name`）は変えない。
  - 行の`name`は、タグ、なければ`aliases`の最初、なければ`typedef_names`の最初。行の`base`・`head`に、その側の`typedef_names`を出す（タグしかない行でも、利用者が書いた別名で探せるように）。
  - タグも`aliases`も`typedef_names`もない定義（名前のない型）は、今のとおり、それを値で含む型の中でだけ比べる。全部を比べるときに、そうした定義が比べる構成に一つでもあれば、件数を警告（`diagnostics`の`unnamed_record_not_compared`）で知らせる。
  - `unknown_entity`の`message`は、探したもの（タグ、または定義と同じ宣言で付けたtypedefの名前）を言い、別の宣言で付けた`typedef`（`typedef struct foo foo_t;`）はたどらないので、タグで指定するよう書く。「解析したファイルにない」とは言わない。
- ほかのコマンド（`report`・`compare`・`gate`）の名前の規則（ADR-082）は変えない。
- 版: エンジンの結果、スナップショット、SQLiteのスキーマを上げる。`layout`の出力のスキーマも直す。1.0の前なので、古いDBを読み替える仕組みは作らない（ADR-081）。
- この決定に含めないもの: 別の宣言で付けた別名をたどること、`enum`の別名、マクロの展開で現れる定義（ADR-082と同じ）。
- 補足（2026-12-31、E57の質問から）: 警告`unnamed_record_not_compared`が数えるのは、比べる構成のどれかでコンパイルされた名前のない定義のうち、名前のある型（その構成で名前を持つもの）から値で含まれてたどれないもの（どこでも比べられないもの）だけ。入れ子の名前のない定義は、外側の型の中で比べるので数えない。定義ごとに一つ（構成が増えても重ねない）で、件数はbaseとheadで別々に出す（足すと同じ定義を二度数える）。`--type`・`--config`のときは出さない。
- 補足（2026-12-31、E57の差分の確認から）: 名前が「ない」ことと「分からない」ことを分ける。タグがなく、`aliases`がnull（展開前に決められない）で、その構成の配置が利用不可（`typedef_names`がnull）の定義は、名前が分からない定義とする。片方の版だけヘッダーが足りないときに普通に起こる。
  - 片側にしか見つからない型が、`aliases`か`typedef_names`の名前を持ち、もう片側のその構成に名前が分からない定義があれば、`added`・`removed`と言わず`undecided`とする（その定義がその型かもしれない）。`reason`は、名前が分からない定義の配置の`unavailable_reason`（同じファイルのもの、なければパスと位置の順で最初のもの）。タグだけの型は、名前が分からない定義に当たり得ないので、今までどおり`added`・`removed`。
  - 全部を比べるときは、名前が分からない定義の件数も、警告`unnamed_record_not_compared`の`message`にbaseとheadで別々に、名前のない定義とは分けて書く。解析の不足なので、一つでもあれば封筒の`status`は`partial`。
  - 警告の件数は`message`だけに書く（診断の形に`details`を足さない）。

## ADR-113: `lcm report`のCSVとHTMLは、1行に1つのグループと構成、指標ごとに列（ADR-038・ADR-048の改め）

### 決定（2026-12-31、利用者が決定。0.5.0の試用で、三つとも縦長のCSVを並べ替えるスクリプトを自分で書いた）

- 背景: `lcm report --format csv`は「グループ・指標・scope・構成ごとに1行」で（ADR-038）、表計算ソフトで「関数を複雑さの大きい順に並べる」「二つの指標を並べて見る」ことが、そのままではできない。CSVとHTMLは人が読むための形で、エージェントはJSONを使う。
- 決定: `lcm report`の`--format csv`と`--format html`の行は、グループと構成の組で1行とし、指標ごとに列を持つ。JSONは変えない。1.0の前なので、古い形は残さない（ADR-081）。
  - 行: グループ（`--group-by`の単位。scopeは行を分けない）ごとに1行。求めた指標の一つでも構成ごとの値を持つ（E・Dなど）なら、スナップショットの構成ごとに1行とし、構成によらない指標（S・P）の値は各構成の行に同じ値を入れる。どの指標も構成によらなければ、グループごとに1行で`build_profile_id`は空。JSONに行のない組み合わせは、その指標の列をすべて空にする。
  - 列: グループを示す列（その`--group-by`の単位が持つものだけ。名前の規則はADR-038のまま`group_…`）、`build_profile_id`、続いて`--metric`の順に指標ごとの列。指標の列は`<METRIC_ID>_availability`、`<METRIC_ID>_unavailable_reason`、統計（`<METRIC_ID>_entity_count`と、求めた統計のうちその指標の集約分類が持つもの）、その指標の行が持ちうる`evidence`のキー（`<METRIC_ID>_evidence_…`）、`--worst-profile`のときは構成ごとの値を持つ指標だけ`<METRIC_ID>_worst_profile_<stat>_…`の4列（ADR-038の補足と同じ）。列はコマンドとオプション（と、スナップショットが構成を持つか）で決まり、値では変わらない。
  - 順: グループの順、次にスナップショットの構成の順（どちらもJSONの行と同じ）。
  - 逐次の書き出し（ADR-015）: グループの順に読み、1グループ分だけを持って書く。全体をメモリに持たない。
  - 値、RFC 4180の形式、封筒がないこと、警告はstderr、エラーの封筒は、ADR-038のまま。HTMLの表の列と値はCSVと同じ（ADR-048）。
- 変えないもの: JSON、`lcm compare`・`gate`・`findings`・`impact`・`variables`・`layout`のCSVとHTML（行が1件ずつの記録で、指標を横に並べる形ではない）。
- 版: 出力の形だけが変わる。スナップショット、SQLite、エンジンの結果の版は変えない。`docs/agent-integration.md`の列の一覧、ガイド、SKILL.mdを直す。
- 補足（2026-12-31、E56の質問から。カタログの`scopes`が二つ以上の指標、`COGNITIVE_COMPLEXITY`の[S,E]など）:
  - 一つの列に、行によって違うscopeの値を入れない（展開前と展開後を分けて出す原則。Eがない構成でSに替えることもしない）。scopeが二つ以上の指標は、列の名前にscopeを入れ、scopeごとに一組の列を持つ（`COGNITIVE_COMPLEXITY_S_sum`・`COGNITIVE_COMPLEXITY_E_sum`）。scopeが一つの指標は今のまま`<METRIC_ID>_…`。どちらもカタログで決まり、値では変わらない。
  - 構成によらないscope（S・Pなど）の列は、各構成の行に同じ値を入れる。スナップショットが構成を持たなければ、構成ごとの値を持つscopeの列は出さない。
  - 構成ごとの行を作るのは、求めた指標のどれかが、構成ごとの値を持つscopeを持ち、スナップショットが構成を持つとき（カタログで静的に決める。E・Dの名前の一覧を別に持たない）。`--worst-profile`の4列は、構成ごとの値を持つscopeの列の組にだけ付ける。

## ADR-114: コンパイラが見なかった所で、マクロを通して書かれた名前も示す（Issue #119。ADR-102を広げる）

### 決定（2027-01-01。プロダクトオーナーが案Aを承認。前提知識のない利用者役にlwIPの`ip_data`を調べてもらい、3人全員が当たった）

- 背景: コンパイルされた所では、参照の記録がマクロの展開をたどる（ADR-106の`macro`）。コンパイルされない所では、ADR-102の名前の一致が、書かれた字句だけを見る。無効な`#if`の中の`ip_current_netif()`は、`ip_data`を使うのに何の知らせもなく抜ける。グローバル変数をなくす作業では、この漏れがいちばん困る。
- 規則: 見なかった字句（ADR-102）の綴りがマクロの名前で、そのマクロの置換リストをたどると変数か関数の名前に着くなら、その名前の記録とする。
  - たどり方: マクロMの`#define`の置換リストに書かれた識別子（ADR-102が対象にする字句と同じ。仮引数と`.`・`->`の直後を除く）へ進み、それがマクロの名前ならさらに進む。同じ名前の`#define`が複数あれば（アームごとの定義など）、全部をたどる。`#undef`と、どの`#define`がその場所で有効かは見ない。一度通った名前には戻らない。
  - 使う`#define`: 字句のあるファイルに書かれたものと、ほかのファイルから見え得るもの。ほかのファイルから見え得ないのは、自分のエントリを持つ翻訳単位で、ヘッダーとして読んだ翻訳単位が一つもないファイルのもの（`.c`の中だけのマクロ。`BUF`のような同じ名前が別の`.c`にあっても取り違えない）。
  - 着いた名前が候補になるかは、ADR-102と同じ規則を、字句のあるファイルに当てて決める（内部リンケージの名前は、その定義のあるファイルとそのヘッダーの中だけ）。
  - 関数形式のマクロの名前の後ろに`(`があるかは見ない。これも名前の一致であり、参照ではない。余分が出ることはあっても、抜けない側に倒す。
- 記録: ADR-102の組に`macro`（その場所に書かれたマクロの名前。名前そのものが書かれていればnull）を足し、（ファイル、行、関数、名前、`macro`）の異なる組を1件とする。同じ字句が変数・関数の名前でもマクロの名前でもあれば、両方の記録になる。順は行、名前、`macro`（nullが先）。
- 出力:
  - `lcm impact`の`uncompiled`の要素に`macro`を足す。HTMLは、`uses`と同じ書き方でマクロの名前を添える。
  - `lcm variables`の`uncompiled_files`には、マクロを通した記録のファイルも入る。`kind`は変えない。
  - 指標の値、`lcm gate`には使わない（ADR-102と同じ）。
- 置き場所: どの字句がどのマクロの置換リストにあるかは、エンジンの展開前の走査が`written_identifiers`と同じ一度の走査で返す。たどるのは、最後の翻訳単位の後に名前を照らす所の一か所だけとする。
- 含めないもの: 読み書きの推定、コンパイルされない所のマクロの展開、`#if`の式の中の名前、`##`で作られる名前。
- 知られた限界: 構成もソース一覧も渡していないファイルとアセンブリは、今と同じく分からない。
- もう一つの限界（2027-01-01、E60の確認から）: コンパイルされた所で展開されたマクロは「見た字句」なので、解析した構成では名前に着かず、別のアームの`#define`でだけ着くときは出ない（lwIPの`ip_current_is_v6()`は、IPv4だけの構成では`0`）。「見なかった字句」だけを扱うADR-102の線は動かさない。動かすと、空に定義されたアサートのような、展開された全部のマクロが候補になるため。その設定の構成を足せば`uses`に出るので、ガイドにそう書く。
- 版: エンジンの結果、スナップショットのスキーマ、SQLiteのスキーマ、`schemas/impact.schema.json`を上げる。ガイド`change-impact.md`の、マクロの名前を集めて検索する手順は消す。

## ADR-115: ほかの翻訳単位の失敗で決まらない値は、失敗した翻訳単位の値と理由を分ける（Issue #120。ADR-035・ADR-091・ADR-093の補足）

### 決定（2027-01-01。プロダクトオーナーが案Aを承認）

- 背景: 構成の翻訳単位が全部そろわないと決まらない値は、一つの翻訳単位の失敗で、ほかのファイルでも利用不可になる。値を出さないのは正しい（ADR-093）。しかし、呼び出し・依存・シンボルの値は`incomplete_call_graph`などの理由を持つのに、マクロとincludeの値は、失敗した翻訳単位の理由（`frontend_error`など）をそのまま持つ。lwIPでは、失敗した翻訳単位が2つなのに、要約が`frontend_error`を397ファイル（全部）と出し、全部が失敗したように読めた。
- 理由`incomplete_translation_unit`を足す。意味は「ほかの翻訳単位の解析が完全でなく、見落とし得るので、この値を決められない」。可用性は、同じ種類のほかの理由とそろえて`unknown`とする。
- 当てる値: マクロ定義の構成ごとの値（`M_*`と、マクロの`MACRO_TRACE_COVERAGE`）、ファイルの`M_UNUSED_COUNT`、includeの値（`INCLUDE_FAN_IN`、`RECURSIVE_INCLUDE_COUNT`、`CIRCULAR_INCLUDE_COUNT`、`HEADER_COUPLING`）。利用不可の原因が、そのファイル自身を主ファイルとする翻訳単位の失敗なら、今の理由（その翻訳単位の理由）のままとする。両方あれば、自分の失敗の理由を出す。原因が別の翻訳単位（使えないデータベースのエントリ、ADR-093の「読んだファイルが全部は分からない単位」、そのヘッダーを読んで失敗した単位）なら、`incomplete_translation_unit`とする。
- 変えないもの: どの値が利用不可になるか。`incomplete_call_graph`・`incomplete_dependency_graph`・`incomplete_symbol_references`。ヘッダーの関数・recordのEなど、読んだ翻訳単位の間の一致で決まる値の理由（ADR-024）。
- `lcm analyze --summary`の`result`に`incomplete_translation_units`を足す。解析が完全でない翻訳単位のある構成ごとに、`build_profile_id`、その数`count`、入力順で最初のもののパス`first`を持つ。数え方は`lcm impact`の`counts`の`incomplete_translation_units`と同じ判定を使い、二つ目の判定を作らない。なければ空の配列。
- `unavailable`・`incomplete`の`files`の意味（その理由の値を一つでも持つファイルの数）は変えない。
- 版: スナップショットのスキーマと`schemas/analyze-summary.schema.json`を上げる。式の版は変えない（値の式は同じ）。SQLiteの表の形は変えないが、理由の語彙が増えるので版を上げる。ガイド`build-inputs.md`の`files`の説明は、新しい出力に合わせて書き直す。
- 補足（2027-01-01、E61の質問から）: `INCLUDE_COUNT`と`INCLUDE_FAN_OUT`の理由は変えない。読んだ単位の間で一致する値（ADR-024）で、全単位にわたる数ではないので、見落としはない。
- 補足（2027-01-01、E61の質問から）: `first`は、解析が完全でない解析対象の単位のうち入力順で最初のもの、それがなければ保存した診断の順で最初の使えないエントリ。`count`は`lcm impact`と同じ（構成、パス）の集合。

## ADR-116: 入口とコマンドの文は英語、ガイドと設計文書は日本語（Issue #124）

### 決定（2027-01-01。プロダクトオーナーが承認）

- 背景: READMEも`--help`も日本語だけで、日本語を読まない人は、何のツールかも打ち方も分からない。
- `README.md`は英語、`README.ja.md`は日本語とし、互いに先頭で案内する。片方の内容を変えたら、同じ変更でもう片方も直す。インストールの手順に版の番号を書かない（準備から公開までの間、まだない版を案内してしまうため）。
- `lcm`が出す文は英語だけとする: `--help`の全部と、`lcm catalog`の`name`・`definition`。エラーとHTMLは前から英語。言語を切り替える仕組みは作らない。
- `docs/metric-catalog.md`の指標表の名前と定義の列は、`lcm catalog`と同じ英語の文にする（文書と実装の一致をテストで確かめているため、訳を二つ持たない）。表の外の説明は日本語のままとする。
- ガイド、設計文書、`SKILL.md`、リリースノート、`schemas/`の説明は日本語のままとし、英語のREADMEにそう書く。
- 指標の意味と式は変わらないので、式の版、スキーマの版、SQLiteの版は変えない。

## ADR-117: `lcm impact --callers`で、呼び出し元を入口までたどる（Issue #121。ADR-085の「1段だけ」を呼び出し元に限って改める）

### 決定（2027-01-01。プロダクトオーナーが案Aを承認）

- 背景: グローバル変数を引数渡しに変えるには、変数を使う関数だけでなく、値を作る所からそこまでの間の関数にも引数が要る。試用では3人中2人が、`--function`を繰り返すスクリプトを自分で書いた。
- `lcm impact`に`--callers`を足す。始まりは、`--variable`なら`rows`の関数（初期化子は関数でないので始まりにならない）、`--function`ならその関数。構成ごとに、保存した直接の呼び出し（ADR-046の`function`の辺）を、新しい関数がなくなるまで呼び出し元へたどる。
- 変数を通したつながりは、今と同じく1段だけとする。ADR-085の「何段もたどると大半の関数に届く」は、変数を通したつながりについての理由で、呼び出し元だけならその関数に着く経路の上の関数に限られる。
- `result.callers`: `--callers`がなければnull。あれば、たどった関数（始まりを含む）を構成ごとに1件ずつ持つ。
  - `build_profile_id`、`path`、`entity_id`、`symbol`、`module`
  - `step`: 始まりからの最も少ない段数。始まりは0
  - `callers`: この関数を直接呼ぶ関数（`path`、`entity_id`、`symbol`）の一覧。パス、関数の順。呼ばれる所がいくつあっても1件
  - `uncompiled_files`: この関数の名前か、その名前に着くマクロが、コンパイラの見なかった所に書かれているファイル（ADR-102・ADR-114。`lcm variables`の同じ名前の列と同じ意味）
  - 順は、構成ID、`step`、パス、関数。再帰は、同じ関数を二度たどらないことで止まる。経路は並べない（経路の数は関数の数に対して爆発し得るが、この形の大きさは呼び出しの辺の数を超えない）。
- 途切れる所: `--callers`を付けたとき、`limits`の`called_through_pointer`と`ambiguous_name`を、たどった関数すべてについて出す。どの関数のことかが分かるように、`called_through_pointer`の`entity_id`に、ポインタで呼ばれ得る関数のIDを入れる（`--callers`の有無によらない。今はnull）。`callers`が空の関数を「入口」と呼ばない。理由が一つもないときに、解析した範囲では呼ぶ関数がないと言えるだけである。
- HTML: `--callers`を付けたとき、関数、段数、呼ぶ関数、途切れる理由の表を足す。`callers`が空で理由があれば、その理由を同じ行に書く。
- CSVは行の種類が一つだけなので、`--callers`と`--format csv`は併用できない（`conflicting_options`、終了10）。
- `rows`、`counts`、`uncompiled`は変えない。エンジン、スナップショット、SQLiteの版は変えない（保存済みの結果をそのまま使える）。`schemas/impact.schema.json`を改める。
- 作らないもの: 途中で止める指定、段数の上限、経路の一覧、図、変数を通した2段以上の追跡、呼び出しの行番号（保存していない。関数の名前で検索できる）。

## ADR-118: ギャラリーの入口を、動画の12枚の画面にする（ADR-104・ADR-116の補足）

### 決定（2027-01-02。プロダクトオーナーが承認）

- 背景: 動画とREADMEから来た人が最初に開くギャラリーは、日本語の説明文だった。動画で見た画面は、どこにも開ける所がなかった。
- `docs/gallery/index.html`を入口にする。動画の12枚の画面を並べ、1枚ずつ開いて名前と数字を見られるようにする。今までの3つの例は、その下に続ける。
- このページの文は英語とする（ADR-116の「入口」に当たる）。説明の`docs/gallery/README.md`は日本語のままとする。
  サイトでは`index.html`がある所の`README.md`はページにならないので、説明へのリンクはGitHubのURLで書く。
- 画面はAIエージェントが作ったもので、`lcm`自体の画面ではないことを、ページに書く。元のコマンドも画面ごとに書き、出力するコマンドがないものは、そう書く。
- ページは1つのHTMLファイルとし、外から何も読み込まない。サイト用の生成の手順は持たない（ADR-104のまま）。`lcm`に画面を作る機能は足さない。

## ADR-119: 変更の前後を比べて、影響範囲を一度に出す（`lcm impact --base`、Issue #127。ADR-085・ADR-117の次）

### 決定（2027-01-02。プロダクトオーナーが承認）

- 背景: 変更をレビューする人は、変わった関数と変数を自分で拾い、`lcm impact`で一つずつ調べて、まとめる必要がある。
- 形: `lcm impact --db PATH --base ID [--snapshot ID] [--callers] [--config PATH] [--allow-incompatible] [--format json|csv|html]`。`--variable`・`--function`・`--base`のどれか一つを指定する。`--base`は変更前、`--snapshot`は変更後（省けば最後に公開したもの）。`lcm variables`・`lcm gate`の`--base`と同じ形にする。解析は再実行しない。
- 差分ファイルは入力にしない（FR-023・ADR-056のまま）。スナップショットはソースの文を持たないので、差分の行番号が解析した版とずれていても気付けず、消した関数と消した書き込みの影響も分からないため。ここで出すのは人とエージェントが読む一覧で、解析し直す範囲を決めるためには使わない（ADR-085と同じ）。

**1. 保存する事実（エンジンとスナップショット）**

指紋は、字句の並び（種類と綴り）のSHA-256。位置、空白、コメントを含まない。

- 関数の`written_sha256`: 頭から本体の終わりまでの、書かれた字句。すべてのアームと、中の指示の行を含む。展開前の走査が頭を読めない関数（`effective_only`）はnull。
- 関数の構成ごとの`compiled_sha256`: 同じ範囲の、プリプロセスの後の字句。組み込みの`__LINE__`・`__COUNTER__`・`__DATE__`・`__TIME__`・`__TIMESTAMP__`から来た字句は、値ではなくマクロの名前で数える。文字列化や連結を通った値は区別せず、余分に「変わった」とする側に倒す。ヘッダーの関数で翻訳単位により違えば、異なる指紋を並べ替えたもののSHA-256とする。その構成でコンパイルされなければ持たない。Eを出せなかった翻訳単位の関数は「利用不可」とし、コンパイルされないことと区別する。
- 変数（ADR-085のentity）の構成ごとの`compiled_sha256`: 定義の宣言の、プリプロセスの後の字句。`int a = 1, b = 2;`の`b`に`a`の字句が入ってよい（余分に出る側）。
- ファイルの`outside`: 関数の外の書かれた字句を、外側の宣言ごと（波括弧・丸括弧の外の`;`まで）と、指示の行ごとに分けたものの一覧。要素は`start_line`・`end_line`・`sha256`で、書かれた順。マクロ、`struct`、`typedef`、宣言を別々の仕組みにせず、この一つで扱う。
- どれも指標ではないので、カタログ、`status`、`--require-complete`には入れない。走査の回数は増やさない。

**2. 変わったもの（`result.changes`）**

- 前後の対応は、関数はADR-033・ADR-100（`lcm-diff`の同じ対応）、変数は（ファイル、名前）。改名と、ファイルをまたぐ移動は推測せず、`removed`と`added`になる。
- 要素: `entity`（`function`・`variable`）、`path`、`line`、`entity_id`、`base_entity_id`、`symbol`、`module`、`how`、`build_profile_ids`。片方にしかなければ、ない側のIDはnull、`path`・`line`はある側のもの。順は`path`、`line`、`entity`、ID。
- `how`（一つ以上、この順）: `added`・`removed`（片方のスナップショットにしかない）、`written`（`written_sha256`が違う）、`compiled`（`build_profile_ids`の構成で、`compiled_sha256`が違うか、片方でだけコンパイルされる）。`written`がない`compiled`は、マクロの定義、ビルドの指定、囲む`#if`などが変わったためである。`compiled`がない`written`は、どの構成もコンパイルしない所の変更である。
- 指紋が利用不可なら、変わったとも変わらないとも言わない。その翻訳単位を`limits`の`incomplete_translation_unit`に出す。
- 比べる構成は、両方のスナップショットにあるものだけとする。片方だけの構成は`limits`に`profile_in_one_snapshot`として出す。共通の構成がなければ`base_snapshot_mismatch`（終了32）。

**3. 影響（`result.rows`）**

- 変わったもの一つごとに、`build_profile_ids`の構成（`added`・`removed`ならそれがコンパイルされた構成）について、今の`--function`・`--variable`と同じ規則で求める。変更前と変更後の両方のスナップショットから求めて合わせる。書き込みを消した関数では、変更前の書き込みに頼っていた関数が影響を受けるため。
- `compiled`がない`written`だけのものは、その構成の動きを変えないので行を作らない。
- 行は、変更後のスナップショットにある関数・初期化子だけを、変更後のIDで出す。行に`changed`（`entity`・`path`・`entity_id`・`symbol`。`removed`なら変更前のID）と、`sides`（関係がある側。`base`・`head`）を足す。`--variable`・`--function`ではどちらもnull。`uses`は、`head`があれば変更後の行、なければ変更前の行とする。
- 同じ関数が複数の変更から影響を受ければ、変更ごとに行を出し、`counts`では1回だけ数える。変わったもの自身も、ほかの変更の影響を受ければ行に出す。
- `limits`と`uncompiled`の要素に`side`（`base`・`head`。今の使い方ではnull）を足す。名前の候補（`uncompiled`）は、変更後のもの。`removed`のものだけは、変更後には記録がないので、変更前のもの。
- `--callers`の始まりは、変わった関数のうち変更後にあるもの（ADR-117の`--function`と同じ）。変更後のスナップショットだけをたどる。

**4. 調べられなかった変更（`result.unfollowed`）**

- 両側の`outside`を、ファイルごとに指紋の個数で比べ、片方に多いものを出す。要素は`side`・`path`・`start_line`・`end_line`・`kind`・`symbol`。`kind`は、その範囲に定義のあるもので`macro`・`record`・`enum`、どれでもなければ`other`。順は`path`、`side`、`start_line`。
- その範囲に、`changes`に出た変数か、`changes`に出た`written_sha256`がnullの関数の定義があれば出さない。ファイルが片方にしかないときも同じ規則で出す。
- 空なら、変わった字句のすべてが`changes`で説明できるという意味になる。

**5. 出力と版**

- 結果に`base_snapshot_id`を足す（`--base`がなければnull）。`changes`・`unfollowed`も同じ。封筒、終了コード、版の照合（ADR-033）は今のまま。影響があっても終了0とし、合否は`lcm gate`に任せる。
- CSVは`rows`だけとし、`changes`・`unfollowed`の件数を警告としてstderrに出す。HTMLは、変わったもの、影響、調べられなかった変更、の順に置く。
- エンジンの結果、スナップショットのスキーマ、SQLiteの版を上げる。今の`--variable`・`--function`の行の数と値は変えない。

- 作らないもの: 差分ファイル・PRのAPIの読み込み、Gitの操作、改名の推測、2段以上の変数の追跡、影響の点数や順位、合否の判定。`struct`・`union`・`enum`を使う関数の一覧は、型を使う所の記録が要るので、次の段とする（Issue #128）。
- 完了条件: Issue #127。
- 補足（2027-01-02、E61の実装前の質問から）:
  - 名前で数える組み込みのマクロに、`__FILE__`・`__BASE_FILE__`・`__FILE_NAME__`を足す。前後を別のディレクトリで解析すると、`assert`を使う関数が全部「変わった」と出るため。
  - `outside`の括弧の深さ: `#if`の群のアームは、どれも`#if`の直前の状態（深さと、途中の宣言）から始める。`#endif`の後は最後のアームの状態を使い、`#else`がなければ、何も書かれていないアームを最後とみなす。深さは0より下げない。宣言の途中にある群は、全部のアームの字句をその宣言の要素に入れる。`#ifdef __cplusplus`で囲んだ`extern "C" {`で、ヘッダー全体が一つの要素にならないようにするため。
  - 字句の並びが同じで意味の違う変更を落とさないために、指示の終わりと、`#define`の関数形式の`(`を、印として指紋に入れる（`written_sha256`の中の指示も同じ）。宣言の要素には、途中に指示がある位置の印を入れる（中身は指示の要素に入る）。空白の量は入れない。
  - 深さ0で`)`の直後に来る`{`は本体とみなし、その`}`で要素を終える。頭を読めない関数と、次の宣言を分けるため。
  - 変数の`compiled_sha256`も、ヘッダーを読む翻訳単位のどれかがEを出せなければ「利用不可」とする。関数も同じ（今のEの値と同じ規則）。
  - 片方の側で、そのファイルの翻訳単位がEを出せなかったために記録がない変数と`effective_only`の関数は、`removed`・`added`としない。変わったとも変わらないとも言わず、`limits`に出す。
  - `written`が変わり、どちらかの側の`compiled_sha256`が利用不可の構成は、`build_profile_ids`に入れて影響を求める（`how`に`compiled`は入れない）。コンパイルされない変更と見分けられず、行を作らないと黙って抜けるため。上の「`compiled`がない`written`は、どの構成もコンパイルしない所の変更である」は、`build_profile_ids`が空のときに限る。
  - `#pragma`は、プリプロセスの後の字句に種類だけが現れるので、`compiled_sha256`には種類だけが入る。中身の変更は`written_sha256`か`outside`に出る。
- 補足（2027-01-02、C90の実装前の質問から）:
  - 同じ行が変更前と変更後の両方にあれば、`usages`・`uses`・`changed_usages`は、どれも変更後のものとする。変更後になければ、どれも変更前のものとする。三つが同じ版の事実になる。
  - 初期化子にはIDがないので、変更前だけの関係の初期化子の行は、変更後の同じファイルに、同じ名前の変数を使う初期化子があるときだけ出す。変数のファイル（`variable_path`）は問わない。定義が消えて`extern`だけが残ると、変更後の参照先のファイルがnullになり、残った使用が抜けるため。初期化子が消えたときは、その変数か関数自身が`changes`に出る。

## ADR-120: 引数や戻り値を変えた関数を、版の間で同じ関数として対応させる（Issue #129。ADR-033のE23の補足に段を足す）

### 決定（2027-01-02。プロダクトオーナーが承認）

- 背景: 頭が変わった関数は、IDでも署名でも対応せず、`removed`と`added`になる。`lcm impact --base`では影響先が2行ずつ並び、`lcm gate --base`では、前から上限を超えていて悪くなっていない関数が`new`の違反になる。引数や戻り値の変更は、どちらの用途でも代表的な変更である。
- 規則: `source`の関数の対応に、(3)（署名が同じもの）の次の段(4)を足す。残りのうち、同じファイルで名前（`name`）が同じものが、baseとheadにそれぞれちょうど一つずつあれば、同じ関数として対応させる。名前がnullの関数はかけない。
- 一意でなければ、今と同じく`added`・`removed`と`ambiguous`・`candidates`とする。同じ名前の定義が複数の条件アームにあり、二つ以上の頭が変わったときは、どれがどれか決まらないので対応させない。
- `base_entity_id`・`base_source_range`・`moved`の付け方は、ほかの段と同じとする。`compare`・`gate`・`impact --base`は同じ対応を使う。
- ADR-001の「関数名だけによる統合や対応付けはしない」は、一つのスナップショットの中で、アームごとの別の定義を一つにまとめないための規則として残す。版の間では、ほかの手がかりで対応しなかったものがファイルに一つずつだけ残ったときに限り、名前を使う。
- 含めないもの: 改名とファイルをまたぐ移動の推測、`source`の関数と`effective_only`の関数の対応（ADR-100のまま）。
- 版: スナップショットもSQLiteも変えない。対応の結果が変わるだけで、式の版は上げない（ADR-100と同じ）。

## ADR-121: HTMLの表では、エンティティのIDの列を右端に置く（Issue #130。ADR-048の列の順を改める）

### 決定（2027-01-02。プロダクトオーナーが承認）

- 背景: HTMLの列はCSVと同じ、キーの名前の順に並ぶ。長いIDが前に来るので、`lcm impact --base`では、影響を受ける関数の名前が幅1400ピクセルの画面の外に出る。HTMLは人が読むものである（ADR-048）。
- 規則: HTMLのどの表でも、エンティティのIDを値とする列（`entity_id`、`base_entity_id`、`changed_entity_id`、`report`の集計単位の関数・マクロ・recordのID、`compare`の`candidates`）を、ほかの列の後に置く。どちらの組の中でも、今の順を保つ。列の数、名前、値は変えない。
- `build_profile_id`・`metric_id`・規則とモジュールのIDは、人が書いた短い名前なので動かさない。
- 並べ方はHTMLを書く一か所で決め、コマンドごとに持たない。
- CSVとJSONは変えない。CSVは、プログラムが読むため。
- 補足（2027-01-02。プロダクトオーナーが承認）: IDの列を動かすだけでは、`changed_path`・`changed_symbol`などの列が前に残り、影響を受ける関数の名前はまだ画面の外だった。行の表（`<table id="rows">`）では、その行が何についてのものかを示す列を左端に置く。ファイル（`path`。`compare`・`gate`では`source`）、名前（`symbol`。`layout`では型の`name`）の順とする。その後にほかの列、最後にIDの列が続く。`report`は今もこの順なので変わらない。行の表のほかの表は、人が読む順に見出しを書いているので、IDの列だけを動かす。
