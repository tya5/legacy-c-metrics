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
| LOC | Total lines | S | lines | file | なし | P1 | Number of physical lines in the file |
| BLOC | Non-blank lines | S | lines | file | なし | P1 | Number of physical lines, excluding lines that are whitespace only and not covered by any token (ADR-004) |
| CLOC | Comment lines | S | lines | file | なし | P1 | Number of physical lines covered by comment tokens (including lines that mix them with code; ADR-004) |
| SLOC | Source lines | S | lines | file | なし | P1 | Number of physical lines covered by code tokens (including lines that mix them with comments; ADR-004) |
| STATEMENT_COUNT | Statement count | S/E | count | function | 任意: compile_commands | P1 | Number of C statements in the function body. Counts declaration statements, expression statements, if, switch, while, do, for, goto, continue, break, return and asm; does not count compound statements, null statements, labels or else (ADR-030) |
| FUNCTION_COUNT | Function count | S/E | count | file | 任意: compile_commands | P1 | Number of functions whose definitions were detected |
| AVG_FUNCTION_LOC | Average function LOC | S | lines | file | なし | P1 | Sum of function LOC / number of functions |
| MAX_FUNCTION_LOC | Maximum function LOC | S | lines | file | なし | P1 | Largest function LOC |
| FUNCTION_LOC | Function LOC | S | lines | function | なし | P1 | Inclusive number of physical lines from the first declaration token of the function to the matching closing `}` (ADR-004) |

## 4. 展開前・展開後複雑度

| ID | 指標 | スコープ | 単位 | entity | 入力 | フェーズ | 定義 |
|---|---|---|---|---|---|---|---|
| S_COMPLEXITY | Branch complexity before macro expansion | S | points | function | なし | P1 | Direct text of all conditional arms, counted with `LCM-BC-v1` |
| S_MAX | Maximum complexity before macro expansion | S | points | file | なし | P1 | Maximum of the functions' S values |
| S_AVERAGE | Average complexity before macro expansion | S | points | file | なし | P1 | Arithmetic mean of the functions' S values |
| S_TOTAL | Total complexity before macro expansion | S | points | file | なし | P1 | Sum of the functions' S values |
| S_BRANCH_COUNT | Branch count before macro expansion | S | count | function | なし | P1 | Number of if statements + number of case/default labels in switch + number of ternary operators |
| S_LOOP_COUNT | Loop count before macro expansion | S | count | function | なし | P1 | Number of while statements + number of do statements + number of for statements |
| S_CONDITION_COUNT | Condition count before macro expansion | S | count | function | なし | P1 | Number of logical operators (&& and logical OR). S_COMPLEXITY = 1 + S_BRANCH_COUNT + S_LOOP_COUNT + S_CONDITION_COUNT |
| E_COMPLEXITY | Effective branch complexity after macro expansion | E | points | function | compile_commands | P1 | The AST after macro expansion, counted with `LCM-BC-v1` for each build profile |
| E_SOURCE | Branches from source-written tokens | E | points | function | compile_commands | P1 | The deciding token is written in the input source |
| E_MACRO_BODY | Branches from macro replacement lists | E | points | function | compile_commands | P1 | The deciding token is generated from a macro replacement list |
| E_BUILTIN_OR_GENERATED | Branches of built-in or generated origin | E | points | function | compile_commands | P1 | Generated by compiler built-ins and the like, and not classifiable as another origin |
| E_UNRESOLVED | Branches of unresolved origin | E | points | function | compile_commands | P1 | The origin of the deciding token cannot be determined |
| E_CONDITIONAL_ACTIVE_COUNT | Effective branches inside conditional arms | E | count | function | compile_commands | P1 | Branches inside the selected conditional arms. Not a term of the E sum breakdown |
| E_MAX | Maximum effective complexity | E | points | function | compile_commands | P1 | Maximum across build profiles |
| E_MIN | Minimum effective complexity | E | points | function | compile_commands | P1 | Minimum across build profiles |
| E_AVERAGE | Average effective complexity | E | points | function | compile_commands | P1 | Arithmetic mean across build profiles |
| E_RANGE | Effective complexity range | D | points | function | compile_commands | P1 | E_MAX - E_MIN |
| E_CONFIG_COUNT | Number of distinct E values | D | count | function | compile_commands | P1 | Number of distinct values the E_COMPLEXITY of the function takes across build profiles. 1 if all profiles agree |
| D_COMPLEXITY | Expansion difference | D | points | function | compile_commands | P1 | E_COMPLEXITY - S_COMPLEXITY |
| D_POSITIVE_COUNT | Profiles with an increase | D | count | function | compile_commands | P1 | Number of build profiles where D > 0 |
| D_NEGATIVE_COUNT | Profiles with a decrease | D | count | function | compile_commands | P1 | Number of build profiles where D < 0 |
| D_MACRO_SHARE | Macro-origin share | D | ratio | function | compile_commands | P2 | E_MACRO_BODY / E_COMPLEXITY of the same entity and profile. Has a value only when both are available; if either is unavailable, it has that same availability (that of the first one in the order denominator, then numerator). not_applicable if E_COMPLEXITY is 0 (ADR-053) |
| D_CONDITION_SHARE | Conditional-selection share | D | ratio | function | compile_commands | P2 | E_CONDITIONAL_ACTIVE_COUNT / E_COMPLEXITY of the same entity and profile. Availability and a zero denominator as for D_MACRO_SHARE. It overlaps the breakdown by origin, so it cannot be added to D_MACRO_SHARE (ADR-053) |

基準式は要件仕様書で固定し、プロファイル名と式バージョンをスナップショットへ保存する。
基本式は`LCM-BC-v1`であり、標準McCabe式との数値互換性を主張しない。

E_MAX、E_MIN、E_AVERAGE、E_RANGE、E_CONFIG_COUNT、D_POSITIVE_COUNT、D_NEGATIVE_COUNTは`lcm analyze --profile-stats`指定時だけ、関数ごとに構成をまたいで計算する（FR-030）。その関数のEがnot_applicableの構成と、コンパイルDBにそのファイルのエントリがない構成（その構成ではビルドしない）は対象から外す。残る構成のどれかでEがavailableでなければ、7つとも最初のその構成の状態・理由とし、一部の構成だけで計算しない。残る構成がなければnot_applicable。

## 5. 認知・保守性

| ID | 指標 | スコープ | 単位 | entity | 入力 | フェーズ | 定義 |
|---|---|---|---|---|---|---|---|
| COGNITIVE_COMPLEXITY | Cognitive complexity | S/E | points | function | 任意: compile_commands | P2 | `LCM-COG-v1`. A control structure adds 1 + depth and `else` adds 1; a sequence of logical operators (&& and logical OR) adds, per expression, at its first operator and at each change of kind (ADR-039) |
| NESTING_DEPTH | Maximum nesting depth | S/E | depth | function | 任意: compile_commands | P1 | Maximum number of nested bodies of if/switch/while/do/for. A control structure directly in the function body is 1. else if stays at the same depth. 0 if there is no control structure |
| PARAMETER_COUNT | Parameter count | S | count | function | なし | P1 | Number of formal parameters of the function definition. `(void)` is 0; `...` is not counted |
| LOCAL_VARIABLE_COUNT | Local variable count | E | count | function | compile_commands | P2 | Number of block-scope variables defined by the declaration statements met in the same traversal of the function body as the E of STATEMENT_COUNT (including for initializers and statement expressions). static local variables are counted; block-scope extern declarations, function declarations, typedefs, tags, enumerators and formal parameters are not. Each declarator of a multiple declaration counts as one. Declarations that come from macro expansion are counted (ADR-049) |
| GLOBAL_ACCESS_COUNT | Global access count | E | count | function | compile_commands | P2 | Number of occurrences of expressions that refer to file-scope variables (including extern and file-scope static, excluding function-local static). Reads and writes are not distinguished (ADR-044) |
| STATE_MUTATION_COUNT | State mutation count | E | count | function | compile_commands | P2 | Number of assignment operators (= and compound assignment) and prefix and postfix ++ and --. Declarations with initializers are not counted (ADR-044) |
| RETURN_COUNT | Return count | S | count | function | なし | P1 | Number of return statements in the function |
| EXIT_POINT_COUNT | Exit point count | E | count | function | compile_commands | P2 | Sum of the number of ReturnStmt in the AST after macro expansion, the number of calls to functions that do not return (the function type of the declaration or of the callee expression is noreturn; those inside unevaluated expressions such as sizeof are excluded), and 1 if some path falls through to the end of the body and returns (determined with the CFG of Clang 18). break, continue and goto are not counted. Unreachable returns and non-returning calls are counted too. Per profile, E only (ADR-061) |
| CONTINUATION_COUNT | Continuation count | S/E | count | function | 任意: compile_commands | P2 | Number of return, break, continue and goto (computed goto too) statements in the function body. S uses the tokens before macro expansion, E the AST after macro expansion for each profile (macro-origin ones included) (ADR-043) |
| POINTER_DEREFERENCE_COUNT | Pointer dereference count | E | count | function | compile_commands | P2 | Number of unary * (except on pointers to functions), ->, and subscripts of values of pointer type. Subscripts of array type and calls through function pointers are not counted (ADR-044) |
| FAN_OUT | Fan-out | I | count | function | compile_commands | P2 | Number of distinct callee nodes (analyzed functions, name-only external nodes, names with two or more definitions of external linkage) to which the function has a direct edge in the profile's call graph. Indirect calls through function pointers are not included (ADR-046) |
| FAN_IN | Fan-in | I | count | function | compile_commands | P2 | Number of direct calls to this function (number of call sites) from all functions analyzed in the profile (ADR-046) |
| HALSTEAD_VOLUME | Halstead volume | S | score | function | なし | P2 | The tokens as written (excluding directives and comments) in the function's range (from the start of the head to the `}` of the body), split into operators and operands, by the standard volume formula. Each arm of a conditional group is counted once, and macro calls are read as written. Operators are distinguished by spelling (`(` only for a call, `[` is `[]`, `?` is `?:`; `,`, `;`, `{`, `}` and `...` are not counted), literals by type and normalized value. Availability as for S_COMPLEXITY; not_applicable if n=0 (ADR-052) |
| MAINTAINABILITY_INDEX | Maintainability index | C | 0-100 | function | なし | P2 | The formula `MAINTAINABILITY_INDEX_V1` (Volume is the HALSTEAD_VOLUME of the same function, BC its S_COMPLEXITY, SLOC the number of SLOC lines in the function's range), computed per function without clamping to 0-100. Same availability as an unavailable input; not_applicable if Volume<=0 or SLOC<=0. Aggregated as a function distribution (ADR-052) |

## 6. プリプロセッサ・マクロ

| ID | 指標 | スコープ | 単位 | entity | 入力 | フェーズ | 定義 |
|---|---|---|---|---|---|---|---|
| P_COMPLEXITY | Preprocessor complexity | P | points | file/function | なし | P1 | Computed with `LCM-PC-v1` from conditional directives and logical operators |
| PP_BRANCH_COUNT | Preprocessor branch count | P | count | file/function | なし | P1 | Number of if/ifdef/ifndef |
| PP_ELIF_COUNT | elif count | P | count | file/function | なし | P1 | Number of #elif, #elifdef and #elifndef directives (ADR-034) |
| PP_DEPENDENCY_COUNT | Condition-dependency macro count | P | count | file | なし | P1 | Number of distinct identifiers appearing in the expressions of #if/#elif and target names of #ifdef/#ifndef/#elifdef/#elifndef in the file. Excludes defined and the built-in operator names that begin with __has_ (the macros the conditions depend on) |
| PP_DEPTH | Preprocessor nesting depth | P | depth | file/function | なし | P1 | Maximum number of nested conditional groups. The value of a function counts only groups that begin within the function's range |
| PP_ACTIVE_BRANCH_COUNT | Active branch count | E | count | file/function | compile_commands | P1 | Number of distinct conditional arms (ranges started by #if/#ifdef/#ifndef/#elif/#elifdef/#elifndef/#else) selected in any translation unit of the profile (ADR-027) |
| PP_VARIANT_COUNT | Preprocessor variant count | E | count | file | compile_commands | P2 | For each translation unit of the profile that read the file, form the set of arms selected in the file's conditional groups (the per-unit set before PP_ACTIVE_BRANCH_COUNT takes the union; the union over repeated reads within one unit), and count the distinct sets. 1 for a file without conditional groups and for a file read by only one translation unit. A header with a value of 2 or more is compiled differently by different translation units within the same profile. Availability as for PP_ACTIVE_BRANCH_COUNT (ADR-063) |
| PP_UNDEFINED_MACRO_COUNT | Undefined reference count | M | count | file | compile_commands | P1 | Number of distinct names of identifiers that appear in #if/#elif expressions evaluated in the profile and were not defined as macros at the time of evaluation. Excludes the operands of defined and the built-in operators that begin with __has_ (ADR-027) |
| PP_DIRECTIVE_DENSITY | Directive density | P | ratio | file | なし | P1 | Number of directives / SLOC |
| M_REFERENCE_COUNT | Macro reference count | M | count | macro | compile_commands | P1 | Among the calls for which Clang expanded this definition in the profile, the number of distinct positions where the name token is written in an analyzed file (ADR-026) |
| M_DEFINITION_COUNT | Macro definition count | M | count | file | なし | P1 | Number of #define directives in the file. Counts all conditional arms, and each redefinition of the same name separately. #undef is not counted |
| M_REDEFINITION_COUNT | Redefinition count | M | count | file | compile_commands | P2 | Number of #define directives in the file for which, when processed by some translation unit of the profile, another definition of the same name was in effect and the replacement lists were not identical (what -Wmacro-redefined reports) |
| M_PARAMETER_COUNT | Macro parameter count | M | count | macro | なし | P1 | Number of formal parameters of a function-like macro. ... and name... count as one. Object-like macros are not_applicable (ADR-026) |
| M_EXPANSION_TOKENS | Expansion token count | M | count | macro | compile_commands | P1 | Sum, over the source calls of the definition, of the number of tokens each call finally produced (ADR-029) |
| M_EXPANSION_DEPTH | Expansion nesting depth | M | depth | macro | compile_commands | P1 | Maximum expansion nesting of the source calls of the definition. The expansion of the definition is 1 (ADR-029) |
| M_CONTROL_CONTRIBUTION | Control contribution | M | count | macro | compile_commands | P1 | Among the E points of the profile's functions, the number of points whose origin is macro_replacement and whose spelling location is inside the definition's replacement list (ADR-029) |
| M_EXPRESSION_CONTRIBUTION | Expression contribution | M | count | macro | compile_commands | P1 | Among the operator expressions in the function bodies of the profile, the number whose operator token has its spelling location inside the definition's replacement list (ADR-030) |
| M_STATEMENT_CONTRIBUTION | Statement contribution | M | count | macro | compile_commands | P1 | Among the statements counted in the E STATEMENT_COUNT of the profile's functions, the number whose first token has its spelling location inside the definition's replacement list (ADR-030) |
| M_CONTINUATION_CONTRIBUTION | Continuation contribution | M | count | macro | compile_commands | P2 | Among the statements counted in the E CONTINUATION_COUNT of the profile's functions, the number whose keyword has its spelling location inside the definition's replacement list (ADR-043) |
| M_SOURCE_EXPANSION_RATIO | Expansion ratio | M | ratio | macro | compile_commands | P1 | M_EXPANSION_TOKENS / sum of the number of written tokens of the same source calls. null if there is no source call (ADR-029) |
| M_UNRESOLVED_EXPANSION_COUNT | Unresolved expansion count | M/E | count | file/macro | compile_commands | P1 | Number of macro expansions for which the correspondence between the source positions of the expansion origin and the expansion destination cannot be determined |
| MACRO_TRACE_COVERAGE | Macro origin trace coverage | M/E | ratio | function/macro | compile_commands | P1 | resolved_macro_origin_points / (resolved + unresolved_macro_origin_points). null if the denominator is 0 (ADR-002) |
| M_UNUSED_COUNT | Unused macro count | M | count | file | compile_commands | P2 | Number of macro definitions in the file that have zero references in the profile, are not tested by any of defined, #ifdef, #ifndef, #elifdef or #elifndef, and are not include guards |
| M_SIDE_EFFECT_COUNT | Suspected side effect count | M | count | macro | compile_commands | P2 | Number of source calls in which the argument of a parameter that is expanded two or more times has the form of an assignment, compound assignment, ++, -- or a call |
| M_MULTIPLE_EVALUATION_COUNT | Multiple evaluation count | M | count | macro | なし | P2 | Number of parameters of a function-like macro that appear two or more times in the replacement list in positions that are not operands of # or ## |
| PP_CONDITIONAL_RATIO | Conditional line ratio | P | ratio | file | なし | P2 | Number of SLOC lines that are inside an arm of a conditional group / SLOC. Inside an arm means after the last physical line of the directive that starts the arm and before the first physical line of the next directive of the same group. Directive lines of nested groups are also lines of the outer arm. Include guards are not regarded as arms; #if 0 arms are counted. not_applicable if SLOC is 0 (ADR-047) |

P_COMPLEXITY、PP_BRANCH_COUNT、PP_ELIF_COUNT、PP_DEPTHはファイルと関数の両方で出す。関数の値は、関数の物理範囲（開始宣言トークンから対応する終端`}`まで、ADR-004）の中にある条件ディレクティブだけで計算する。PP_DEPTHは範囲内で開始した`#if`グループの最大入れ子数とし、範囲の外で開いたグループ（関数定義全体を囲む`#if`等）は数えない。範囲内に条件ディレクティブがなければP_COMPLEXITYは1、ほかは0。

## 7. 依存・結合

| ID | 指標 | スコープ | 単位 | entity | 入力 | フェーズ | 定義 |
|---|---|---|---|---|---|---|---|
| INCLUDE_COUNT | Direct include count | I | count | file | compile_commands | P2 | Number of distinct positions of #include and #include_next directives written in the file that were processed in the profile |
| RECURSIVE_INCLUDE_COUNT | Recursively reached header count | I | count | file | compile_commands | P2 | Number of distinct nodes other than the file itself reached from the file by following edges of the profile's include graph (only the includes of analyzed files are followed) |
| INCLUDE_FAN_OUT | Include fan-out | I | count | file | compile_commands | P2 | Number of distinct nodes to which the file has a direct edge in the profile's include graph (files outside the root are external nodes, one per written name) |
| INCLUDE_FAN_IN | Include fan-in | I | count | file | compile_commands | P2 | Number of distinct analyzed files that have a direct edge to the file in the profile's include graph |
| EXTERNAL_SYMBOL_COUNT | External symbol count | I | count | file | compile_commands | P2 | Per profile, the number of distinct names, among the file-scope functions and variables referred to by name (call, address, data) by the code written in the file (function bodies and initializers of file-scope variables), that have external linkage and whose referenced definition is not in this file (including external nodes, ambiguous ones and definitions in other analyzed files) (ADR-055) |
| HEADER_COUPLING | Header coupling count | I | count | file | compile_commands | P2 | Per profile, the number of translation units of the profile that read this file during preprocessing (excluding translation units whose main file is this file). 0 for a file used only as a main file (ADR-060) |
| DATA_COUPLING | Data coupling count | I | count | file | compile_commands | P2 | Per profile, the number of distinct analyzed files other than this one that hold the definitions referred to by the data references (variable reads, writes and address-taking) of the code written in the file (ambiguous ones are not counted) (ADR-055) |
| CONTROL_COUPLING | Control coupling count | I | count | file | compile_commands | P2 | Per profile, the number of distinct analyzed files other than this one that hold the definitions referred to by the address references (use of a function other than by a direct call) of the code written in the file (ambiguous ones are not counted) (ADR-055) |
| VARIABLE_FUNCTION_COUNT | Functions referring to the variable | I | count | variable | compile_commands | P2 | Per profile, the number of distinct functions that refer to the file-scope variable by name (variable initializers are not counted) (ADR-085) |
| VARIABLE_FILE_COUNT | Files referring to the variable | I | count | variable | compile_commands | P2 | Per profile, the number of distinct files in which references to the file-scope variable are written (including variable initializers) (ADR-085) |
| VARIABLE_WRITER_FILE_COUNT | Files writing the variable | I | count | variable | compile_commands | P2 | Per profile, the number of distinct files in which write or read_write references to the file-scope variable are written (writes through an address are not included) (ADR-085) |
| MACRO_COUPLING | Macro coupling count | I | count | file | compile_commands | P2 | Per profile, among the macros expanded at positions written in this file (the position of the name token of the call; including inside #if/#elif expressions), the number of distinct definition files for those whose definition is in another analyzed file (-D, built-in and macros outside --root are not counted) (ADR-060) |
| CIRCULAR_INCLUDE_COUNT | Circular include count | I | count | file | compile_commands | P2 | 1 if, in the profile's include graph, the file belongs to a strongly connected component of two or more analyzed files or has an edge to itself, otherwise 0 |
| CIRCULAR_DEPENDENCY_COUNT | Module cycle count | I | count | なし | compile_commands, modules | P2 | In the per-profile dependency graph of modules (edges where a file of a module refers to a file of another module by `#include`, function call, function address reference or variable data reference), the number of other modules in the same strongly connected component as the module (0 if there is no cycle). The value is attached to module groups, not to files, and only `lcm report --group-by module` emits it (ADR-057) |
| PUBLIC_API_COUNT | Public API count | I | count | file | compile_commands | P2 | Among the definitions written in the file, the number of function definitions that Clang gives external linkage in the profile (the functions counted by the E of FUNCTION_COUNT) and of file-scope variable definitions. Declarations with only extern are not counted. A tentative definition counts as one definition of its translation unit. Linkage hidden by macros (#define PRIVATE static) is seen by the judgment after expansion. Definitions in headers are merged into one across translation units as in ADR-024 (ADR-051) |
| STATIC_FUNCTION_RATIO | Static function ratio | I | ratio | file | compile_commands | P2 | Among the function definitions of the file, the number that Clang gives internal linkage in the profile (static, including static inline) / the number of function definitions (the same set counted by the E of FUNCTION_COUNT). not_applicable if there are no function definitions (ADR-051) |

### 7.1 データ構造

struct/union定義を型entity（`entity_kind=record`）として計測する（FR-039、ADR-008）。
Sは全条件アームのmember、Eはprofileで有効なmemberを数える。

| ID | 指標 | スコープ | 単位 | entity | 入力 | フェーズ | 定義 |
|---|---|---|---|---|---|---|---|
| RECORD_TYPE_COUNT | Record type definition count | S/E | count | file | 任意: compile_commands | P2 | Number of struct/union definitions with a body written in the file. Counts the definitions of all conditional arms, including anonymous, nested and in-function-body definitions. typedef aliases are not counted. unknown when which braces of a definition body match depends on the arm (ADR-054). E is the number of definitions of that file that Clang read as definitions in the profile (ADR-059) |
| TYPE_MEMBER_COUNT | Member count | S/E | count | record | 任意: compile_commands | P2 | Number of direct member declarators of the record (`int a, b;` is 2). Those written in all conditional arms are counted once each. An anonymous nested struct/union without a declarator is 1 member, and its contents belong to the nested record. Unnamed bit-fields are not counted (ADR-054). E is the number of FieldDecl of the definition Clang read in the profile (an anonymous nested one is 1; unnamed bit-fields are not counted; ADR-059) |
| TYPE_NESTING_DEPTH | By-value nesting depth | E | depth | record | compile_commands | P2 | 1 + the maximum depth of by-value record members (including arrays). 1 if there is no record member. Pointers are not followed. A member's type defined outside the analyzed files is also taken from Clang's definition (ADR-059) |
| TYPE_POINTER_INDIRECTION_MAX | Maximum pointer indirection | S/E | depth | record | 任意: compile_commands | P2 | Maximum number of `*` written in a member declarator. `*` inside the parameter list of a function pointer and pointers hidden behind a typedef name are not counted. 0 if there is no member (ADR-054). E is the maximum number of pointer levels found when the member's canonical type (following typedefs) is traversed from the outside through pointers and arrays (arrays are transparent; stops at function types. `int **(*q)[2]` is 3; ADR-059) |
| TYPE_ARRAY_DIMENSION_MAX | Maximum array dimension | S/E | depth | record | 任意: compile_commands | P2 | Maximum number of `[ … ]` written in a member declarator (`[]` also counts as 1). Those inside parameter lists are not counted. 0 if there is no member (ADR-054). E is the maximum number of array levels continuing from the outside of the member's canonical type (stops at pointers. `int a[2][3]` is 2, `int (*p)[3]` is 0; ADR-059) |
| TYPE_FAN_OUT | Type fan-out | I | count | record | compile_commands | P2 | Per profile, the number of distinct record entities that are the definitions reached by following the canonical type of the record's members (FieldDecl, including anonymous nested ones) from the outside through arrays and pointers (stopping at function types), including itself. For a record in a header, the union of the member targets of each translation unit that read it (a translation unit that cannot see a definition does not negate the edge). Types outside the root or whose definition is not seen are not counted (ADR-062) |
| TYPE_FAN_IN | Type fan-in | I | count | record | compile_commands | P2 | Per profile, the number of distinct records other than this record that have an edge to this record in the type dependency graph (ADR-062) |
| TYPE_CYCLE_COUNT | Type dependency cycle count | I | count | file | compile_commands | P2 | Per profile, the sum of the number of strongly connected components of two or more records in the type dependency graph that contain records of this file, and the number of records of this file that have an edge to themselves and form no strongly connected component with another record (ADR-062) |

## 8. 組み込み固有

| ID | 指標 | スコープ | 単位 | entity | 入力 | フェーズ | 定義 |
|---|---|---|---|---|---|---|---|
| ISR_COUNT | Interrupt handler count | E | count | file | compile_commands; 任意: isr_names | P3 | Among the functions with a definition in the file in the profile, the number judged to be ISRs. An ISR is a function that Clang accepted, for the target of the profile, as having an interrupt handler attribute (interrupt of ARM, RISC-V, x86, MSP430 and AVR, signal of AVR, interrupt of M68k), or whose Clang name matches one of isr_names of [embedded] in lcm.toml (patterns in which only * is special). The judgment does not depend on E values (functions whose E is unavailable or unresolved are judged too). If there is a function whose judgment is unknown, a function in a header whose judgment differs between translation units, or a function that may or may not be compiled (unmatched_function), it is unknown for that reason. When the profile neither analyzes nor reads the file, or E is not produced because of an error, the same as the E of FUNCTION_COUNT. Per profile, E only (ADR-068) |
| ISR_COMPLEXITY | ISR complexity | E | points | function | compile_commands; 任意: isr_names | P3 | For a function judged to be an ISR (judged as in ISR_COUNT), the value and availability of its E_COMPLEXITY in the profile (an ISR keeps the grounds even when E is unavailable). not_applicable if it is not an ISR. A function for which Clang warned that an attribute written on its declaration (up to the body, for a definition) is unknown or ignored for the target (-Wunknown-attributes, -Wignored-attributes) is unknown/unsupported_language_extension; a header function whose judgment differs between the translation units that read it is unknown/translation_unit_dependent; one translation unit reading the same definition several times with a judgment that differs by read is unknown/inclusion_dependent (ADR-083). The grounds of the judgment (attribute or name, and details) are kept in the snapshot. Per profile, E only (ADR-068) |
| VOLATILE_ACCESS_COUNT | Volatile access count | E | count | function | compile_commands | P3 | Among the accesses of the evaluated expressions of the function body (the same tree as STATE_MUTATION_COUNT; excluding the inside of unevaluated expressions, including statement expressions and macro-origin code), the number whose accessed object has a volatile-qualified type. An access is a read of a value (conversion from lvalue to value), a write to the left side of a simple assignment, and the read-and-write of the left side of a compound assignment and of the operand of ++ and -- (one access per operator). Includes members of volatile structs. The list of accesses (position, kind, macro) is kept in the snapshot. Per profile, E only (ADR-065) |
| REGISTER_ACCESS_COUNT | Register operation count | E | count | function | compile_commands; 任意: register_types, register_variables | P3 | Among the accesses of the evaluated expressions of the function body (as in VOLATILE_ACCESS_COUNT), the number whose object is a register (whether or not volatile). From the object, following the left side of member references, the pointer or array side of subscripts, the operand of unary *, and the pointer side of +/- whose type is a pointer, with parentheses and casts removed, if what is reached is an integer constant expression, it is a fixed address (((T *) BASE)->member, *(volatile uint32_t *)0x40021000, ((volatile uint32_t *)0x4000)[i], *((volatile uint32_t *)0x4000 + 1); address 0 included). Also registers are objects passed through on the way whose type name matches register_types of [embedded] in lcm.toml (patterns as for isr_names; a typedef name in a chain of typedefs, or a struct or union tag name; on the left of ->, the pointed-to type), and objects that end at a variable whose name matches register_variables (there are no default registrations. GPIO_TypeDef *gpio = GPIOA; gpio->ODR = 1;, extern volatile uint32_t PORTA;). Without registrations, accesses through pointer variables and members, and variables placed by linker- or compiler-specific placement, are not counted. The list records which rule (address, type, variable) and pattern matched. Per profile, E only (ADR-065, ADR-071) |
| BIT_FIELD_COUNT | Bit-field count | E | count | record | compile_commands | P3 | Number of bit-field FieldDecl in the struct/union definitions Clang read in the profile. Unnamed bit-fields (unsigned : 3; and : 0) are counted too. Bit-fields inside anonymous nested ones belong to the nested record. Per profile, E only (ADR-064) |
| BITWISE_EXPRESSION_COUNT | Bitwise expression count | E | count | function | compile_commands | P3 | Number, in the function body, of binary operators bitwise AND, bitwise OR, bitwise XOR and left and right shift, their compound assignments, and unary bitwise NOT (~) (the same tree as STATE_MUTATION_COUNT; excluding the inside of unevaluated expressions; macro-origin ones counted). Logical operators (logical AND, logical OR, logical NOT) and the address-of & are not counted. Per profile, E only (ADR-064) |
| FIXED_WIDTH_TYPE_RATIO | Fixed-width type ratio | E | ratio | file | compile_commands | P3 | Among the integer-type declarations written in the file (variables, function parameters, struct/union members; arrays by element type; excluding _Bool, enum and pointers, including char), the share whose written type has one of the eight names int8_t to uint64_t in its typedef chain. not_applicable if there are no integer-type declarations. Per profile, E only (ADR-064) |
| HEAP_API_COUNT | Heap API use count | I | count | function | compile_commands; 任意: heap_apis | P3 | Among the calls of the function (edges of ADR-046; looked at by callee name; for macros the name after expansion; calls through function pointers are not counted), the number (of call sites) whose callee is the standard malloc, calloc, realloc, free or aligned_alloc, or a name in heap_apis of [embedded] in lcm.toml. Counted even if the project defines a function of the same name. Availability as for FAN_OUT (ADR-067) |
| RECURSIVE_CALL_COUNT | Recursive call count | I | count | function | compile_commands | P3 | Number of direct calls (number of call sites) from this function to functions (including itself) in the same strongly connected component of the profile's call graph. Includes direct and indirect recursion; 0 for a function not in a component. Calls through function pointers are not counted (ADR-066) |
| BLOCKING_CALL_COUNT | Blocking call count | I | count | function | compile_commands, blocking_apis | P3 | Among the calls of the function (edges of ADR-046; looked at by callee name; for macros the name after expansion; calls through function pointers are not counted), the number (of call sites) whose callee is a name in blocking_apis of [embedded] in lcm.toml. There is no default list, and availability is as for FAN_OUT; without blocking_apis, a function that would have a number is not_available/missing_api_list, and an empty array gives 0 (ADR-067) |
| CALL_CHAIN_DEPTH | Call chain depth | I | depth | function | compile_commands | P4 | Number of edges of the longest path among those that follow the profile's call graph from this function (edges of ADR-046; function edges lead to analyzed functions, external targets are leaves). A function without calls is 0, a function that only calls library functions is 1. If any reached function (including itself) has an ambiguous edge it is unknown/ambiguous_call_target; if it enters a recursive strongly connected component (as in RECURSIVE_CALL_COUNT) unknown/recursive_call_path; if it calls through a function pointer unknown/indirect_call_path (in this order). If E_COMPLEXITY is unavailable, its availability and reason; if the profile has an incomplete translation unit, unknown/incomplete_call_graph comes first (ADR-075) |
| REALTIME_PATH_DEPTH | Realtime path depth | EMB | depth | function | compile_commands; 任意: isr_names | P4 | For a function judged to be an ISR (judged as in ISR_COUNT), the value and availability of its CALL_CHAIN_DEPTH in the profile (the length of the path reached from the ISR, held as a value of the ISR function). not_applicable if it is not an ISR; if the judgment cannot be made, the same reason as ISR_COMPLEXITY (ADR-075) |

## 9. コンパイラ・リンカ・実行証跡

| ID | 指標 | スコープ | 単位 | entity | 入力 | フェーズ | 追加証跡 |
|---|---|---|---|---|---|---|---|
| STACK_ALLOCATION_ESTIMATE | Estimated stack allocation | EXT | bytes | function | compile_commands, stack_usage | P4 | Estimate of the size of the function's own stack frame (callees not included). Read from the rows of the profile in the `.su` files that the compiler's `-fstack-usage` writes (`stack_usage` of `[[profiles]]`, `--stack-usage`). `static` and `dynamic,bounded` give that number (an estimate), `dynamic` (no bound) is unknown/unbounded_dynamic_stack. not_available/missing_evidence if the profile has no `stack_usage` or has one but no row for the function. For a profile where the function's E_COMPLEXITY is not available, the same availability and reason as E_COMPLEXITY. For a header function, the value if all the rows of several `.su` files of the same profile agree, otherwise unknown/translation_unit_dependent (unknown/inclusion_dependent if they differ within one `.su`; ADR-083). The value refers to the evidence inputs (`evidence_inputs`) (ADR-074) |
| STACK_PATH_ESTIMATE | Estimated path stack usage | EXT | bytes | function | compile_commands, stack_usage | P4 | Sum of the function's own stack frame (STACK_ALLOCATION_ESTIMATE) and the largest STACK_PATH_ESTIMATE among the callees of the function edges of the profile's call graph (as in CALL_CHAIN_DEPTH). A function without calls has its own frame. An estimate; `evidence_inputs` is the union of the evidence inputs of the values of the reached functions (including itself). If its own STACK_ALLOCATION_ESTIMATE is unavailable, that availability and reason. Next, by the same rules as CALL_CHAIN_DEPTH, unknown/incomplete_call_graph, ambiguous_call_target, recursive_call_path, indirect_call_path. Next, unknown/external_call_path if any reached function (including itself) has an external edge. Next, if the STACK_ALLOCATION_ESTIMATE of any reached function is unavailable, the first that applies in the order unknown/unbounded_dynamic_stack, not_available/missing_evidence, and unknown/incomplete_stack_evidence for other reasons. Overlap due to interrupt nesting is not included (ADR-078) |
| STACK_ALLOCATION_MEASURED | Measured stack usage | EXT | bytes | — | — | P4 | Runtime measurement |
| RECURSIVE_CALL_FEASIBLE | Recursion feasibility | EXT/I | boolean | — | — | P4 | Call graph |
| BINARY_SIZE | Binary size | EXT | bytes | artifact | compile_commands, artifacts | P4 | TEXT_SIZE + DATA_SIZE. The amount placed on the device out of the file's contents, not the size of the ELF file itself. A measured value (`measured`) that refers to the evidence inputs (ADR-079) |
| TEXT_SIZE | Text section size | EXT | bytes | artifact | compile_commands, artifacts | P4 | Sum of the sizes of the `SHF_ALLOC` sections of the linked ELF (`artifacts` of `[[profiles]]`, `--artifact`) that are not `SHT_NOBITS` and have `SHF_EXECINSTR` or lack `SHF_WRITE` (includes read-only data). Names are not used. A measured value (`measured`) that refers to the evidence inputs (ADR-079) |
| BSS_SIZE | BSS section size | EXT | bytes | artifact | compile_commands, artifacts | P4 | Sum of the sizes of the `SHF_ALLOC` sections of the linked ELF that are `SHT_NOBITS` (ADR-079) |
| DATA_SIZE | Data section size | EXT | bytes | artifact | compile_commands, artifacts | P4 | Sum of the sizes of the `SHF_ALLOC` sections of the linked ELF that are not `SHT_NOBITS`, have `SHF_WRITE` and lack `SHF_EXECINSTR` (ADR-079) |
| COVERAGE_LINES | Line coverage | EXT | ratio | file/function | compile_commands, coverage | P4 | Number of executed lines / number of measured lines. From an LCOV tracefile (`coverage` of `[[profiles]]`, `--coverage`), the lines with `DA` of the profile are the denominator and those with a count of 1 or more the numerator. A function covers the lines from its start to the end of its body, a file all lines. For a profile where E (E_COMPLEXITY for a function, FUNCTION_COUNT for a file) is not available, the same availability and reason; not_available/missing_evidence if `coverage` is not given or there is no `DA` in the range. A measured value (`measured`) that refers to the evidence inputs (ADR-077) |
| COVERAGE_BRANCHES | Branch coverage | EXT | ratio | file/function | compile_commands, coverage | P4 | Number of branches taken / number of branches. The branches of `BRDA` (line, block, position, branch) without `U` are the denominator and those with a count of 1 or more the numerator. Range and availability as for COVERAGE_LINES. If the range has `DA` but no branch, not_available/missing_evidence when the file has no `BRDA` at all, and not_applicable when it has some (ADR-077) |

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
