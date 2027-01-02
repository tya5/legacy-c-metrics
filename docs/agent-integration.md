# AIエージェント連携仕様

文書番号: LCM-AGT-001
状態: Draft
規範: [設計決定記録](decisions.md) ADR-007、[要件仕様書](requirements.md) FR-036〜FR-038

## 1. 目的

AIエージェントとCIが、MCP serverなしでshellから`lcm`を呼び出し、解析結果を決定的に利用できるようにする。
AIは結果の要約・説明・閾値提案に使うものであり、メトリクス算出には関与しない（基本設計書 §10）。

## 2. 出力契約

### 2.1 ストリーム

- stdout: 1コマンドにつき1つのJSON文書（封筒）だけを出力する。`--format csv`（§2.8）と`lcm gate --format sarif`（§2.7）・`lcm findings --format sarif`（§2.11）は、明示したときだけ封筒の代わりにCSVの表・SARIFのログを出す
- 大規模解析でも、確定したスナップショットを安定順で読み出して同じ単一JSON封筒を出力する。分割したJSON文書を連ねたり、進捗を混ぜたりしない（ADR-015）。
- stderr: 人間向けログ・進捗・警告。機械処理の対象にしない
- 全コマンドは非対話。プロンプト、ページャ、色付け、TTY判定による出力形式の切り替えをしない
- このstdout契約に人間向け表示の例外は設けない。FR-008の別形式のレポートとは区別する。
- エラー封筒の保証は、結果の出力開始前にエラーが確定しstdoutに書き込める場合に限る。書き込み・flushの障害を検出したら終了40とし、LCM自身は再試行や第二の封筒の追記をせず、自身の出力バッファに残ったバイトを破棄する。Rust標準stdoutの内側の行バッファは終了処理で保留バイトの書き込みを再試行し得る。障害時に届くバイト列はバッファリング方式によって異なり、JSONが完全に見えても終了40なら利用側は出力を破棄する。

### 2.2 封筒

```json
{
  "lcm_output_version": 1,
  "command": "analyze",
  "status": "partial",
  "result": {},
  "diagnostics": [
    {"severity": "warning", "code": "missing_header", "message": "...", "source_range": null}
  ],
  "error": null
}
```

- `status`は`complete`、`partial`、`error`のいずれか。必須
- `complete`と`partial`の判定は`--require-complete`と同じ一つの規則による（ADR-006）。`not_available`または`unknown`の値があるか、`analysis_status`がcompleteでないファイルがあるか、使えないデータベースのエントリがある構成（下の`source_path_invalid`、ADR-091）があれば`partial`。`not_applicable`と、次の理由の値は含めない（値は理由つきでそのまま出る）: profileのデータベースにエントリが無いファイルの`missing_build_profile`、利用者が与えていない入力の`missing_api_list`・`missing_evidence`、プログラムの作りで決まる`recursive_call_path`・`indirect_call_path`・`external_call_path`・`unbounded_dynamic_stack`。警告だけの診断は`complete`のまま`diagnostics`に残る
- `status=error`の場合、`result`はnull、`error`は`{"code": "...", "message": "...", "details": {}}`
- `lcm analyze`の`result.snapshot_id`は、`--db`で保存したスナップショットの整数ID（`lcm gate --snapshot`・`--base`、`lcm compare --base`・`--head`、`lcm report --snapshot`に渡す）。`--db`がなければnull（ADR-045）。`analyze`の封筒で`snapshot_id`というキーは`result`のこの1か所だけなので、`jq`のない環境でも`grep -oE '"snapshot_id": *[0-9]+'`で読める。
- `lcm_output_version`は封筒の版。`result`はコマンドごとのJSONスキーマ（`schemas/`）で定義する。`analyze`は封筒v1のまま`result.snapshot_schema_version`を出力する。現在の版は`schemas/snapshot.schema.json`が定め、スナップショットのスキーマを変えるたびに上げる。読み手は両方の版を確認する。旧版の出力モードは提供しない。
- 確定済み関数の`S_COMPLEXITY`を証明できない場合は、値を`unknown`（数値null）とし、物理位置を持つ警告を封筒に出す。対象ファイルと封筒は`partial`になるが、通常の終了コードは0であり、関数の範囲・`FUNCTION_LOC`、他ファイル、独立して確定した値は残る（ADR-006）。
- 各診断は`severity`、`code`、`message`、`path`（解析したファイル）、`build_profile_id`（構成付き解析の診断ならそのID、そうでなければnull）、`source_range`（解析したファイル内の位置、なければnull）、`location`（Clangが報告した位置`{path, line, column}`。ヘッダー内の位置も含む。`path`は`--root`配下ならルート相対のPOSIX形式、それ以外は絶対パス。位置がなければnull）を持つ。
- 値がavailableでないmetricは数値を出さず、`availability`と`unavailable_reason`で状態と理由を示す。スナップショットの`value`はnullとし、0に置き換えたり、nullだけで状態と理由を代用したりしない（基本設計 §6）。

### 2.3 終了コード

| コード | 意味 |
|---|---|
| 0 | 成功（`status`が`complete`または`partial`） |
| 10 | 入力・設定・使用法エラー（未知metric ID、未知オプション、スキーマ不一致を含む） |
| 20 | 解析エラー |
| 30 | 品質ゲート違反（`--require-complete`の未完了、`lcm gate`の失敗に数える違反、`lcm findings`の失敗に数えるfinding、`lcm layout --config`の失敗に数える型を含む） |
| 31 | `--cache-verify`で、キャッシュの結果が解析し直した結果と違う（`verification_mismatch`） |
| 32 | ベーススナップショット不一致 |
| 40 | 保存・出力エラー |

通常のpartialは終了コード0だが、`status=partial`と各値のavailabilityで必ず区別できる。`--require-complete`で必須範囲が未完了の場合は、部分スナップショットではなく`status=error`の封筒を返し、終了30とする。
エージェントは終了コードだけでなく`status`を確認する。

#### エラー封筒とエラーコード

プロセス開始後のすべての失敗（引数解析のエラーを含む）は、stdoutに`status=error`の封筒を1つだけ出し、
同じ`message`を1件の人間向けの行（`lcm: <message>`）としてstderrにも出す。終了コードは下表のとおり。
`command`は実行したサブコマンドで、サブコマンドが決まらない使用法エラーでは`null`。
`--help`と`--version`はエラーではなく、プレーンテキストで終了コード0。
`details`のキーは`error.code`ごとに固定し、該当する値がないキーは`null`とする。
stdoutへの書き込み自体が失敗した場合は終了40とし、第二の封筒は出さない（ADR-015）。
結果を書き出し始めた後に、保存したスナップショットの読み戻しで失敗した場合（`analyze`の読み戻し、`lcm report`の集計中・`lcm compare`の比較中・`lcm gate`の出力中のSQLite読み出しの失敗やスナップショット内部の不整合）も同じく、終了40、stderrに1行、第二の封筒なしとする。結果を読み終えてから書き出すと出力量に比例したメモリが要るため（ADR-015）。利用側は終了40の出力を破棄する。書き出し前に分かる失敗（スナップショットを開けない、未知のmetric、`snapshot_not_found`等）は従来どおりエラー封筒になる。

| `error.code` | 終了 | `details`のキー | 原因 |
|---|---|---|---|
| `usage_error` | 10 | なし | 未知のオプション・サブコマンド、必須引数の不足など、引数解析の失敗（`message`にclapの使用法を含む）と、clapの後で分かる使用法の誤り（解析する対象が何もない、`--system-include`・`--stack-usage`・`--sarif`・`--coverage`・`--artifact`や`--profile-stats`に対して構成がない、`--sarif`の値がNAME=STANDARD=DIRの形でない、など） |
| `conflicting_options` | 10 | なし | 併用できないオプション（`--source-list`と位置引数） |
| `invalid_root` | 10 | `path` | `--root`（または既定のカレントディレクトリ）を解決できない。カレントディレクトリが読めない場合`path`は`null` |
| `source_path_invalid` | 10 | `path`, `reason` | 位置引数で名指ししたファイルが使えない、またはデータベースに使えるエントリが一つも無い。`reason`は`missing`・`not_a_file`・`outside_root`・`not_utf8`・`io`。データベースから選んだファイルの一部だけが使えないときは、エラーにせず`diagnostics`に出す（下記、ADR-091） |
| `invalid_source_list` / `source_list_io` / `source_list_limit` / `duplicate_source_list_path` | 10 | `line`, `first_line` | §2.5。値は1始まりの行番号または`null` |
| `duplicate_source_path` | 10 | `position`, `first_position` | 位置引数で同じファイル（`--root`相対に正規化した後のパス）を2回指定した。値は1始まりの引数位置。一つのスナップショットは同じパスを2回持てない（ADR-017）ので、`--db`の有無に関わらず入力エラーとする |
| `compile_commands_io` | 10 | `path` | `--compile-commands`のファイルを読めない（存在しない、通常ファイルでない、UTF-8でない） |
| `invalid_compile_commands` | 10 | `path`, `entry`, `entries` | データベースの内容が不正。`entry`は不正なエントリの番号、同じファイルを指す2エントリでは`entries`が`[先, 後]`、特定できなければ`null` |
| `invalid_compile_commands_option` | 10 | `option` | `--compile-commands`の値の形が不正（PATHが空など） |
| `invalid_build_profile_name` | 10 | `name`, `option` | `--compile-commands`・`--system-include`・`--stack-usage`・`--sarif`・`--coverage`・`--artifact`のNAMEが`[A-Za-z0-9._-]+`でない、または親ディレクトリ名から決められない（`name`は`null`） |
| `duplicate_build_profile` | 10 | `name` | 同じNAMEが複数回指定された |
| `unknown_build_profile` | 10 | `name`, `option` | `--system-include NAME=DIR`・`--stack-usage NAME=DIR`・`--sarif NAME=STANDARD=DIR`・`--coverage NAME=DIR`・`--artifact NAME=FILE`のNAMEがどの`--compile-commands`の構成でもない |
| `invalid_system_include` | 10 | `path` | `--system-include`のDIRが存在するディレクトリでない |
| `invalid_stack_usage` | 10 | `path` | `--stack-usage`のDIRが存在するディレクトリでない（ADR-074） |
| `invalid_sarif` | 10 | `path` | `--sarif`のDIRが存在するディレクトリでない（ADR-076） |
| `invalid_coverage` | 10 | `path` | `--coverage`のDIRが存在するディレクトリでない（ADR-077） |
| `invalid_artifact` | 10 | `path` | `--artifact`のFILE（設定の`artifacts`も同じ）が存在するファイルでない、または一つの構成に同じファイルが二度ある（ADR-079） |
| `invalid_evidence` | 10 | `build_profile_id`, `path`, `line`, `column`, `at` | `stack_usage`のディレクトリの下の`*.su`が読めない、UTF-8でない、または`パス:行[:列]:関数名<TAB>バイト数<TAB>種類`の形でない行がある（ADR-074）。`sarif`のディレクトリの下の`*.sarif`が読めない、UTF-8でない、JSONでない、`version`が`2.1.0`でない、`runs`の`tool.driver.name`・`tool.driver.version`がない、failureの結果に規則（`ruleId`・`rule.id`・`rule.index`・`ruleIndex`）やメッセージ（`message.text`、または`message.id`と`messageStrings`・`globalMessageStrings`）がない（ADR-076）。`path`はそのファイル（またはディレクトリ）。`.su`では`line`が不正な行の番号（1始まり）、SARIFではJSONでないときの位置`line`・`column`（1始まり）か、不正な値の場所`at`（`runs[0].results[3]`のような、`runs`からのJSONの経路）。ほかは`null`。`coverage`のディレクトリの下の`*.info`が読めない、UTF-8でない、または形式にない行がある（ADR-077）。`line`はその行の番号（`end_of_record`がなければ、その区間の`SF`の行）。`artifacts`のファイルが読めない、リンク後のELF（`ET_EXEC`・`ET_DYN`）でない、セクションヘッダーがない・ファイルに収まらない（ADR-079。`line`はnull）。何も解析・保存せずに終わる |
| `invalid_config` | 10 | `path`, `key` | 設定ファイル`lcm.toml`が使えない（ADR-023、ADR-036、ADR-040）。未知のキー、型の違う値、不正なglob（空、絶対、`..`、`\`、`[` `]` `{` `}`を含む）、必須キーの欠落、同じ`name`の`[[profiles]]`、構文エラー、`[[profiles]]`の`sarif`・`--sarif`の規格の名前の誤り（英小文字・数字・`-`・`_`で、先頭は英小文字か数字、`lcm`・`clang`は不可。ADR-076）、`[[rules.exclusions]]`の規格が`lcm`・`clang`でも、その解析のどの構成の`sarif`の規格でもない、`lcm findings`の`rules.fail_on`の規格が`lcm`・`clang`でも、読むスナップショットのどの`sarif`の入力の規格でもない、`lcm gate`の規則・除外の誤り（§2.7。`lcm gate`で`[[gate.rules]]`が一つもない場合を含む）、`[persistent]`・`[[persistent.exceptions]]`の誤り（§2.14。`lcm layout --config`で`types`がない・空の場合を含む）。`key`は該当するキー（`analysis.exclude[0]`、`profiles[1].name`、`gate.rules[0].max`、`gate.exceptions[1]`のように指す）で、ファイル全体の問題（構文エラー、`--config`のファイルが読めない）ではnull |
| `no_source_files` | 10 | なし | FILEがなく、データベースにも解析対象のファイルがない。または`lcm.toml`の`exclude`で対象がすべて外れた |
| `analysis_failed` | 20 | なし | エンジンがファイルを解析できなかった |
| `incomplete_result` | 30 | `not_available`, `unknown`, `files`, `unusable_profiles` | `--require-complete`で、解析したもの全体に`not_available`または`unknown`の値がある。`not_available`と`unknown`は該当する値の件数、`files`は該当する値を持つファイルと、結果のないファイル（§2.5.9）（ルート相対）。`unusable_profiles`は使えないエントリ（ADR-091）か、結果のないファイルがある構成。スナップショットは保存も出力もしない（ADR-006） |
| `invalid_report_option` | 10 | `option`, `value` | `lcm report`の`--group-by`・`--stats`・`--metric`、`lcm compare`の`--metric`の値が不正（未知の集計単位・統計・metric ID、集計単位がない・複数ある。`--stats ratio`も不正）。`--group-by module`に`--config`がない、またはほかの集計単位に`--config`がある（`option`は`config`、`value`は指定したパスまたは`null`。ADR-040） |
| `unsupported_aggregation` | 10 | `option`, `value` | 扱わない要求（`--stats count_above_threshold`・`top_n`、未実装のmetric、まとめ方の決まっていないmetric（構成をまたぐ統計、distinct set、グラフから出す値、分子・分母を保存していない比率）を値を持つ単位より粗い単位で求めること。ADR-021、ADR-040、ADR-094） |
| `snapshot_not_found` | 10 | `snapshot` | `lcm report`・`lcm gate`・`lcm findings`・`lcm impact`・`lcm variables`で指定したスナップショットID（またはDBの最後のもの）、`lcm compare`の`--base`・`--head`、`lcm gate`・`lcm findings`・`lcm variables`の`--base`がDBにない。`snapshot`は指定したIDまたは`null` |
| `base_snapshot_mismatch` | 32 | `base_snapshot_id`, `head_snapshot_id`, `incompatibilities` | `lcm compare`、`lcm gate --base`、`lcm variables --base`、`lcm layout`で、二つのスナップショットのスキーマ版か、比べるmetric（`lcm gate`では規則のmetric、`lcm variables`では`VARIABLE_*`の3指標）の値の式の版が違う（FR-024。`--allow-incompatible`で実行できる）。`lcm layout`はスキーマ版だけを比べる。`lcm findings --base`では、スキーマ版か、両方にfindingのある規則の`edition`が違う（ADR-070）。`incompatibilities`の各要素は`kind`（`snapshot_schema_version`・`formula_version`・`rule_edition`）、`metric_id`（式の版のとき。それ以外は`null`）、`rule`（`rule_edition`のときだけ出す。`standard/rule_id`）、`base`、`head`（版。式の版が複数あれば昇順に`,`で連結） |
| `system_clock` | 10 | なし | `lcm gate`・`lcm layout --config`が判定に使うシステム時計が1970年より前（期限の判定に使う日付を決められない） |
| `verification_mismatch` | 31 | `stage`, `path`, `build_profile_id` | `--cache-verify`で、キャッシュが返すはずだった結果が、エンジンが解析し直した結果と違う（ADR-056）。`stage`は`source`・`effective`、`path`はルート相対のファイル、`build_profile_id`は`effective`のときの構成のID（`source`ではnull）。スナップショットは保存も出力もせず、そのエントリはエンジンの結果に置き換える |
| `unknown_entity` | 10 | `entity`, `value`（`lcm layout`では`names`） | `lcm impact`の`--variable`・`--function`に当たるものがスナップショットにない。`message`は探した名前、`FILE:`があればそのファイル、解析したファイルの数を示す。解析したファイルにないか、どの構成もコンパイルしていない（ADR-103）。`lcm layout`は、`--type`・`[persistent]`の名前の型がbaseにもheadにもないとき、その名前を全部`details.names`に指定の順に入れる。`message`は、タグか、定義の宣言に書かれた`typedef`の名前に当たるものがないと言い、別の宣言で付けた`typedef`（`typedef struct foo foo_t;`）はたどらないのでタグで指定する、と書く。baseかheadに名前が分からない定義（§2.14）があれば、その件数と、当たる型がその中にあるかもしれないこと、ヘッダーを足して解析し直すことも`message`に書く |
| `build_profile_required` | 10 | `snapshot` | 構成のないスナップショット（`--base`も含む）に`lcm impact`・`lcm variables`・`lcm layout`を使った。変数の使われ方、呼び出し、型の配置は構成の中の事実なので、`--compile-commands`を付けて解析し直す（ADR-103） |
| `ambiguous_entity` | 10 | `entity`, `value`, `candidates` | `lcm impact`の`--variable`・`--function`の名前が2つ以上のファイルにある。`lcm layout`では、`--type`の名前の定義が一つの構成に2つ以上ある。`candidates`は指定できる`FILE:NAME`の一覧 |
| `no_common_build_profile` | 10 | `base_build_profile_ids`, `head_build_profile_ids` | `lcm layout`の二つのスナップショットに、同じIDの構成が一つもない。`--compile-commands NAME=PATH`の`NAME`を揃えて解析し直す（ADR-107） |
| `engine_error` | 40 | なし | エンジンの子プロセスを起動できない、解析の準備ができる前に終わった、または入力によらない理由で終わった（§2.5.9）。`message`が、分かればファイルと、終わり方を示す |
| `cache_error` | 40 | なし | 翻訳単位のキャッシュ（ADR-056）を開けない、読み書きできない。`--no-cache`で使わずに解析できる |
| `storage_error` | 40 | `path` | `--db`のSQLiteへ保存・読み戻しできなかった、または`lcm report`・`lcm compare`・`lcm gate`で読めなかった（開けない、このツールと違うスキーマ版など。ADR-017、ADR-081）。`--db`を指定しない解析の一時データベースで起きた場合、`path`はnull |

### 2.4 結果の要約: `analyze --summary`（ADR-088）

`lcm analyze`は全entityの値を出力する。長い出力を途中で切るshellでは、`--summary`で件数だけを受け取る。

```sh
lcm analyze --db lcm.sqlite --compile-commands build/compile_commands.json --summary
```

- `--db`と一緒にだけ使える（なければ`usage_error`、終了10）。保存するスナップショット、終了コード、`status`、`--require-complete`の動作は、付けないときと同じ。
- `result`（`schemas/analyze-summary.schema.json`）:
  - `snapshot_id`、`profiles`、`cache`: 付けないときと同じ形。
  - `files`: 解析したファイルの数。
  - `values`: 可用性（`available`・`not_applicable`・`not_available`・`unknown`）ごとの、ファイル・関数・マクロ定義・record・成果物（ADR-079）の値の数。
  - `unavailable`: `not_available`と`unknown`の値の、（`build_profile_id`、`unavailable_reason`）ごとの`values`と`files`（成果物は解析したファイルに数えない）。構成ID（構成のない値はnullで先頭）、理由の順。
  - `diagnostics`: （`build_profile_id`、`severity`、`code`）ごとの`count`と、その最初の診断`first`（封筒の`diagnostics`の要素と同じ形で、スナップショットの順。残りは保存したスナップショットにある。ADR-106）。同じ順。
  - `missing_headers`: 診断`missing_header`のヘッダーの名前（`header`）ごとの、当たった翻訳単位（構成とファイルの組）の数`translation_units`。数の多い順、次に名前。件数は切らない（ADR-103）。
  - `incomplete`: `status`を`partial`にしたもの（`--require-complete`と同じ規則。§2.2）の、理由`reason`ごとの`values`と`files`。理由の順で、空なら`complete`。`unavailable`との違いは、§2.2で`partial`に数えない理由がないことと、値を持たないものがあること: 使えないデータベースのエントリと結果のないファイルは診断の`code`（`values`は0のことがある）、値に理由が出ないのに`analysis_status`がcompleteでないファイルは`analysis_status`（ADR-103）。
  - `incomplete_translation_units`: 解析が完全でない翻訳単位のある構成ごとの`build_profile_id`、その数`count`（`lcm impact`の`counts`の`incomplete_translation_units`と同じ数え方）、最初のものの`first`（解析した単位のうち入力順で最初のもののパス。使えないデータベースのエントリだけなら、保存した診断の順で最初のものの`path`）。構成ID順で、なければ空（ADR-115）。失敗した翻訳単位の数はこれで見る。`unavailable`の`files`は、その理由の値を持つファイルの数で、失敗した数ではない。
- 封筒の`diagnostics`は空（内容は保存したスナップショットにある）。
- 変わった値だけを見るのは`lcm compare`、指標を選ぶのは`lcm report --metric`・`lcm compare --metric`。

### 2.5 `analyze --source-list PATH`（source-only）

```sh
lcm analyze --root ./project --source-list ./lists/sources.txt
```

`--source-list` は1個の通常ファイルを指定し、位置引数とは併用できない。`--compile-commands`・`--system-include`・`--profile-stats`とは併用でき、一覧のファイルを位置引数と同じように解析する（データベースは構成だけを与え、解析するファイルは一覧が決める。データベースにエントリのない一覧のファイルは`missing_build_profile`、一覧にないデータベースのファイルは解析しない。ADR-045）。`[[profiles]]`は使わない。
オプションのパスは起動時のカレントディレクトリ基準。文書内は `--root`
（省略時は起動時のカレントディレクトリ）基準であり、文書の親ディレクトリ基準ではない。
文書はUTF-8で1行1ファイル名。LF/CRLF・終端改行なしを許し、先頭BOM・空文書・空行は拒否する。
名前は `/` 区切りで、`.` 成分を除く。空成分・`..`・絶対/ドライブ/UNC表記・制御文字
（`char::is_control`）・`<>:"\|?*`・末尾がドットまたは空白（`char::is_whitespace`）の成分は拒否する。
各成分の最初のドットより前から末尾空白を除いた名前が、ASCIIの大小を無視して
`CON`/`PRN`/`AUX`/`NUL`/`CONIN$`/`CONOUT$`、または `COM`/`LPT` に
`1`–`9`・`¹`・`²`・`³` を付けた予約名なら拒否する。`COM0`/`COM10` はこの字句規則では許容する。
非ASCIIは扱うがUnicode正規化・パス全体の大小文字変換は行わず、内部空白は残す。
引用、コメント、パターン展開、別文書の読込、標準入力の特別扱い、拡張子での選別はない。

明示された名前を順に解決し、実在する通常ファイルかつ解決後もroot内で、
表示相対名とエンジンへ渡すcanonical絶対パスがともにUTF-8であるものだけを受け付ける。
表示名がUTF-8でも、解決済みのrootが非UTF-8なら該当行の入力エラー（10）とする。
`.` 除去後の論理名、または解決後の
canonicalキーが重複すれば、両方の行番号を示して失敗する。内容やハードリンクの実IDでは
同一性を判定しない。ホスト間でファイル名の可搬性や全別名の同一性を保証するものではない。

入力文書は逐次読み取りし、総量64 MiB、1レコード16 KiB（改行込み）、100,000件、
保持するパス文字列のエンコード長合計128 MiB（論理名・canonicalパス・共有した表示名。
コンテナー等のオーバーヘッドを除く）が上限。超過を切り捨てず失敗する。文書を読み終え、
パスをすべて検証してから、文書順で1ファイルずつ既存のsource-only解析を行う。
安定したツリーを前提とし、ソースを事前に捕捉したり、複数ファイルの読み取りを原子的にしたりしない。

このモードが認識されてからの入力エラー（10）・致命的な解析エラー（20）は、
`result:null`・`diagnostics:[]` の単一エラー封筒を返す。入力エラーの `error.code` は
`invalid_source_list` / `source_list_io` / `source_list_limit` / `duplicate_source_list_path`、
`details.line` と `details.first_line` は該当する1始まりの行番号または `null`。
解析エラーは `analysis_failed`。
成功と `partial` は従来と同じ封筒v1・現行のsnapshot版で終了0。出力失敗は終了40で第二封筒は出さない。

上限は入力文書と入力計画に対するもので、**結果メモリは有界化していない**。
確定までファイル結果・診断を全件保持し、従来どおりJSON全体を組み立てる。
SQLiteへの保存、並列処理、逐次出力、品質ゲートはこの入口とは別の実装単位。

### 2.5.1 外部証跡: `analyze --stack-usage NAME=DIR`（ADR-074）

コンパイラの`-fstack-usage`が書く`.su`を、構成ごとに読み、関数の`STACK_ALLOCATION_ESTIMATE`（scope `EXT`、bytes）にする。`--stack-usage NAME=DIR`は繰り返せ、`--compile-commands`と併用でき（`--compile-commands`なしでは`[[profiles]]`の構成に付ける）、`lcm.toml`の`[[profiles]]`の`stack_usage`（ディレクトリの配列。設定ファイルからの相対パス）のうち、名前を挙げた構成の分を置き換える。DIRの下の`*.su`をすべて読み、読めない・形の違う行は`invalid_evidence`（§2.3）。

- 行のパスが絶対パスなら`--root`からの相対に直す。相対パスなら、その構成のコンパイルコマンドの`directory`のそれぞれからたどり、`--root`の下に実在するファイルにちょうど一つ当たればそれとする（コンパイルコマンドの`file`と同じ解決。複数に当たれば、どれでもない）。関数は、そのファイルで、その構成でのClangの名前が行の名前と同じもので、複数あれば頭の範囲（頭の開始から本体の`{`まで）に行が入るもの。当たらない行（解析していない・除外したファイル、システムヘッダー、対応する関数がない、など）は捨て、入力ごとの件数を`result.evidence_inputs[].unmatched`に出す。
- 値は、その関数のE_COMPLEXITYが利用できない構成ではE_COMPLEXITYと同じ可用性と理由。`stack_usage`がない構成、またはあってもその関数の行がなければ`not_available`/`missing_evidence`（ADR-006の必須範囲の外で、`--require-complete`の未完了に数えない）。行が`dynamic`なら`unknown`/`unbounded_dynamic_stack`（同じく必須範囲の外）、ヘッダーの関数で同じ構成の複数の行の値・種類が違えば`unknown`/`translation_unit_dependent`（一つの`.su`の中で違えば、一つの翻訳単位が同じ定義を複数回読んだ行なので`inclusion_dependent`）。ほかは`static`・`dynamic,bounded`のバイト数。
- 証跡の行から作った値（バイト数、`unbounded_dynamic_stack`、`translation_unit_dependent`）は`estimated: true`と、元の入力のIDの配列`evidence_inputs`を持つ。それ以外の値にこの2つのキーはない。
- 関数の`STACK_PATH_ESTIMATE`（scope `EXT`、bytes、ADR-078）は、自分のフレームと、呼び出し先の`STACK_PATH_ESTIMATE`の最大の和。利用できる値だけが`estimated: true`と`evidence_inputs`（たどり着く関数すべての入力の和集合）を持つ。たどり着く関数がライブラリ関数を呼べば`unknown`/`external_call_path`（必須範囲の外。ライブラリもソースごと解析し`.su`を渡せば値になる）、たどり着く関数のフレームが分からなければ`unbounded_dynamic_stack`、`missing_evidence`、`incomplete_stack_evidence`（これだけ未完了に数える）。
- `result.evidence_inputs`は取り込んだ入力の一覧で、各要素は`id`（0始まり。構成の順、パスの順）、`kind`（`stack_usage`）、`build_profile_id`、`path`（`--root`の中ならroot相対、外なら書かれたまま）、`sha256`（`sha256:<hex>`、ファイルのバイト列）、`tool`・`tool_version`（`.su`は書かないのでnull）、`unmatched`、`standard`・`run`・`other_kinds`（`stack_usage`ではnull。§2.5.2）。`id`は構成の順、その中で種類（`stack_usage`、`sarif`、`coverage`、`artifact`）、パス、`run`の順に0から振る。

### 2.5.2 外部ツールの検出: `analyze --sarif NAME=STANDARD=DIR`（ADR-076）

cppcheckやGCCなど外部ツールがビルドの構成ごとに書いたSARIF 2.1.0のログを読み、検出をfinding（ADR-069）として取り込む。`--sarif NAME=STANDARD=DIR`は繰り返せ、`--compile-commands`と併用できる（なしでは`[[profiles]]`の構成に付ける）。`lcm.toml`の`[[profiles]]`の`sarif`（規格の名前からディレクトリの配列への表。例`sarif = { cppcheck = ["out/cppcheck"] }`。設定ファイルからの相対パス）のうち、名前を挙げた構成の分を置き換える。DIRの下の`*.sarif`をすべて読む。`STANDARD`は利用者が付ける規格の名前で、取り込んだfindingの`rule.standard`になる（英小文字・数字・`-`・`_`、先頭は英小文字か数字、`lcm`・`clang`は不可。違えば`invalid_config`）。外部ツールは起動しない。

- 入力: `runs`の一つが入力一つ（`result.evidence_inputs`）で、`kind`は`sarif`、`standard`は規格の名前、`run`はファイルの中の位置（0から）、`tool`は`tool.driver.name`、`tool_version`は`tool.driver.version`（ない場合は`invalid_evidence`。findingの`rule.edition`になる）、`other_kinds`はfindingにしなかった結果（`kind`が`fail`でない、`level`が`none`）の数、`unmatched`はfindingにできなかった結果（位置・行がない、パスが決まらない、解析したファイルでない、行・列がファイルの範囲の外）の数。
- 結果の読み方: `kind`が`fail`（既定）で`level`が`none`でないものがfinding。`rule_id`は`ruleId`、なければ`rule.id`、なければ`rule.index`・`ruleIndex`が指す`tool.driver.rules`の`id`。`severity`は`level`（`error`・`warning`・`note`）、なければ規則の`defaultConfiguration.level`、なければ`warning`。`message`は`message.text`、なければ`message.id`を規則の`messageStrings`、`tool.driver.globalMessageStrings`の順に引いたもので、左から一度だけ読み、`{{`・`}}`は波括弧にし、`arguments`があれば（`text`でも）`{n}`をそれで置き換える（対応する引数がなければ`invalid_evidence`。`arguments`がなければ`{n}`はそのまま）。位置は`locations`の最初の`physicalLocation`で、パスは`artifactLocation`の`uri`（`index`なら`artifacts`のそれ）。`file:`のURIはそのパス、`uriBaseId`のある相対URIは`originalUriBaseIds`で絶対パスに直す（`%SRCROOT%`のように、ログが定義せず読む側が与える前提の基準は、基準がないものと同じ）。基準のない相対URIは、`.su`のパスと同じ規則（§2.5.1）。行は`region.startLine`、列は`region.startColumn`（なければ1）を、`run.columnKind`（既定は`utf16CodeUnits`、`unicodeCodePoints`もある）に従い、そのファイルの行の内容からバイト位置（ADR-004）に直す。`macro`はnull。含む関数は、その構成で、そのファイルの関数のうち、関数の開始から本体の終わりまでに位置が入るもの（入れ子ならいちばん内側）。なければ`entity_id`はnull。
- 除外: `[[rules.exclusions]]`（`rule`は`cppcheck:nullPointer`の形）を取り込んだfindingにも当てる。当たらず、結果の`suppressions`に`status`が`accepted`（ない場合の既定）のものがあれば、`suppression`は`reason`がその`justification`（なければnull）、`exclusion`がnull。
- 同じfinding: 同じ構成・規格で（パス、行、列、`rule_id`、`message`）が同じ結果は、一つの入力の中では件数のまま、複数の入力にあれば件数の最大（翻訳単位ごとのログが重ねて書くヘッダーの結果）。findingの`evidence_input`は、その結果のあった入力の`id`（複数なら最小）。`lcm`・`clang`のfindingではnull。
- 取り込みは`analysis_status`、`--require-complete`、`findings_availability`を変えない（`lcm`・`clang`の規則が調べたかを表す）。取り込んだ規格のfindingがないファイルを「調べて0件」とは言わない。取り込まない: `codeFlows`、`relatedLocations`、`fixes`、`partialFingerprints`、`baselineState`、`taxonomies`、2つめ以降の`locations`。

### 2.5.3 カバレッジ: `analyze --coverage NAME=DIR`（ADR-077）

gcov（`lcov`・`gcovr`）やLLVM（`llvm-cov export -format=lcov`）が書くLCOVのトレースファイルを構成ごとに読み、関数とファイルの`COVERAGE_LINES`・`COVERAGE_BRANCHES`（scope `EXT`、比率。`numerator`・`denominator`つき）にする。`--coverage NAME=DIR`と`[[profiles]]`の`coverage`の規則は`--stack-usage`・`stack_usage`（§2.5.1）と同じで、DIRの下の`*.info`をすべて読む。テストもこれらのツールも起動しない。

- 読むのは`SF`（`KF`も同じ。`SF:番号,パス`の番号は捨てる）から`end_of_record`までの`DA`（チェックサムと末尾の行は使わない）と`BRDA`（`-`は0回）。ほかの形式のキーは区間の内外を問わず中身を見ない。`#`で始まる行と空行は無視する。知らないキー、形の違う行、区間の外の`DA`・`BRDA`・`end_of_record`、区間の中の`SF`、閉じていない区間は`invalid_evidence`。
- パスは`.su`のパスと同じ規則（§2.5.1）。同じ構成の同じファイルの同じ行、同じ枝（行・ブロック・位置・枝）は、どれかの記録で1回以上なら実行されたと数える。`U`の印がどれかの記録にある枝は数えない。解析したファイルでない記録と、行がファイルの範囲の外の記録は、入力ごとの件数を`result.evidence_inputs[].unmatched`（`DA`と`BRDA`の行の数）に出す。
- `COVERAGE_LINES`の分母は`DA`のある行、`COVERAGE_BRANCHES`の分母は枝。関数は開始から本体の終わりまでの行、ファイルは全行。
- 可用性（最初に当たったもの）: 関数はE_COMPLEXITY、ファイルは`FUNCTION_COUNT`のEが利用できなければ同じ可用性と理由。`coverage`がないか範囲に`DA`がなければ`not_available`/`missing_evidence`（`--require-complete`の未完了に数えない）。`COVERAGE_BRANCHES`は、範囲に枝がなければ、そのファイルに`BRDA`が一つもないとき`not_available`/`missing_evidence`、あるとき`not_applicable`。
- 利用できる値は`measured: true`と`evidence_inputs`を持つ。`kind`は`coverage`、`tool`・`tool_version`・`standard`・`run`・`other_kinds`はnull。

### 2.5.4 配置の証跡: `clang_record_layout`と`enums`（ADR-080、ADR-107）

`--compile-commands`で解析すると、`result.files[].records[]`の各定義が、構成ごとの配置の配列`clang_record_layout`（構成の順）を持つ。Clangがその構成のターゲットについて計算したもので、指標ではない。**商用コンパイラやGCCの配置と一致するとは主張しない**。

- 要素は`build_profile_id`、`availability`、`unavailable_reason`、`size_bytes`、`alignment_bytes`、`byte_order`（ターゲットのバイトの順。`little`・`big`）、`typedef_names`、`members`。`packed`・`aligned`、`#pragma pack`、`-fpack-struct`などを反映する。利用不可なら`size_bytes`・`alignment_bytes`・`byte_order`・`typedef_names`・`members`はnull（0や推定値では埋めない）。
- `typedef_names`（ADR-112）は、そのrecordの定義を宣言指定子に含む`typedef`の宣言で付いた名前のうち、名前だけの宣言子のもの。マクロの展開のあとにClangが読んだ名前で、読む順、同じ名前は一度。ポインタ・配列・関数の宣言子の名前と、別の宣言で付けた名前（`typedef struct foo foo_t;`）は入らない。`} PG_PACKED x_t;`のように属性のマクロがあっても決まる（展開前に決められない`aliases`は、このときnull）。なければ空の配列。`typedef_names`も配置の一部として、読んだ翻訳単位が違えば（同じヘッダーに違う名前を付ける場合など）、`unknown`/`translation_unit_dependent`でnullになる。
- `members`は宣言の順で、各要素は`name`、`offset_bits`（そのrecordの先頭から）、`size_bits`（ビットフィールドは宣言した幅、ほかは型の大きさ、可変長の末尾配列は0）、`bit_field`、`type`。`TYPE_MEMBER_COUNT`が数えない名前のないビットフィールドも含み、それと匿名の入れ子の`name`はnull。匿名の入れ子の中のmemberは、入れ子のrecordの`members`にある。
- 可用性は同じrecord・構成の`TYPE_MEMBER_COUNT`（E）と同じ。加えて、読んだ翻訳単位によって配置か`type`だけが違えば（同じヘッダーを違う`#pragma pack`の下で読んだ場合など）`unknown`/`translation_unit_dependent`で、違いを`diagnostics`の警告に出す。`status`と`--require-complete`には数えない。
- `type`は、memberの型からtypedefと修飾子（`_Atomic`を含む）を除き、配列を要素まで外したもの。
  - `kind`: `signed_integer`・`unsigned_integer`・`boolean`・`floating`・`pointer`・`enum`・`struct`・`union`・`other`。`char`はターゲットの符号に従う。`_BitInt`・`_Complex`・ベクターなどは`other`。
  - `element_bits`: 要素の大きさ。`_Atomic`の型は`_Atomic`の付いた型の大きさ、ビットフィールドは宣言した型の大きさ（幅は`size_bits`）。
  - `dimensions`: 配列の長さを外側から並べた配列。配列でなければ空。長さのない配列はその段だけがnullで、`int t[][4]`は`[null, 4]`、`int a[0]`は`[0]`。
  - `spelling`: 要素の、Clangの正準型の綴り。`_Atomic(…)`は残る。名前のない定義には、場所を出さない。
  - `target`: `enum`・`struct`・`union`の定義のID（`records[].id`か`enums[].id`）。定義が解析したファイルの外、マクロの置換リストの中、`exclude`で除いたファイルにあればnull。`enum`のIDは、`enums`にないことがある（ヘッダー自身も翻訳単位で、その翻訳単位の解析が失敗した場合など）。

`result.files[].enums[]`は、そのファイルに書かれた`enum`の定義で、どれかの構成のClangが読んだもの。書かれた順で、これも指標ではない。

- `id`は（ルート相対パス、`enum`キーワードの[行,列]）の圧縮JSON配列。`name`はタグ、なければ定義と同じ宣言の最初のtypedefの名前、それもなければnull。
- `profiles`は構成の順で、要素は`build_profile_id`、`availability`、`unavailable_reason`、`size_bits`、`signed`（Clangが選んだ整数型の符号）、`constants`（宣言の順の`name`と`value`。`value`は10進の文字列）。利用不可なら後の3つはnull。可用性の規則は`clang_record_layout`と同じ。
- **`enums`にないことは、定義がないことの証明ではない。** どの構成でも条件コンパイルの選ばれない側にある定義と、解析に失敗した翻訳単位だけが読んだ定義は出ない。`enum`キーワードがマクロの置換リストに書かれた定義も出ない（定数だけをマクロで並べたものは出る）。

どちらにも共通:

- `analyze`のJSONと`--db`だけに出る。`compare`・`gate`・`report`・そのCSV・HTMLは扱わず、異なる構成の配置を比べたり集計したりしない。版の間の比較は`lcm layout`（§2.14）。

### 2.5.5 GCCのコンパイルコマンド: enumの大きさとClangを示すマクロ（ADR-084、ADR-111）

`compile_commands.json`の`arguments`がGCCのコマンドでも、解析するのはClang 18.1.8である。ARMのベアメタル用GCCはenumを値の入る最小の整数型にし（AAPCS）、Clangは同じターゲットでもintの大きさにするので、次をすべて満たすコマンドは`-fshort-enums`を付けて解析する。

- `argv[0]`のプログラム名が、ターゲットの接頭辞の付いたGCC（`arm-none-eabi-gcc`、`arm-none-eabi-gcc-13`、`arm-none-eabi-gcc.exe`など）。Clangのコマンドと、接頭辞のない`gcc`はそのまま。
- そのターゲットがARM（Thumbを含む）のEABIで、OSがない。`arm-linux-gnueabi`などはintの大きさのまま。
- コマンドに`-mabi=`がないか、最後の`-mabi=`が`aapcs`。

コマンドに`-fshort-enums`・`-fno-short-enums`があれば、それに従う。GCCは起動せず、切り替える設定項目はない。

**残る既知の違い。** Clangに指定する方法がないので、同じコマンドでもGCCと次が違う（`arm-none-eabi`の例）。型の一致を調べるコードはGCCが通しても`frontend_error`になることがあり、大きさや構造体の配置に使えば値が変わりうる。

| 型 | GCC | Clang |
|---|---|---|
| `int32_t`、`uint32_t`の元の型 | `long`、`unsigned long` | `int`、`unsigned int` |
| `int_fast8_t` | `int`（4バイト） | `signed char`（1バイト） |
| `int_fast16_t` | `int`（4バイト） | `short`（2バイト） |

**Clangであることを示すマクロ（ADR-111）。** `argv[0]`のプログラム名がGCC（`gcc`、`arm-none-eabi-gcc`、`gcc-13`、`gcc.exe`など。接頭辞はなくてもよい）のコマンドでは、Clang 18.1.8が定義する`__clang`で始まるマクロ（`__clang__`、`__clang_major__`、`__clang_minor__`、`__clang_patchlevel__`、`__clang_version__`、`__clang_literal_encoding__`、`__clang_wide_literal_encoding__`）を、コマンドの引数より前で取り消す。`#if defined(__clang__)`のような分岐では、製品がコンパイルするGCC用のアームを読む。そのアームにClangが読めないGCCだけの書き方（入れ子の関数など）があれば、その翻訳単位は`frontend_error`になる。コマンドに`-D__clang__`などがあれば、それに従う。Clangのコマンドはそのまま。

- **macOSの`gcc`。** Appleの開発ツールの`gcc`はClangの別名なので、プログラム名が接頭辞も版もない`gcc`で、ターゲット（コマンドの`-target`・`--target`、なければ`lcm`を実行しているホスト）がAppleのOSなら、Clangのコマンドとして読み、マクロを取り消さない。`gcc-14`のような版の付いた名前（HomebrewのGCCなど）と接頭辞の付いた名前はGCCとする。Macの`gcc`でビルドした`compile_commands.json`をほかのOSで解析するときは、コマンドに`--target`がないとGCCとして読む。
- **残る既知の違い。** `__has_feature`・`__has_extension`・`__has_builtin`などの答えはClangのままである（マクロではなくClangの組み込みの判定で、取り消せない）。これで分かれる`#if`は、GCCのコマンドでもClangの答えの側を読む。`__GNUC__`などGCCの定義済みマクロの値も、Clangが定義する値のまま。

### 2.5.6 一つの翻訳単位が複数回読む関数定義（ADR-083）

`#define`を変えて同じファイルを二度`#include`し、一つの本体から名前の違う関数を作る書き方では、本体の`{`と`}`の位置が同じ定義はすべて一つの関数になる。

- Eの値がどの読み込みでも同じなら、その値。違えば`unknown`/`inclusion_dependent`で、`diagnostics`の警告`inclusion_dependent`が、読み込みごとのClangの名前と違う値を示す（位置は最初の読み込みの定義）。`status`と`--require-complete`には`translation_unit_dependent`と同じく数える。ファイルの`FUNCTION_COUNT`などの、関数がそろわないと決まらない値も同じ理由になる。
- 複数の翻訳単位が読むヘッダーの関数で、どれかの翻訳単位が`inclusion_dependent`なら、関数の値も`inclusion_dependent`。
- Clangの名前が違えば`effective_name`はnullで、警告`inconsistent_effective_name`が構成と名前を示す。
- `translation_units`は翻訳単位を一度だけ持つ。`calls`・`FAN_IN`・`HEAP_API_COUNT`・`BLOCKING_CALL_COUNT`は読み込みごとの呼び出しの和で、呼び先としてはどの名前で呼ばれてもこの関数になる。

### 2.5.7 成果物のサイズ: `analyze --artifact NAME=FILE`（ADR-079）

リンク後のELF（`ET_EXEC`・`ET_DYN`。32/64ビット、両エンディアン）を構成ごとに読み、`TEXT_SIZE`・`DATA_SIZE`・`BSS_SIZE`・`BINARY_SIZE`（scope `EXT`、bytes）にする。`--artifact NAME=FILE`は繰り返せ、`lcm.toml`の`[[profiles]]`の`artifacts`（ファイルの配列。設定ファイルからの相対パス）のうち、名前を挙げた構成の分を置き換える。リンカマップ・オブジェクトファイル・ELF以外の形式は読まない。

- 読むのはELFヘッダー、セクションヘッダー、セクション名の表だけ。`SHF_ALLOC`のセクションを、種類とフラグから（名前は使わず）順に分ける: `SHT_NOBITS`は`bss`、`SHF_EXECINSTR`があるか`SHF_WRITE`がないものは`text`（読み取り専用データを含む）、ほかは`data`。
- `TEXT_SIZE`・`DATA_SIZE`・`BSS_SIZE`はその分類の大きさの和（該当がなければ0）、`BINARY_SIZE`は`TEXT_SIZE + DATA_SIZE`。ファイルの大きさやセクション間の詰め物は数えない。
- `result.artifacts`は構成ID・パスの順で、各要素は`build_profile_id`、`path`（`evidence_inputs`と同じ）、`evidence_input`（入力のID）、`sections`（ファイルの順に`name`・`size`・`class`。名前の表がないファイルの`name`は空文字列）、`values`。値の`entity_kind`は`artifact`、`entity_id`はパスで、`measured: true`と`evidence_inputs`を持つ。`evidence_inputs`の`kind`は`artifact`、`tool`・`tool_version`・`standard`・`run`・`other_kinds`はnull、`unmatched`は0。
- `artifacts`のない構成には成果物も値もない（`--require-complete`の未完了に数えない）。
- `compare`と`gate`はパスと構成で対応させる。`report`は成果物の値を扱わない（成果物の単位がなく、`unsupported_aggregation`）。

### 2.5.8 struct/unionの別名: `aliases`（ADR-082）

`result.files[].records[]`の各定義は、`name`（タグ、なければnull）とは別に、定義と同じ`typedef`の宣言で付けた名前の配列`aliases`を持つ。`typedef struct { int v; } a_t, *p_t;`は`name`がnull、`aliases`が`["a_t"]`。

- 宣言子のうち名前だけのものを、読む順で、同じ名前は一度。ポインタ・配列・関数の宣言子の名前は入らない。アームごとに名前が違えば、全アームの名前が入る。なければ空の配列。本体の中の入れ子の定義は、外側の宣言の別名を持たない。
- 展開前に決められなければnull: 宣言の`;`や宣言子を区切る`,`が、`}`の後で始まる条件アームの中にある、`typedef`があるかがアームで違う、一つの宣言子に裸の識別子が二つ以上ある（`} PACKED a_t;`）、など。識別子と括弧のグループ（`__attribute__((…))`）は読み飛ばす。
- 別の宣言で付けた名前（`typedef struct foo foo_t;`）は記録しない。
- 構成によらず一つで、`--compile-commands`がなくても出る。
- `lcm report --group-by record`の行の`group.record`にも出る。`lcm compare`・`lcm gate`は、タグがnullのrecordの名前として`aliases`の最初の名前を使う（§2.6、§2.7）。

### 2.5.9 `lcm`の誤り: `internal_error`（ADR-089、ADR-097）

エンジン（Clang）は`lcm`が起動する子プロセスで動く。一つの翻訳単位の解析で`lcm`自身の誤り（エンジンの内部エラー、契約に合わないエンジンの結果、エンジンの異常終了）が起きても、ほかのファイルの結果は出る。

- 失敗した翻訳単位の主ファイルと、その単位が読んだヘッダーのEは`not_available`/`internal_error`。範囲は`frontend_error`と同じで、S・P・Mの構成によらない値は出る。`status`と`--require-complete`にも同じく数える。
- `diagnostics`に、失敗した単位ごとに`severity`が`error`、`code`が`internal_error`の診断が一件出る。`path`が主ファイル、`build_profile_id`が構成、`message`が何が合わなかったか、異常終了なら終わり方（シグナルか終了コード）。入力の誤りではないので、`message`を添えて`https://github.com/tya5/legacy-c-metrics/issues`に報告する。
- 失敗した単位の結果はキャッシュに置かず、次の解析でまた解析する。
- `compile_commands.json`のエントリの`directory`が無いのは入力の誤りで、`internal_error`ではない。その単位だけが`frontend_error`になり、`message`がディレクトリを示す。
- エンジンの異常終了のように読める結果がなければ、その単位が読んだヘッダーは分からないので、§2.5.13の単位として扱う。主ファイルのS・Pは、ほかの構成の単位の結果から、なければ展開前だけの解析で別に求める。
- 展開前だけの解析でも異常終了したファイルは、`result.files`に入らない。`diagnostics`に、そのファイルを解析できなかった構成ごとに`internal_error`の診断が一件出る（対応する構成がなければ`build_profile_id`はnull）。`status`は`partial`・終了0、`--require-complete`では終了30で、`details.files`にそのファイルが入る。構成は、使えないエントリがあるとき（§2.5.11）と同じく完全でない。
- 次のときは解析全体を止める: 使えるファイルが一つも残らず、その理由に異常終了がある、翻訳単位が読み終えたヘッダーの展開前だけの解析が異常終了した（入力によらない失敗）、子プロセスを使えない（どれも`engine_error`、終了40）、単位の結果を集めた後の誤り（終了40）。

### 2.5.10 ファイルスコープの変数: `variables`・`variable_references`・`variable_declarations`（ADR-085、ADR-105）

`--compile-commands`のある解析は、ファイルスコープの変数の定義と、変数を名前で参照する場所を構成ごとに記録する。

- `result.files[].variables`: そのファイルにある定義（仮定義と`static`を含む。関数の中の`static`は入らない）。`id`、`name`、定義の`position`、`profiles`（構成ごとの`internal_linkage`・`const`・`volatile`・`kept`・`macro`・`copied`・`compiled_sha256`（2.5.14））、`values`（`VARIABLE_FUNCTION_COUNT`・`VARIABLE_FILE_COUNT`・`VARIABLE_WRITER_FILE_COUNT`）。`kept`は`used`・`retain`・`weak`の属性があること、`copied`はヘッダーの`static`の変数を2つ以上の翻訳単位が読み、それぞれ別の実体になること。翻訳単位で違う性質はnullで、警告`translation_unit_dependent`が出る。`macro`（ADR-095）は、名前がマクロの展開から来る（引数として渡した名前、`##`で作った名前）とき、いちばん外側の展開のマクロ名で、そうでなければnull（`STATIC int x;`のように指定子だけがマクロのものもnull）。翻訳単位で違えばバイト順で最初のマクロ名とし、警告は出ない。
- `result.files[].variable_references`: そのファイルに書かれたコードの参照。`function_id`（ファイルスコープの初期化子ならnull）、変数の`name`、`target_kind`（`file`・`external`・`ambiguous`）、`target`（定義のあるファイル。`file`だけ）、`usage`の異なる組を1件とする。数は持たない。
  - `positions`（ADR-109）: その参照が書かれた所。`path`、`line`、`macro`の異なる組を1つとし、パス、行、マクロ名（nullが先）の順。空になることはない。ヘッダーの関数では、読んだ翻訳単位の和。
  - 変数の名前がファイルに書かれていれば（マクロに渡した引数の中を含む）、その行で、`macro`はnull。
  - 名前がマクロの置換リストか`##`から来ていれば、展開をさかのぼって最初に着く、ファイルに書かれたマクロの名前の行で、`macro`はそのマクロの名前。その行に変数の名前は書かれていない。マクロの引数の中に書かれたマクロ（`CHECK(GET())`の`GET`）なら、外側のマクロでなく、引数に書かれたほう。置換リストの中の入れ子では、ファイルに書かれた外側のマクロ。
  - `path`は、関数のファイルと違うことがある（関数の本体の中で`#include`したファイル）。解析の対象でないファイルに書かれていれば、`#include`をさかのぼって最初に着いた解析したファイルの`#include`の行で、`macro`はnull。
- `usage`: `read`（値を読む）、`write`（単純代入の左辺）、`read_write`（複合代入、`++`・`--`）、`address_const`（アドレスが`const`の付いた型へのポインタになる）、`address`（ほかの形でアドレスを取る）。`a[i] = 1`、`s.x = 1`、`*(a + 1) = 1`は変数の`write`。アドレスを取った先の読み書きは追わない。ポインタの変数`p`の`p->x = 1`は`p`の`read`。
- `result.files[].variable_declarations`（ADR-105）: そのファイルに書かれた、変数の定義でない`extern`宣言（ファイルスコープと関数の中）。変数の`name`、`target_kind`、`target`（`variable_references`と同じ規則。宣言を読んだ翻訳単位が自分で定義していればその定義、なければ構成の中の定義）の異なる組を1件とする。位置は持たない。初期化子のある`extern int x = 1;`は定義なので入らず、内部リンケージの変数の宣言（`static`の後の`extern`）も入らない。マクロが作った宣言は、展開された所のファイルのもの。Eを出せなかった翻訳単位の宣言は入らない。
- ヘッダーの参照と宣言は、読んだ翻訳単位の和。
- 値が決まらないとき: その名前への`ambiguous`の参照があれば`ambiguous_definition`、参照し得る翻訳単位の解析が完全でなければ`incomplete_symbol_references`、内部リンケージかどうかが翻訳単位で違えば`translation_unit_dependent`（どれも`unknown`）。
- 関数の参照のうち呼び出しでないもの（関数のアドレス）は`symbol_references`、呼び出しは関数の`calls`にある。
- `result.files[].uncompiled`（ADR-102）: 解析したファイルの変数・関数の名前のうち、どの構成のどの翻訳単位でもコンパイラが見なかった所に書かれたもの。どの構成も通らないアーム、マクロが捨てた引数、展開されないマクロの置換リスト、構成のデータベースにないファイル、Eを出せなかった翻訳単位のどれかで、原因は区別しない。`line`、`function_id`（関数の外ならnull）、`name`、`macro`の異なる組を1件とし、行、名前、`macro`（nullが先）の順。`macro`（ADR-114）は、その行に書かれたマクロの名前で、置換リストをたどると`name`に着くもの。`name`そのものが書かれていればnull。同じ名前の`#define`が複数あれば全部をたどり、どれがその場所で有効かは見ない。ただし、自分のエントリを持つ翻訳単位で、どの翻訳単位もヘッダーとして読まないファイルの`#define`は、そのファイルの中だけで使う。`##`で作られる名前と、解析していないファイル（一覧にも渡していないヘッダーなど）の`#define`は、たどらない。コンパイルされた所で展開されたマクロは、解析した構成では`name`に着かず、別のアームの`#define`なら着くとしても、コンパイラが見たので出ない。**名前の一致であり、参照ではない。** 指標の値、`kind`、`lcm gate`には使わない。
  - 対象の名前は、解析したファイルに定義のある変数・関数と、定義が見つからない変数への参照の名前。`static`のもの（ヘッダーにあるものを除く）は、定義のあるファイルと、その翻訳単位が読むヘッダーの中だけで探す。
  - 対象にしない字句: コメント、文字列、`#define`の置換リスト以外の指示の行、`.`・`->`の直後、置換リストの中の仮引数、展開前の走査が見つけた関数の頭の名前。
  - `sizeof`の中や同じ名前のローカル変数のように、コンパイラが見て参照でないと決めたものは入らない。どの構成も通らないアームの宣言や、同じ名前のローカル変数は、字句だけでは区別できないので入る。`##`・`#`だけで使われた名前も入る。
  - 解析していないファイルの中は出ない。構成のない解析では空。

### 2.5.11 使えないデータベースのエントリ: `source_path_invalid`（ADR-091）

解析するファイルをデータベースから選んだとき、ファイルが使えないエントリはそのエントリだけの失敗にし、ほかを解析する（`status`は`partial`・終了0、`--require-complete`では終了30）。

- `diagnostics`に、エントリごとに`severity`が`error`、`code`が`source_path_invalid`の診断が一件出る。`path`はデータベースの`file`の文字列、`build_profile_id`が構成、`message`は`理由: `で始まり、`directory`と結合したパスを示す。このファイルは`result.files`に入らない。
- その構成には解析が完全でない翻訳単位があるものとする。呼び出しをまたぐ値（`FAN_IN`など）は`unknown/incomplete_call_graph`、includeをまたぐ値（`INCLUDE_FAN_IN`、`HEADER_COUPLING`など）は`unknown/incomplete_translation_unit`（§2.5.13）、`TYPE_FAN_IN`・`TYPE_CYCLE_COUNT`・`CIRCULAR_DEPENDENCY_COUNT`は`unknown/incomplete_dependency_graph`、外部リンケージの変数の`VARIABLE_*`は`unknown/incomplete_symbol_references`（内部リンケージの変数は定義を読む単位だけを見る）。
- `lcm impact`の`result.limits`には、エントリごとに`incomplete_translation_unit`が出る（`path`はデータベースの`file`の文字列）。
- 直し方: データベースを作り直す、`--root`を広げる、または対象外のファイルなら`exclude`に入れる（`exclude`に当たるエントリは診断を出さず、完全さにも数えない）。

### 2.5.12 割り込みの判定と知らない属性: `ignored_attribute`（ADR-068、ADR-092）

- 関数の宣言の属性をClangが知らない・無視したと警告すると、割り込みかどうかは分からないので、`ISR_COMPLEXITY`は`unknown`/`unsupported_language_extension`になる（名前が`isr_names`に合っても）。その関数を持つファイルの`ISR_COUNT`も同じ。
- 判定を`unknown`にした属性ごとに、`diagnostics`に`severity`が`warning`、`code`が`ignored_attribute`の診断が出る。`message`が属性の名前を示し、`location`がその属性を書いた位置（マクロなら使った位置）。`path`と`build_profile_id`はほかの診断と同じ。
- GCCのマニュアルの「Common Function Attributes」にある属性（`optimize`など。`__optimize__`のような書き方も同じ）は、割り込みの判定を変えず、診断も出ない。
- 警告なので`status`と`--require-complete`の判定を変えない（値が`unknown`であることは、ほかの値と同じく数える）。

### 2.5.13 読んだファイルが全部は分からない翻訳単位（ADR-093）

見つからないヘッダー、前処理の誤り、解析を始められない失敗（`directory`が無い、受け付けないコンパイル引数、使えないデータベースのエントリ）、エンジンの異常終了があると、その単位がどのヘッダーを読むかは全部は分からない。構成にそのような単位があれば、その構成で自分のエントリを持たないファイル（ヘッダー）の次の値を利用不可にする。

- マクロ定義の構成ごとの値と`M_UNUSED_COUNT`: `unknown/incomplete_translation_unit`。
- 内部リンケージの関数の`FAN_IN`は`unknown/incomplete_call_graph`、内部リンケージの変数の`VARIABLE_*`は`unknown/incomplete_symbol_references`。

構文や型の誤りだけの失敗のように、読んだファイルが全部分かる場合は、その単位が読んだファイルの値だけに影響する。

**抜けた値の理由（ADR-115）。** 構成の翻訳単位が全部そろわないと決まらない値は、抜けた原因が、そのファイル自身を主ファイルとする翻訳単位の失敗なら、その単位の理由（`frontend_error`・`missing_header`など）を持つ。原因が別の翻訳単位だけ（使えないエントリ、読んだファイルが全部は分からない単位、そのファイルを読んで失敗した単位）なら`unknown/incomplete_translation_unit`。両方あれば自分の単位の理由。当てる値は、マクロ定義の構成ごとの値（`MACRO_TRACE_COVERAGE`を含む）、`M_UNUSED_COUNT`、`INCLUDE_FAN_IN`、`RECURSIVE_INCLUDE_COUNT`、`CIRCULAR_INCLUDE_COUNT`、`HEADER_COUPLING`。`INCLUDE_COUNT`・`INCLUDE_FAN_OUT`、ヘッダーの関数やrecordのEなど、読んだ翻訳単位の間で決まる値は、読んで失敗した単位の理由のままにする。呼び出し・依存・シンボルの値は`incomplete_call_graph`などを持つ。

残る見落とし: 自分のエントリを持つ`.c`を、別の単位が`#include "x.c"`で取り込んでいて（unity build、テストの取り込み）、その単位が失敗した場合、`x.c`の値は読めた単位だけで決まる。

### 2.5.14 変更を見つけるための指紋: `written_sha256`・`compiled`・`compiled_sha256`・`outside`（ADR-119）

二つのスナップショットで変わった所を、ソースを持たずに見つけるための値。どれも字句の並び（種類と綴り）のSHA-256（`sha256:<hex>`）で、位置、空白、コメントを含まない。上に行を足しただけの関数では変わらない。同じ版の`lcm`の結果どうしで、等しいかどうかだけを比べる。指標ではない。

- `functions[].written_sha256`: 頭から本体の終わりまでの、書かれた字句。全条件アームと、中の指示の行を含む。`effective_only`の関数ではnull。
- `functions[].compiled`: 構成ごと（`build_profile_id`）の、同じ範囲のプリプロセスの後の字句の`compiled_sha256`。マクロの定義、ビルドの指定、囲む`#if`が変わると、`written_sha256`が同じでも変わる。
  - その構成でコンパイルされない関数には、その構成の要素がない。翻訳単位がEを出せなかったなどで分からなければ、要素があり、`compiled_sha256`はnullで`unavailable_reason`に理由が入る。
  - ヘッダーの関数で翻訳単位により違えば、異なる指紋を並べ替えたもののSHA-256。翻訳単位の順によらない。ヘッダーを読む翻訳単位のどれかがEを出せなければnull。
  - `__LINE__`・`__COUNTER__`・`__DATE__`・`__TIME__`・`__TIMESTAMP__`・`__FILE__`・`__BASE_FILE__`・`__FILE_NAME__`から来た字句は、値でなくマクロの名前で数える。文字列化や連結を通った値は区別しないので、そこだけは行がずれても変わる。
  - `#pragma`は種類だけが入る。中身の変更は`written_sha256`か`outside`に出る。
- `variables[].profiles[].compiled_sha256`: 定義の宣言全体の、プリプロセスの後の字句。`int a = 1, b = 2;`の`a`と`b`は同じ値になる。ヘッダーを読む翻訳単位のどれかがEを出せなければnull。翻訳単位がどれもEを出せなければ、変数の記録そのものがないので、`files[].profiles[].analysis_status`で見分ける。
- `files[].outside`: 関数の外の書かれた字句を、外側の宣言（`;`まで）と指示の行ごとに分けた一覧。`start_line`、`end_line`、`sha256`で、書かれた順。宣言の途中の指示は、それだけで一つの要素になり、宣言の要素には位置の印だけが入る。`#if`の群のアームは、どれも`#if`の直前の状態から始まる。

### 2.6 `compare --db PATH --base ID --head ID [--metric ID[,...]] [--allow-incompatible] [--format json|csv|html]`

同じDBの二つのスナップショットを比べる（ADR-033）。解析は再実行しない。`result`は`schemas/compare.schema.json`。

- `result.rows`は、値または可用性が変わったものと、片側にしかない値（`added`・`removed`）だけ。変わらない値は出さない。entityはID（関数・マクロ定義・record・変数のID、ファイルはルート相対パス、`artifact`は`evidence_inputs`のパス）で、値は（entityの種類、ID、metric、scope、build profile）で対応させる。ある構成が片側にしかなければ、その構成の値は`added`か`removed`になる。
- 行の順は、パス、entityの種類（`file`、`function`、`macro`、`record`、`variable`、`artifact`）、ID、metric、scope、構成の昇順で、出力はバイト単位で決定的。行はファイルごとに二つのスナップショットを読み合わせて書き出し、全体をメモリに持たない。
- `delta_type`: `modified`（両側が利用可能で値が違う。`delta`は head−base）、`availability_changed`（可用性か理由が違う。`delta`はnull）、`added`（headだけ。`base_*`はnull）、`removed`（baseだけ。`head_*`はnull）。`base_value`・`head_value`は利用不可ならnull。可用性と理由は`base_availability`・`base_unavailable_reason`・`head_availability`・`head_unavailable_reason`、式の版は`base_formula_version`・`head_formula_version`。
- IDが違うエンティティの対応: 関数のIDは（パス、頭の開始位置、署名、条件の経路、本体の`{`と`}`の位置）で、本体の行数が変わるだけでも変わる（ADR-025）。IDで対応しなかった関数・マクロ定義・recordは、同じファイルで次のものがbaseとheadにちょうど一つずつあれば同じエンティティとして対応させ、値を通常どおり比べる（変わらなければ行を出さない）。関数は、IDから`{`と`}`の位置を除いた部分、それで残ったものは署名（トークン列）、さらに残ったものはnullでない名前（戻り値や引数を変えた関数。ADR-120）。マクロ定義は名前。recordは種類（`struct`・`union`）とnullでない名前（タグ。タグがなければ`aliases`の最初の名前、ADR-082）。`symbol`もこの名前。署名のない`effective_only`の関数はClangの名前で対応させる（ADR-100）。IDは位置だけなので、IDが同じでも名前が違えば同じ関数ではない。本体の波括弧もマクロの展開から来る定義は構成ごとに別の関数（IDに構成が入る）で、同じ構成・同じ名前のものだけを対応させる。`source`の関数と`effective_only`の関数は対応させない。マクロ定義のIDは名前トークンの位置だけなので、IDが同じでも名前が違えば同じ定義ではない。recordのIDはキーワード（`struct`・`union`）の位置だけなので、IDが同じでも種類か名前（nullを含む）が違えば同じrecordではない。名前がnullのrecord（タグも別名もない、または別名が決められない）は名前での対応をせず、IDと種類で対応しなければ`added`・`removed`になる。IDが違うまま対応させたエンティティの行は`entity_id`・`source_range`をheadのものとし、baseの`base_entity_id`・`base_source_range`を持つ。そのうち開始位置（関数は頭の開始位置、マクロ定義は名前の位置、recordはキーワードの位置）がbaseとheadで違う行だけが`moved: true`を持つ（本体を編集しただけの関数には付かない）。それ以外の行にこの三つのキーはない。名前が変わったものは対応させない（改名やファイルをまたぐ移動の推測はしない）。
- 対応しなかった関数のうち、同じファイルに同じ名前の`added`と`removed`の関数があれば（署名が違う同名の定義が複数残る、同じ署名が複数ある、など）、その行に`ambiguous: true`と、相手側の同名の関数IDの一覧`candidates`が付く。recordは、同じファイルに同じ種類・同じ名前の`added`と`removed`のrecordがあれば（同じ名前が複数ある、など）同様に付き、`candidates`は相手側の同じ種類・名前のrecordのID。名前がnullのrecordには付かない。それ以外の行にこの二つのキーはない。
- `source_range`はheadの範囲（`removed`ならbase）で、ファイルの値ではnull。
- 二つのスナップショットのスキーマ版か、比べるmetric（`--metric`がなければ両方に値のあるすべてのmetric）の式の版が違えば、終了32の`base_snapshot_mismatch`。`--allow-incompatible`があれば実行し、違いを`result.incompatibilities`と、`diagnostics`の警告`incompatible_base`（`path`などの位置はnull）に残す。片側にしかないmetric（構成を与えない解析のE/Dなど）は版の違いではなく、`added`・`removed`になる。ソースのハッシュや構成の違いは比較の対象そのもので、エラーにしない。`--base`・`--head`が同じでもよい（行は空）。

### 2.7 `gate --db PATH --config PATH [--snapshot ID] [--base ID] [--allow-incompatible] [--format json|sarif|csv|html]`

保存済みのスナップショット（既定はDBで最後のもの）の値を、`lcm.toml`の規則で検査する（ADR-036）。解析は再実行しない。`result`は`schemas/gate.schema.json`。終了コードは、失敗に数える違反が1件以上なら30、なければ0。設定やオプションの誤りは10、DBの失敗は40。`lcm analyze`は`[[gate.*]]`のキーを受け付けて使わない。

設定（`lcm.toml.example`）:

- `[[gate.rules]]`: `metric`（カタログのimplementedで数値のmetric）、`entity`（`function`・`file`・`macro`・`record`・`variable`・`artifact`。そのmetricの`entity_kinds`にあるもの）、`max`（数。値 > `max`が違反）、`profile`（省略可。省略すれば全構成と、構成のない値）。同じ（metric、entity）に当たる値を二つの規則が検査する設定（`profile`の省略を含む）は誤り。規則が一つもなければ誤り。
- `[[gate.exceptions]]`: `path`（ルート相対の完全一致。ルートの外の成果物は記録された絶対パス）、`symbol`（関数名・マクロ名・変数名・recordの名前（タグ、なければ`aliases`の最初の名前）。ファイルと`artifact`の違反に書かない）、`metric`、`reason`（必須、空白だけは不可）、`expires`（必須、`YYYY-MM-DD`の文字列、UTC）。同じ（path、symbol、metric）を二度書くのは誤り。
- 誤りはすべて`invalid_config`（`details.key`が`gate.rules[0].max`のように指す）。

検査:

- 違反は、規則のmetric・entity・構成に当たる`available`な値のうち`max`を超えるもの。`not_available`・`unknown`の値は違反にせず、規則ごとの`unchecked`に数える（`not_applicable`は数えない。完全性は`lcm analyze --require-complete`の役目）。
- 除外は違反の（パス、symbol、metric）に一致すれば、その違反を除外済みとして`violations`に残し（`exception`に適用した`reason`と`expires`）、失敗に数えない。位置ではなく名前で一致するので、行がずれても外れない。アームごとに頭部の名前が違う関数（`name`がnull、ADR-025 R3）は、除外の`symbol`がその関数の`arm_names`（アームの頭部が付ける異なる名前を読む順に並べたもの、2つ以上）のどれかに一致すれば当たる（SとEのどちらの値の違反も同じ規則で、構成ごとのClangの名前では選ばない。Issue #71）。同じ関数に複数の除外が当たるときは設定の先頭のものを適用し、ほかは`gate_exception_unused`になり得る。`expires`の日（UTC）までは適用し、その翌日からは適用せず警告`gate_exception_expired`を出す。期限内で、どの違反にも当たらなかった除外は警告`gate_exception_unused`を出す。判定の日付は`result.evaluated_on`。警告は`diagnostics`に、設定の順に出る。
- `--base ID`: baseの値と`lcm compare`と同じ対応（ID、およびIDが違う関数・マクロ定義の対応。§2.6）で突き合わせ、各違反に`status`を付ける。`new`（baseに対応する値がないか、baseでは違反でない）、`worsened`（baseでも違反で、値が増えた）、`existing`（baseでも違反で、値が増えていない）。失敗に数えるのは`new`と`worsened`だけ。`--base`がなければ`status`はnullで、除外済みでない違反がすべて失敗に数える。版の照合は§2.6と同じ（`--allow-incompatible`は`--base`と一緒にだけ指定でき、警告`incompatible_base`と`result.incompatibilities`を出す）。

`result`:

- `snapshot_id`、`base_snapshot_id`（`--base`がなければnull）、`evaluated_on`、`incompatibilities`、`rules`（設定の順。`metric_id`、`entity`、`profile`、`max`と、`checked`・`unchecked`・`violations`・`failing`の件数）、`violations`。
- `violations`の各行は`metric_id`、`scope`、`entity`、`source`、`symbol`（名前がnullの関数・recordではnull）、`arm_names`（名前がnullの関数のアームの名前の配列。ほかはnull）、`entity_id`、`build_profile_id`、`value`、`max`、`base_value`（対応する値が`available`のときだけ）、`status`、`exception`、`source_range`（展開前の元ソースの範囲。ファイルと`artifact`のentityではnull）。失敗に数える違反は、`exception`がnullで`status`が`existing`でないもの。行は§2.6と同じ安定順（パス、entityの種類、ID、metric、scope、構成）で、ファイルごとに読んで書き出し、全体をメモリに持たない。出力はバイト単位で決定的（`evaluated_on`は日付による）。

`--format sarif`（SARIF 2.1.0。`result`の封筒ではなく、ログそのものを出す）:

- `runs[0].tool.driver.name`は`lcm`。`rules`は規則のmetricとentityごとに一つ（`id`は`S_COMPLEXITY/function`のような`METRIC/entity`。構成だけが違う規則は同じ`id`を共有する）。
- 違反ごとに`result`を出す。`ruleId`・`ruleIndex`、`message.text`（metric、symbol（名前がnullの関数は`arm_names`を`/`でつないだもの）、値、`max`、構成）、`locations[0].physicalLocation`は`artifactLocation`（`uriBaseId: "SRCROOT"`、ルート相対のパスをURIとして）と`region`（`source_range`の開始行・終了行だけ`startLine`・`endLine`に。列は出さない: 値の列はバイト位置（ADR-004）で、SARIFにバイトの列種別がなく、ASCIIでない行で別の位置を指すため。ファイルと`artifact`のentityは`region`なし）。ルートの外の成果物の`artifactLocation`は`file:`の絶対URIで、`uriBaseId`を付けない。
- 失敗に数える違反の`level`は`error`、それ以外は`note`。除外した違反は`suppressions`（`kind: "external"`、`justification`は`reason`）を持つ。`--base`のときだけ`baselineState`を付け、`new`→`new`、`worsened`→`updated`、`existing`→`unchanged`とする。
- `runs[0].invocations[0]`は`executionSuccessful: true`と終了コード`exitCode`を持ち、警告（`diagnostics`と同じもの）は`toolExecutionNotifications`に出す。
- エラー（終了10・32・40）は`--format`にかかわらず§2.2のエラー封筒で、SARIFではない。

### 2.8 CSV出力（`--format csv`、ADR-038）

`lcm report`・`lcm compare`・`lcm impact`・`lcm variables`・`lcm layout`は`--format json|csv`、`lcm gate`は`--format json|sarif|csv`（既定はjson）。`lcm analyze`にCSVはない。stdoutにはRFC 4180の表だけを出す。

- 形式: 区切りはカンマ、改行はCRLF、UTF-8でBOMなし。カンマ・二重引用符・CR・LFを含むフィールドだけを二重引用符で囲み、中の二重引用符は二つ重ねる。先頭に見出しの行を1行置く。行がなくても見出しは出す。
- 1行はJSONの`result.rows`（gateは`result.violations`。`layout`だけは`result.types`の違い一つで、§2.14。`report`だけは、グループと構成の組で1行に指標を横に並べる形で、§2.9）の1行に対応し、行の順・値・バイト単位の決定性・逐次の書き出しはJSONと同じ（行を作る処理はJSONと共有で、書き出しだけが違う）。
- 列はコマンドとオプションで決まり、データでは変わらない。順は（`report`を除いて）JSONスキーマの行のキーの順（名前順）で、入れ子のオブジェクトはその位置で`_`でつないだ列に展開する。位置（`source_range`・`base_source_range`）だけは`_start_line`・`_start_column`・`_end_line`・`_end_column`の順。一部の行にしかないキーも常に列を持ち、ない行では空にする。
- 値: nullは空のフィールド。数はJSONと同じ文字列、真偽値は`true`・`false`、文字列はそのまま。数の並びでない配列（compareの`candidates`）はその配列のJSONテキストを1つのフィールドにする。利用不可の値は空で、`availability`・`unavailable_reason`の列が状態と理由を示す。
- 封筒はない。警告（`incompatible_base`、gateの`gate_exception_expired`・`gate_exception_unused`、layoutの`layout_exception_expired`・`layout_exception_unused`）はstderrに`lcm: warning: ...`として1件1行で出し、CSVには入れない。終了コードはJSONと同じ（gateは失敗に数える違反があれば30、layoutは`failing`が1以上なら30）。エラー（終了10・32・40）は`--format`にかかわらずstdoutに§2.2のエラー封筒を出し、CSVの見出しは出さない。結果を書き出し始めた後の読み出し・書き込みの失敗は終了40、stderrに1行で、第二の封筒はない（§2.1）。

列の一覧（この順）:

- `lcm report`: §2.9の「CSVとHTMLの形」。グループの列、`build_profile_id`、指標ごとの列の順。
- `lcm compare`: `ambiguous`、`base_availability`、`base_entity_id`、`base_formula_version`、`base_source_range_start_line`、`base_source_range_start_column`、`base_source_range_end_line`、`base_source_range_end_column`、`base_unavailable_reason`、`base_value`、`build_profile_id`、`candidates`、`delta`、`delta_type`、`entity`、`entity_id`、`head_availability`、`head_formula_version`、`head_unavailable_reason`、`head_value`、`metric_id`、`moved`、`scope`、`source`、`source_range_start_line`、`source_range_start_column`、`source_range_end_line`、`source_range_end_column`、`symbol`。
- `lcm gate`: `arm_names`（配列はJSONテキスト）、`base_value`、`build_profile_id`、`entity`、`entity_id`、`exception_reason`、`exception_expires`、`max`、`metric_id`、`scope`、`source`、`source_range_start_line`、`source_range_start_column`、`source_range_end_line`、`source_range_end_column`、`status`、`symbol`、`value`。規則ごとの集計（`checked`・`unchecked`など）はCSVに出さない（JSON・SARIFで見る）。

### 2.8.1 HTML出力（`--format html`、ADR-048）

`lcm report`・`lcm compare`・`lcm impact`・`lcm variables`・`lcm layout`は`--format json|csv|html`、`lcm gate`は`--format json|sarif|csv|html`。`lcm analyze`にHTMLはない。stdoutに、人が読む1つの自己完結したHTML5の文書を出す（UTF-8、`<meta charset="utf-8">`）。JavaScript・外部の資源・リンクは使わない。見た目は文書内の`<style>`だけ。

- 内容の順: (1) 見出し（`lcm report`など）と要約（スナップショットのID、compare・gate・layoutはbaseとhead、gateは判定日`evaluated_on`、`lcm`の版。`<dl id="summary">`）、(2) 行の表（`<table id="rows">`）、(3) 警告の診断（CSVがstderrに出すもの。コードとメッセージ。`<ul id="warnings">`。なければ出さない）、(4) gateは規則ごとの集計（`checked`・`unchecked`・`violations`・`failing`。`<table id="rules">`）。`lcm variables`だけは、件数と組の表を行の表の前に置く（§2.13）。
- 表の列・行の順・セルの文字列はCSV（§2.8）と同じで、同じ列の定義と値の変換を共有する。ただし文字列の配列のセルはJSONテキストではなく、要素を1行ずつ（`<br>`で区切って）並べる（空の配列はCSVと同じ`[]`。ADR-095、ADR-105）。nullと利用不可の値は空のセル。行がなくても見出しの行は出す。列の順もCSVと同じだが、HTMLのどの表（行の表と、そのほかの表）でも、エンティティのIDを値とする列（`entity_id`、`base_entity_id`、`changed_entity_id`、`report`の`group_function_id`・`group_macro_id`・`group_record_id`・`group_variable_id`、`compare`の`candidates`）はほかの列の後に置く。行の表（`<table id="rows">`）だけは、その行が何についてのものかを示す列を左端に置き、ファイル（`path`。`compare`・`gate`では`source`）、名前（`symbol`。`layout`では`name`）の順とする。列は名前の完全一致で決め（`changed_path`・`base_path`・`variable_path`などは動かない）、`report`の列はこの規則で変わらない。どの組の中でも順を保つ（ADR-121）。行は逐次に書き出し、警告と集計（`lcm variables`の件数と組を除く）は表の後に置く。
- すべての文字列は`&` `<` `>` `"` `'`をエスケープする。ソースの内容は入れない。
- バイト単位で決定的（生成日時は入れない。日付はgateの`evaluated_on`だけ）。終了コードはJSONと同じ。エラー（終了10・32・40）は`--format`にかかわらずstdoutに§2.2のエラー封筒を出す。書き出し・読み出しの失敗は終了40でstderrに1行、第二の封筒はない。

### 2.9 `report --db PATH --group-by LEVEL --metric ID[,...] [--stats STAT[,...]] [--worst-profile] [--config PATH] [--snapshot ID] [--format json|csv|html]`

保存済みのスナップショット（既定はDBで最後のもの）を集計する（ADR-021、ADR-031、ADR-040）。解析は再実行しない。`result`は`schemas/report.schema.json`。`--format csv`・`html`は下の「CSVとHTMLの形」と§2.8。

- `--group-by`は`function`・`macro`・`record`・`variable`・`file`・`directory`・`module`・`repository`のどれか1つ。各行は常にscopeとビルド構成で分かれる。
- `--group-by module`: `--config PATH`の`[[modules]]`（`id`、`paths`）でファイルをモジュールに分ける。`--config`はこのときだけ必須で、ほかの集計単位には付けられない（`invalid_report_option`）。`paths`はルート相対のPOSIX形式のglob（`*`・`?`・`**`だけ。ADR-023の補足と同じ）。1つのファイルが2つ以上のモジュールに当たる、`id`が重複する、`[[modules]]`がない、`id`・`paths`・glob・未知のキーの誤りは`invalid_config`（`details.key`が`modules`、`modules[0].paths[0]`のように指す）。どのモジュールにも当たらないファイルの値はどのモジュールのグループにも入れず、警告`module_unassigned_files`（`diagnostics`に1件。`path`は最初のパス、`message`に件数。`--format csv`ではstderr）を出す。行は`group.module`（モジュールの`id`）を持ち`group.path`はnull、モジュールの`id`の順に並ぶ。値の規則（どのentityの値が入るか、欠損、`evidence`、ビルド構成の行の分け方、`--worst-profile`）は`directory`と同じ。`lcm analyze`と`lcm gate`は`[[modules]]`を受け付けて使わない。
- `CIRCULAR_DEPENDENCY_COUNT`（ADR-057）は`--group-by module`だけで出し、ほかの集計単位は`unsupported_aggregation`。ファイルの値を集めず、保存済みの表からビルド構成ごとにモジュールのグラフを作る。モジュールM1からM2（M1≠M2）への辺は、M1のファイルが、その構成で`#include`（解析したファイル）、関数の呼び出し（呼び出し先の定義がM2のファイル）、`address`・`data`の参照（参照先がM2のファイル）のどれかを持つとき引く。`external`・`ambiguous`・`indirect`と、どのモジュールにも属さないファイルの辺は使わない。行の値（`stats.sum`、`entity_count`は1）は、そのモジュールと同じ強連結成分にあるほかのモジュールの数（循環がなければ0）。値が確定した行の`evidence.cycle_modules`は同じ強連結成分のモジュールのID（そのモジュールを含む）の昇順で、循環がなければ空。`evidence.edges`はそのモジュールから出る辺で、行き先のモジュールID（昇順）ごとに`module`と、辺の種類の配列`kinds`（`include`、`call`、`address`、`data`の順）を持つ。モジュールのファイルに、その構成で`FUNCTION_COUNT`のEが`not_available`・`unknown`で理由が`missing_build_profile`以外（例: `missing_header`）のものがあれば、見落とした辺で循環が増え得るので、その構成のすべてのモジュールの行を`unknown`・`incomplete_dependency_graph`とする（`evidence`の`unknown_count`・`not_available_count`はその構成のモジュールのファイルの件数。見つかった分を下限として出さない）。`missing_build_profile`のファイルはその構成でコンパイルされないので辺を持たず、行を`unknown`にしない。`--worst-profile`は構成をまたいで最大の値を取る。
- まとめ方の決まっていないmetric（`E_MAX`・`E_RANGE`・`E_CONFIG_COUNT`などの構成をまたぐ統計、`M_UNUSED_COUNT`などのdistinct set、`INCLUDE_COUNT`・`TYPE_FAN_OUT`などグラフから出す値）は、値を持つ単位（`lcm catalog`の`entity_kinds`。関数の値は`function`、ファイルの値は`file`など）でだけ出し、行は保存した値・可用性・理由そのまま（`stats`は`sum`と`entity_count`。利用できない値の`sum`はnull）。構成をまたぐ値の行の`group.build_profile_id`はnull。それより粗い単位は`unsupported_aggregation`（ADR-094）。
- `--stats`は`sum`・`min`・`max`・`mean`・`median`・`p90`・`p95`（既定は`sum,min,max,mean`）。`median`・`p90`・`p95`は、対象集合の値を昇順に並べた最近順位（nearest-rank）の値で、`pN`は順位`ceil(N/100 × n)`、`median`は順位`ceil(n/2)`。実在する値の一つで、補間しない。`--stats`が効くのは関数・マクロ定義の分布の指標だけ（加算の指標は常に`sum`）。`count_above_threshold`・`top_n`は`unsupported_aggregation`。
- 比率の指標（`D_MACRO_SHARE`、`D_CONDITION_SHARE`、`PP_DIRECTIVE_DENSITY`、`PP_CONDITIONAL_RATIO`、`STATIC_FUNCTION_RATIO`、`M_SOURCE_EXPANSION_RATIO`、`MACRO_TRACE_COVERAGE`）: グループの値は`sum(分子) / sum(分母)`で、子の比率の平均ではない。`--stats`の指定にかかわらず、`stats`は`ratio`と`entity_count`だけ。`evidence`に対象集合の`numerator_sum`と`denominator_sum`が加わる（比率の指標以外の行にこの二つのキーはない）。分母の和が0、または対象集合が空なら`ratio`はnullで`availability`は`not_applicable`（0にしない）。分子・分母を保存していない比率の指標と、未実装の指標は`unsupported_aggregation`。

**CSVとHTMLの形（ADR-113）**: JSONは行が（グループ、指標、scope、構成）ごとだが、`--format csv`・`html`の行は、グループと構成の組で1行に、指標ごとの列を横に並べる。表計算ソフトで関数を複雑さの大きい順に並べたり、二つの指標を並べて見たりするための形で、エージェントはJSONを使う。

- 行: グループ（`--group-by`の単位）ごとに1行。求めた指標のどれかが、構成ごとの値を持つscope（下）を持ち、スナップショットが構成を持つときは、スナップショットの構成ごとに1行（順はグループの順、次にスナップショットの構成の順）で、`build_profile_id`に構成のID。そうでなければグループごとに1行で`build_profile_id`は空。`--group-by translation_unit`の行は、翻訳単位が構成ごとなので、その構成が`build_profile_id`。構成によらないscope（`S`・`P`など）の列は、各構成の行に同じ値を入れる。JSONに行のない組み合わせは、その指標の列をすべて空にする。
- 構成ごとの値を持つscope: `E`・`D`・`I`・`EMB`・`EXT`、と`compile_commands`を要する`M`の指標の`M`（`MetricSpec::scope_has_profile_values`。カタログで静的に決まり、値では変わらない）。`S`・`P`・`C`と、`compile_commands`を要しない`M`は構成によらない。構成のないスナップショットでは、構成ごとの値を持つscopeの列を出さない。
- 列（この順）: グループの列（その単位が持つものだけ。`function`は`group_path`・`group_function_id`・`group_function_name`、`macro`は`group_path`・`group_macro_id`・`group_macro_name`、`record`は`group_path`・`group_record_id`・`group_record_name`・`group_record_aliases`（JSONテキスト）、`variable`は`group_path`・`group_variable_id`・`group_variable_name`、`file`・`directory`・`translation_unit`は`group_path`、`module`は`group_module`、`repository`はなし）、`build_profile_id`、続いて`--metric`の順に指標ごとの列。
- 指標ごとの列: `<METRIC_ID>_availability`、`<METRIC_ID>_unavailable_reason`、統計`<METRIC_ID>_<stat>`（`entity_count`と、要求した統計のうちその指標の集約分類が持つもの、その指標が常に出す統計（加算の`sum`、比率の`ratio`など）を名前順に）、`<METRIC_ID>_evidence_<key>`（`excluded_count`・`measured_count`・`not_available_count`・`unknown_count`は常に。比率の指標は`numerator_sum`・`denominator_sum`、`CIRCULAR_DEPENDENCY_COUNT`は`cycle_modules`・`edges`（JSONテキスト）も。名前順）。`--worst-profile`のときは、構成ごとの値を持つscopeの列の組にだけ、統計（名前順）ごとに`<METRIC_ID>_worst_profile_<stat>_value`・`_build_profile_id`・`_availability`・`_unavailable_reason`。
- カタログの`scopes`が二つ以上の指標（`COGNITIVE_COMPLEXITY`の`S`と`E`など）は、列の名前にscopeを入れ、scopeごとに一組の列を持つ（`COGNITIVE_COMPLEXITY_S_sum`・`COGNITIVE_COMPLEXITY_E_sum`）。展開前と展開後の値を一つの列に混ぜない。scopeが一つの指標は`<METRIC_ID>_…`。
- 逐次の書き出し（ADR-015）: `function`・`macro`・`record`・`variable`・`file`は、ファイルを読むごとに、そのファイルのグループの行を、すべての指標の値を合わせて書いて捨てる。`directory`・`module`・`repository`・`translation_unit`は、最後に出る行を合わせて書く。
- 値（RFC 4180、null、利用不可）、警告、エラーは§2.8のとおり。HTMLの表は同じ列と値（§2.8.1）。


### 2.9.1 翻訳単位のキャッシュ（`lcm analyze`のオプションと`lcm cache`、ADR-009、ADR-056）

`lcm analyze`は既定でキャッシュを使う。キャッシュはスナップショットの`--db`とは別のもので、消してもスナップショットには影響しない。

- `--cache-dir DIR`: キャッシュの場所（既定: OSのユーザーキャッシュディレクトリの`lcm`。macOS `~/Library/Caches/lcm`、Linux `$XDG_CACHE_HOME/lcm`（なければ`~/.cache/lcm`）、Windows `%LOCALAPPDATA%\lcm\cache`）。環境が場所を決められなければ入力エラー`cache_dir_unknown`（10）。
- `--cache-max-size SIZE`: 上限（既定2GiB）。整数に`KiB`・`MiB`・`GiB`・`TiB`（省略でバイト）。超えたら最後に使った時刻の古いエントリから消す。書き方の誤りは終了10。
- `--no-cache`: キャッシュを読みも書きもしない（ディレクトリも作らない。`full`）。`--cache-dir`・`--cache-max-size`・`--cache-verify`とは併用できない（10）。
- `--cache-verify`（`verified`）: すべての翻訳単位でエンジンを動かし、キャッシュが返すはずだった結果と等しいことを確かめる。違えば`verification_mismatch`（終了31。スナップショットは保存も出力もしない）。キャッシュにない翻訳単位は通常どおり解析して置く。PRのゲートで使える。
- キャッシュするのは、エンジン呼び出しの結果の2つのstage。エンジンが書いた結果のバイト列を保存し、読み出すたびにチェックサムとスキーマ版を確かめ、通常の結果と同じに読み直す。値・可用性・解析診断は、キャッシュの有無で変わらない（NFR-008）。
  - `source`（構成を使わないファイル単位のS/P）: キーは（root相対パス、内容のSHA-256、エンジン版、式の版の集合、結果のスキーマ版）。
  - `effective`（翻訳単位とビルド構成のE/D）: 1段目のキーは（`--root`の絶対パス、コンパイルコマンドの`directory`の絶対パス、コマンドの引数（書かれたまま）、`--system-include`のディレクトリ、主ファイルのroot相対パスと内容のSHA-256、エンジン版、式の版の集合、結果のスキーマ版）。別の場所に置いたチェックアウトは再利用せず、解析し直す（結果にそのチェックアウトの絶対パスが入るため。推定はしない）。1段目の下に、結果ごとにエンジンの「読み取りの記録」（その翻訳単位でファイルシステムに問い合わせたすべてのパスと答え。内容のSHA-256、なし、ディレクトリ、実パス、ディレクトリの一覧。前処理に効く環境変数の値）を置き、記録のすべての問い合わせが今のファイルシステムで同じ答えになる結果だけを再利用する。探索パスの前の方にヘッダーが増えた、ヘッダーの内容が変わった、環境変数が変わった、はミス（`probe_changed`）になる。`__DATE__`・`__TIME__`・`__TIMESTAMP__`を使う翻訳単位は置かない（`uncacheable`）。
- `result.cache`（`--no-cache`ならnull。`--db`には保存しない）: `source`と`effective`のそれぞれに、`reused`（再利用した件数）、`reanalyzed`（解析し直した件数）、`misses`（`not_found`、`probe_changed`、`cache_corrupt`、`cache_stale`、`uncacheable`の件数。`reanalyzed`はその合計。`probe_changed`・`uncacheable`は`effective`だけ）。`--cache-verify`では、エンジンはすべての翻訳単位で動くが、件数はキャッシュを使うときと同じ（`reused`は、返すはずだった結果と等しいと確かめた件数）。`cache_corrupt`（artifactが壊れている・結果として読めない）と`cache_stale`（別のエンジン・式・スキーマの版の結果しかない）はキャッシュ運用の事情で、解析診断には出さない。
- キャッシュの読み書きができなければ`cache_error`（終了40）。
- キャッシュのディレクトリの下には、索引とファイルの配置の版のディレクトリ（`<cache-dir>/v2`）を作る。配置が変わると新しい名前になり、版の違う`lcm`が同じ`--cache-dir`を使っても互いのファイルに触らない（消す・作り直すことはしない）。
- `lcm cache info|verify|clean [--cache-dir DIR] [--cache-max-size SIZE]`（`result`は`schemas/cache.schema.json`。`directory`は自分の版のディレクトリ。ほかの版のディレクトリには触らない）: `info`はエントリ数・大きさの合計・上限、`verify`は全エントリのartifactを調べて壊れたものと参照されないartifactの数を出す（何も変更しない。壊れたものがあれば`status`は`partial`、終了コードは0）、`clean`は全エントリとartifactを消す。

### 2.10 CIでの使い方（ADR-045）

PRやマージリクエストで「そのPRが足した違反だけで落とす」流れの例を`examples/ci/`に置く。例は参考であり、このリポジトリのCIは`lcm-pr-gate.sh`だけを実行する（GitHub・GitLabのファイルは動かさない）。

| ファイル | 内容 |
|---|---|
| `examples/ci/lcm-pr-gate.sh` | POSIX shell。`lcm-pr-gate.sh BASE HEAD COMPILE_COMMANDS CONFIG DB SARIF_DIR`（環境変数`LCM_CACHE_DIR`があれば、2つの`lcm analyze`に`--cache-dir`として渡す）。解析するファイルは、どちらのモードでもcheckoutしたコミットで追跡している`*.c`（`--source-list`）。`COMPILE_COMMANDS`は構成を与えるだけで、空文字ならsource-only（headのビルドで作った`compile_commands.json`が、PRで足したファイルのエントリを持っていてもbaseの解析は失敗しない）。baseとheadを順にcheckoutして同じ`--db`へ（`--config CONFIG`を付けて）`lcm analyze`し、各封筒の`result.snapshot_id`を読んで`lcm gate --snapshot HEAD --base BASE --format sarif`を`SARIF_DIR/gate.sarif`へ、`lcm findings --snapshot HEAD --base BASE --config CONFIG --format sarif`を`SARIF_DIR/findings.sarif`へ書く（ディレクトリは作る）。終了コードは、どちらかが30なら30（新しい・悪化した違反、または`fail_on`の規則の新しいfindingあり）、どちらも0なら0（ADR-070） |
| `examples/ci/github-actions.yml` | リリースの`lcm`を版固定で取得、`SHA256SUMS`で検証、キャッシュの復元（`actions/cache`）、ビルド（置き場所だけ）、スクリプト、`github/codeql-action/upload-sarif` |
| `examples/ci/gitlab-ci.yml` | 同じ流れで、キャッシュはGitLabの`cache`、SARIFはジョブの成果物 |

流れ: (1) リリースの`lcm`を取得して`SHA256SUMS`で検証（ADR-042）、(2) プロジェクトをビルドして`compile_commands.json`を作る（利用者の手順。例では1行の置き場所）、(3) `lcm-pr-gate.sh`、(4) 二つのSARIFをCIの表示へ（GitHub Actionsは二つのアップロードに別の`category`、`lcm-gate`・`lcm-findings`を付ける。同じツールの二つのrunを一度にアップロードしないため。GitLabは二つとも`artifacts`に残す）。キャッシュ（ADR-056）: `LCM_CACHE_DIR`をCIのキャッシュ（GitHub Actionsは`actions/cache`、GitLabは`cache`）で保存・復元すると、baseの解析と前回までの実行が置いた結果を、headの解析が、変わらない翻訳単位について再利用する。`effective`のキーには`--root`とコンパイルコマンドの`directory`の絶対パスが入るので、実行ごとに同じ場所へチェックアウトする（どちらの例も同じ）。ゲートとfindingの設定（`lcm.toml`の`[[gate.rules]]`と`[rules]`の`banned_apis`・`fail_on`）は利用者のリポジトリに置く（`lcm.toml.example`）。`lcm findings`は`--base`の解析にも`--config`が要る（`banned_apis`が解析時の設定なので、スクリプトは二つの`lcm analyze`にも同じ`CONFIG`を渡す）。`lcm analyze`が失敗したとき、および`lcm gate`・`lcm findings`が0・30以外（10・32・40）で終わったときは、エラー封筒（§2.2）を標準エラーに出して終了コードを返し、そのコマンドのSARIFのファイルは残さない（SARIFでないファイルをCIの表示に渡さないため）。

### 2.11 `findings --db PATH [--snapshot ID] [--base ID] [--allow-incompatible] [--config PATH] [--format json|sarif|csv|html]`（ADR-070）

保存済みのスナップショット（既定はDBで最後のもの）のfinding（ADR-069）を一覧し、集計し、`lcm.toml`の`[rules]`の`fail_on`で判定する。解析は再実行しない。`result`は`schemas/findings.schema.json`。終了コードは、失敗に数えるfindingが1件以上なら30、なければ0。設定やオプションの誤りは10、版の不一致は32、DBの失敗は40。

- `fail_on`: `standard:rule_id`の配列（`lcm`・`clang`は登録された規則だけ。取り込んだ規格（§2.5.2）は、読むスナップショットの`evidence_inputs`のどれかが`sarif`でその規格なら、`rule_id`は照らさない。そうでない規格と重複は`invalid_config`、`rules.fail_on[i]`）。`--config`がなければ何も失敗に数えない。失敗に数えるのは、`suppression`がnullで、規則が`fail_on`にあり、`status`が`existing`でないfinding。
- `result`: `snapshot_id`、`base_snapshot_id`（`--base`がなければnull）、`fail_on`（設定の順。`--config`がなければ空）、`incompatibilities`、`counts`（構成ID・`standard`・`rule_id`・`severity`ごとの`findings`・`suppressed`・`failing`）、`unexamined`（構成ID・理由ごとの、findingを調べていないファイルの数）、`findings`。
- `findings`の各行は`path`、`build_profile_id`、`line`、`column`、`macro`、`rule`（`standard`・`edition`・`rule_id`）、`severity`、`entity_id`、`evidence_input`（取り込んだfindingの入力のID、ほかはnull）、`symbol`、`arm_names`、`message`、`suppression`（`reason`・`exclusion`、なければnull。取り込んだ結果のものは、`reason`が`justification`でnullのことがあり、`exclusion`はnull）、`status`、`failing`。順はパス、構成ID、行、列、規則、`message`で、ファイルごとに読んで書き出す。出力はバイト単位で決定的。
- `--base ID`: （パス、構成ID、規則、関数の名前（名前がnullの関数は`arm_names`、関数の外はnull）、`macro`、`message`）ごとにheadとbaseの件数を比べ、headが多ければそのキーのheadのfindingはすべて`new`、そうでなければ`existing`（ADR-070）。スキーマ版か、両方にある規則の`edition`が違えば`base_snapshot_mismatch`（`--allow-incompatible`で警告`incompatible_base`にする。§2.6と同じ）。
- `--format sarif`: 規則ごとに`rules`（`id`は`standard/rule_id`）、findingごとに`result`（`region.startLine`だけ、列なし）。失敗に数えるものの`level`は`error`、ほかは`severity`のまま。除外済みは`suppressions`（`kind: "external"`）、`--base`のときだけ`baselineState`（`new`・`unchanged`）。ほかは§2.7のSARIFと同じ。
- `--format csv`・`html`: §2.8・§2.8.1の規則で、列は`arm_names`、`build_profile_id`、`column`、`entity_id`、`evidence_input`、`failing`、`line`、`macro`、`message`、`path`、`rule_edition`、`rule_rule_id`、`rule_standard`、`severity`、`status`、`suppression_exclusion`、`suppression_reason`、`symbol`。`counts`・`unexamined`はCSVに出さず、HTMLでは行の表の後に`<table id="counts">`・`<table id="unexamined">`で出す。

### 2.12 `impact --db PATH [--snapshot ID] (--variable [FILE:]NAME | --function [FILE:]NAME) [--callers] [--config PATH] [--format json|csv|html]`、`impact --db PATH --base ID [--snapshot ID] [--allow-incompatible] …`（ADR-085、ADR-117、ADR-119）

保存済みのスナップショット（既定はDBで最後のもの）から、変数か関数一つの変更の影響範囲を、根拠とともに一覧にする。解析は再実行しない。`result`は`schemas/impact.schema.json`。

- `--variable`: その変数を参照する関数・初期化子。解析したファイルに定義のない変数も、`FILE:`なしの名前で引ける。
- `--function`: その関数を直接呼ぶ関数（`relation`が`caller`）と、その関数が`write`・`read_write`・`address`で使う変数を、`write`以外で使うほかの関数・初期化子（`relation`が`variable`）。名前は、アームごとの名前（`arm_names`）とClangの名前（`effective_name`）にも当たる。
- `FILE`はルート相対のパス。名前が2つ以上のファイルにあれば`ambiguous_entity`、どこにもなければ`unknown_entity`（どちらも終了10）。構成のないスナップショットは`build_profile_required`（終了10。`variables`も同じ。ADR-103）。
- `rows`の各行: `relation`、`build_profile_id`、`path`、`entity_id`・`symbol`（初期化子ならnull）、`module`（`--config`の`[[modules]]`。なければnull）、`variable`・`variable_path`（定義のあるファイル。解析したファイルになければnull）、`usages`（この行の関数・初期化子の使い方）、`uses`（この行の関数・初期化子が変数を使う所。下）、`changed_usages`（指定した関数の使い方）。`caller`の行の後ろの5つと、`--variable`の行の`changed_usages`はnull。順は構成ID、`relation`、変数、パス、関数。
- `uses`（ADR-109）: 見るべき行の一覧。1件は`path`、`line`、`usage`、`macro`で、パス、行、使い方、マクロ名の順。位置の決め方は§2.5.10の`positions`と同じ。`macro`がnullでない行には、変数の名前でなくそのマクロの名前が書かれている（名前で検索しても見つからない）。`--function`では、影響を受ける側の位置だけを出す。指定した関数の側の行は、その変数を`--variable`で引く。行は解析した時のソースのものなので、ソースを変えたら解析し直す。
- `uncompiled`: 指定した名前か、置換リストをたどるとその名前に着くマクロが、どの構成でもコンパイラが見なかった所に書かれた場所（§2.5.10の`result.files[].uncompiled`。ADR-102、ADR-114）。`path`、`line`、`entity_id`・`symbol`（含む関数。関数の外ならnull）、`macro`（そこに書かれたマクロの名前。nullでなければ、その記録は名前そのものではない。§2.5.10）、`module`を持ち、パス、行の順。同じ行に名前とマクロの両方があれば、別の件になる。名前の一致で、使用とは限らないので、`rows`・`counts`に入れない。同じ名前の定義（変数なら変数、関数なら関数）を自分で持つほかのファイルの記録は除く。解析していないファイルの中は出ないので、変更の影響を調べるときは、`analyze`に`--source-list`で`git ls-files '*.c'`の一覧を渡す（§2.5）。
- `counts`: 構成ごとの、行に現れる異なる関数・ファイル・モジュールの数と、`incomplete_translation_units`（その構成の`limits`の`incomplete_translation_unit`の数）。これが0でなければ、ほかの数は見つかった分で、全部とは限らない（ADR-106）。
- `limits`: 行に出ていないものがあり得る理由。空なら、解析した範囲では見落としの原因が見つかっていない。`incomplete_translation_unit`（解析が完全でない翻訳単位`path`）、`ambiguous_name`（定義が2つ以上あって参照先が決まらない`symbol`）、`address_taken`（`path`の`symbol`が`variable`のアドレスを取る。その先は追わない）、`copied_variable`（翻訳単位ごとに別の実体になる変数）、`called_through_pointer`（`path`が関数`symbol`を値として使う。`entity_id`はポインタで呼ばれ得るその関数）。
- 変数を通したつながりは1段だけ。呼び出し元を上までたどるには`--callers`（下）。
- `callers`（ADR-117）: `--callers`がなければnull。あれば、始まりの関数（`--variable`なら`rows`の関数、`--function`ならその関数）から、構成ごとに直接の呼び出しを新しい関数がなくなるまで呼び出し元へたどった関数を、始まりを含めて構成ごとに1件ずつ持つ。1件は`build_profile_id`、`path`、`entity_id`、`symbol`、`module`、`step`（始まりからの最も少ない段数。始まりは0）、`callers`（直接呼ぶ関数の`path`・`entity_id`・`symbol`。パス、関数の順）、`uncompiled_files`（この関数の名前か、それに着くマクロが、コンパイラの見なかった所に書かれているファイル。`lcm variables`の同じ名前の列と同じ意味）。順は構成ID、`step`、パス、関数。再帰は同じ関数を二度たどらないことで止まる。経路は並べない。このとき`limits`の`called_through_pointer`と`ambiguous_name`は、たどった関数すべてについて出る。`callers`が空でも入口とは限らない。理由がなければ、解析した範囲では呼ぶ関数がないと言えるだけである。`rows`・`counts`・`uncompiled`は変わらない。
- `--format csv`・`html`: §2.8・§2.8.1の規則で、列は`build_profile_id`、`changed_entity`、`changed_entity_id`、`changed_path`、`changed_symbol`、`changed_usages`、`entity_id`、`module`、`path`、`relation`、`sides`、`symbol`、`usages`、`uses`、`variable`、`variable_path`（配列はJSONテキスト。HTMLの`uses`は1件1行で、`PATH:LINE: USAGE`の後に、`macro`があれば`(MACRO)`）。`limits`はCSVではstderrの警告、HTMLでは`<table id="limits">`、`uncompiled`はCSVではstderrの警告に件数だけ、HTMLでは行の表の次の`<table id="uncompiled">`（`macro`があれば、行番号の後に`(MACRO)`）、`counts`はHTMLの`<table id="counts">`だけに出す。`--callers`を付けたHTMLには`<table id="callers">`（構成、`step`、関数、呼ぶ関数、ほかにも呼ぶ所があり得る理由）が加わる。CSVは行の種類が一つだけなので、`--callers`と`--format csv`は併用できない（`conflicting_options`、終了10）。
- `--base ID`（ADR-119）: `--variable`・`--function`の代わりに指定する（併用は`conflicting_options`）。`--base`は変更前、`--snapshot`は変更後（省けば最後に公開したもの）。解析は再実行しない。版が違えば`base_snapshot_mismatch`（終了32）で、`--allow-incompatible`なら警告を付けて比べる。共通の構成がなければ`base_snapshot_mismatch`。影響があっても終了0。
  - `base_snapshot_id`、`changes`（変わった関数と変数: `entity`、`path`、`line`、`entity_id`、`base_entity_id`、`symbol`、`module`、`how`（`added`・`removed`・`written`・`compiled`）、`build_profile_ids`）、`unfollowed`（影響を求められない、関数の外の変更: `side`、`path`、`start_line`、`end_line`、`kind`（`macro`・`record`・`enum`・`other`）、`symbol`）。`--base`がなければ、この三つはnull。
  - `rows`は、変わったもの一つごとの`--function`・`--variable`の行を、両方のスナップショットから求めて合わせたもので、変更後にある関数・初期化子だけを出す。`changed`（`entity`・`path`・`entity_id`・`symbol`）と`sides`（`base`・`head`）が付く。両側にあれば、事実は変更後のもの。`--base`がなければ`changed`と`sides`はnull。
  - `limits`と`uncompiled`の`side`は、その記録のあるスナップショット（`--base`がなければnull）。`limits`の理由に`profile_in_one_snapshot`（片方にしかない構成は比べない）が加わる。
  - `--callers`の始まりは、変わった関数のうち変更後にあるもの。
  - `counts`は両方のスナップショットにある構成だけ（片方だけの構成は比べないので、`limits`に出る）。
  - CSVは`rows`だけで、`changes`と`unfollowed`の件数はstderrの警告。HTMLは、変わったもの（`<table id="changes">`）、影響、調べられなかった変更（`<table id="unfollowed">`）の順。

### 2.13 `variables --db PATH [--snapshot ID] [--base ID [--allow-incompatible]] [--config PATH] [--kind KIND]... [--format json|csv|html]`（ADR-086）

保存済みのスナップショット（既定はDBで最後のもの）のファイルスコープの変数を、減らすのに要る作業の種類で重なりなく分ける。解析は再実行しない。`result`は`schemas/variables.schema.json`。総合点は出さない。

分類は候補であり、変えて安全であることの証明ではない。アセンブリ、リンカスクリプト、解析していない構成からの使用は、分類に入らない。解析したファイルの中で、どの構成でもコンパイラが見なかった所に、名前か、その名前に着くマクロが書かれていれば、`uncompiled_files`にファイルが出る。`never_read`・`unreferenced`などは解析した範囲のことなので、`declared_files`にヘッダーがあれば、解析していない利用者が使い得る。消す前に、公開しているヘッダーかどうかを確かめる（`lcm`は公開かどうかを判断しない）。

- `rows`: 変数一つにつき1行。定義のファイルをコンパイルしたすべての構成の参照の和で決める。`kind`は次の表の上から見て最初に当たったもの一つ。「書く」は`write`・`read_write`の参照。

| `kind` | 条件 | 要る作業 |
|---|---|---|
| `constant` | すべての構成で`const` | なし |
| `multiple_writer_files` | 書くファイルが2つ以上（どの参照も同じ実体と決まるとき） | 持ち主を決める設計の見直し |
| `undetermined` | `reasons`のどれかがある | 理由を取り除いて解析し直すか、人が確かめる |
| `unreferenced` | 参照がない | 消す候補 |
| `never_written` | 書く参照と`address`がなく、`volatile`でない | `const`を付ける候補 |
| `never_read` | 参照がすべて`write`で、`volatile`でない | 書き込みごと消す候補 |
| `single_function` | 参照がすべて同じ一つの関数にあり、初期化子からの参照がない | 関数の中へ移す候補 |
| `file_private` | すべての構成で内部リンケージ | なし（すでにファイルに閉じている） |
| `single_file` | 参照が一つのファイルだけ | そのファイルへ移して`static`にする候補 |
| `single_writer_file` | 書くファイルが一つで、`address`がない | 読む側を関数経由にする候補 |
| `writer_unknown` | 残り | 誰が書くかを人が確かめる |

- `reasons`: `undetermined`では`incomplete_symbol_references`（解析が完全でない翻訳単位があり、参照か性質を見落とし得る）、`ambiguous_definition`（定義が2つ以上あって決まらない参照がある）、`kept`（属性`used`・`retain`・`weak`で外から使われ得る）、`copied`（翻訳単位ごとに別の実体）、`translation_unit_dependent`（性質が、ヘッダーを読む翻訳単位で違う）のうち当たったものすべて。`writer_unknown`では`address`（アドレスを渡した先が書き得る）、`volatile_without_write`（名前で書く所のない`volatile`）。ほかでは空。
- `isr_shared`: 割り込みハンドラ（ADR-068。`[embedded]`の`isr_names`は解析のときに渡す）から呼び出しをたどって着く関数と、そうでない側の関数の両方からの参照が見つかり、`const`でなければtrue。見えない呼び出し（関数ポインタなど）で割り込みからだけ呼ばれる関数を、通常の側と数えることはあり得る。ハンドラが見つからない構成だけのとき、または見落としがあり得てtrueと決まらないときはnull。
- `isr_limits`: `isr_shared`がnullになり得る理由を、構成ごとに1回だけ持つ（行ごとには出さない。一つの構成の理由はほとんどの行に同じように効く）。1件は`build_profile_id`、`reason`、`path`、`entity_id`、`symbol`（当たらないキーはnull）。順は構成、理由、パス、関数。一つもない構成は、見落としの原因が見つかっていない。

| `reason` | 意味 | 当たるもの |
|---|---|---|
| `no_interrupt_handler` | 割り込みハンドラが見つからない。この構成は判定に使わない。同じ構成に`undecided_handler`・`incomplete_translation_unit`があれば、ハンドラはそこにあって決まらないか読めていないことがある | なし |
| `indirect_call` | 割り込みの側の関数に、呼び先の分からない呼び出しがある | 関数（`path`・`entity_id`・`symbol`） |
| `ambiguous_call` | 割り込みの側の関数に、定義が2つ以上あって呼び先の決まらない呼び出しがある | 関数 |
| `undecided_handler` | ハンドラかどうかが決まらない関数があり得る | ファイル（`path`） |
| `incomplete_translation_unit` | 解析が完全でない翻訳単位がある | ファイル（使えないエントリではデータベースの`file`の文字列） |

  行ごとの事情（`ambiguous_definition`・`copied`の変数など）でnullになるものは、ここではなく行の`kind`と`reasons`で分かる。
- `group`: 参照のあるファイルの集合が同じ変数の組のID。参照がないか、`kind`が`constant`・`file_private`なら（直す作業がないので）null。`groups`に、組ごとのファイルの一覧（`files`）、変数の数（`variables`）、`kind`ごとの数（`kinds`）、変数の一覧（`members`。`path`・`symbol`・`kind`をパスと名前の順）を、変数の多い順に持つ。組から変数名へは`members`で進む。
- ほかのキー: `path`、`line`、`entity_id`、`symbol`、`module`（`--config`の`[[modules]]`。なければnull）、`internal_linkage`（構成で違えばnull）、`volatile`（どれかの構成で付けばtrue）、`macro`（変数の名前を作るマクロ。§2.5.10の`macro`のうち構成の順で最初のnullでないもの。なければnull。nullでない変数は一つずつ`static`にしたり消したりできず、直す場所はマクロである。`kind`は変わらない）、`writer_files`、`files`、`declared_files`（ADR-105。変数の、定義でない`extern`宣言が書かれたファイル。§2.5.10の`variable_declarations`の構成の和で、パスの順。ヘッダーも`.c`も入る。`kind`・`files`・`group`には使わない。内部リンケージの変数では空。どの定義のものか決まらない宣言（宣言を読んだ翻訳単位に定義がなく、構成に同じ名前の定義が2つ以上ある）が、一覧にないファイルに一つでもあればnullで、`static`にすると残った`extern`とぶつかり得る。どの構成もコンパイルしない所の宣言は、ここでなく`uncompiled_files`に出る）、`uncompiled_files`（どの構成でもコンパイラが見なかった所に、変数の名前か、その名前に着くマクロが書かれたファイル。§2.12の`uncompiled`と同じ記録で、使用とは限らず、`kind`・`files`・`group`には使わない）、`function_count`、`status`、`base_kind`。順は、書くファイルの数、参照のあるファイルの数、関数の数の多い順、次にパスと名前。
- `counts`: 全体（`level`が`repository`）と、`--config`に`[[modules]]`があればモジュールごと（`module`。どのモジュールにも属さない変数は`module`がnull）の、`kind`ごとの変数の数と、そのうち`isr_shared`がtrueの数。0の`kind`は出さない。
- `external_names`: 定義の見つからない構成が一つでもある名前の数。その構成の参照は`rows`に入らない。
- `build_profile_ids`: 解析した構成。
- `--kind`（繰り返せる）は`rows`だけを絞る。`counts`・`groups`・`removed`は全体のまま。
- `--base ID`: 変数を（パス、名前）で対応させ、`status`を`new`・`changed`（`kind`が違う。`base_kind`にbaseのもの）・`existing`とし、`counts`にbaseの数（`base_variables`・`base_isr_shared`）、`removed`になくなった変数を持つ。スキーマ版か`VARIABLE_*`の3指標の式の版が違うときの扱いは`lcm compare`（§2.6）と同じ。判定で落とす機能はなく、増やさない検査は`lcm gate`で行う。
- `--format csv`・`html`: §2.8・§2.8.1の規則で、列は`base_kind`、`declared_files`、`entity_id`、`files`、`function_count`、`group`、`internal_linkage`、`isr_shared`、`kind`、`line`、`macro`、`module`、`path`、`reasons`、`status`、`symbol`、`uncompiled_files`、`volatile`、`writer_files`（配列はJSONテキスト）。`declared_files`のnull（決まらない）は空のフィールド・空のセル、空の配列（宣言がない）は`[]`。CSVは変数の行だけ。HTMLは`<table id="counts">`、`<table id="groups">`（`kinds`と`members`は1件1行）、見出し`Variables`の付いた変数の`<table id="rows">`、`--base`があれば`<table id="removed">`、`<table id="isr_limits">`の順。

### 2.14 `layout --db PATH --base ID --head ID [--type [FILE:]NAME]... [--config PATH] [--allow-incompatible] [--format json|csv|html]`（ADR-107）

保存済みの二つのスナップショットで、名前のある`struct`・`union`の配置が変わったかを調べる。不揮発メモリーに構造体をそのまま書くファームウェアで、前の版が書いたデータを次の版が読めなくなる変化を見つけるためのもの。`--base`は直前のコミットではなく、**製品に入っている版**にする。直前とだけ比べると、一度通した変更が次から見えなくなる。解析は再実行しない。`result`は`schemas/layout.schema.json`。**「互換である」とは言わない。**

- 調べる型: `--config`があればその`[persistent]`の`types`、`--type`（繰り返せる。`--config`とは併用できず`conflicting_options`）があればそれ、どちらもなければ名前のある定義の全部。名前は、タグ、`aliases`、`typedef_names`（§2.5.4。その構成のClangが読んだ、定義と同じ宣言の`typedef`の名前）のどれか。別の宣言で付けた`typedef`（`typedef struct foo foo_t;`）はたどらないので、タグで指定する。`FILE`はルート相対のパス。比べる構成の一つで、片側に当たる定義が2つ以上あれば`ambiguous_entity`、baseにもheadにもなければ`unknown_entity`（どちらも終了10）。`unknown_entity`は、見つからない名前を指定の順に全部、一度に返す（`details.names`と`message`）。
- 構成はIDで対応させる。共通の構成が一つもなければ`no_common_build_profile`（終了10）で、`--compile-commands NAME=PATH`の`NAME`を揃えて解析し直す。**比べるのは両側にある構成だけ**で、行も`same`の件数もその分だけ。片方にだけある構成は`base_only_build_profile_ids`・`head_only_build_profile_ids`に出し、`diagnostics`の警告`build_profile_not_compared`（CSVはstderr、HTMLは警告の一覧）にIDを書く。型がなくなったのではなく、比べていない。比べない構成の型は、判定にも数えない。
- 版の間の定義は、タグ・`aliases`・`typedef_names`のどれかが一つでも同じなら同じ型。定義のファイルや行は変わってよい。名前だけで一対一に決まらなければ同じファイルのもの同士で対応させ、それでも決まらないものは`undecided`（`reason`は`ambiguous_name`）。
- 比べるもの: 中に値で含む`struct`・`union`をたどって平らにした末端の並び。末端は、名前の道筋（`in.x`。配列の中は`items[].x`。匿名の入れ子は道筋に入れない）、型の先頭からのビット位置、ビット幅、配列の長さと間隔、`kind`を持つ。名前のないビットフィールドは詰め物なので比べない。ポインタの先はたどらない。
  - 型の名前は比べない。`int`と`long`、typedefの名前の違いは、幅と`kind`が同じなら違いではない（`other`は`spelling`も比べる）。
  - headに同じ道筋がなく、同じ位置・幅・配列・`kind`の末端がbaseにない道筋で一つだけあり、逆も一つだけなら改名とする。
  - `enum`の末端は、定数の名前と値、型の符号も比べる。定数の改名は、値が同じで名前だけが違う一組。
  - 中の定義を読めないmemberは、両側ともそのmember全体を一つの末端として比べる。
- `status`:

| `status` | 意味 |
|---|---|
| `same` | 違いがない |
| `renamed` | 改名だけ。意味が変わることはあり得る |
| `extended` | baseの末端と定数が全部そのままか改名で残り、足されたものがあるか、全体が大きくなった。足された所（詰め物だった所を含む）に、前の版のデータで何が入っているかは決まらない |
| `changed` | baseの末端か定数に、なくなったもの、位置・幅・配列・`kind`・値の変わったものがある。`byte_order`の違い、全体が小さくなったことも |
| `added`・`removed` | 両側にある構成で、片側のスナップショットだけがその型を持つ（もう片側のその構成がコンパイルしていないことも） |
| `undecided` | 上の違いは見つからないが、確かめられない所がある |

- 封筒の`status`は、他のコマンドと同じ規則（§2.2、ADR-006）で、`undecided`の行があり、その`reason`が利用不可の事実（配置か中の定義の`unavailable_reason`。`not_applicable`と`missing_build_profile`を除く）か`unknown_target`なら`partial`。`ambiguous_name`は書き方で決まるので数えない。終了コードは変えない（`--config`なしは0、ありは判定のとおり）。
- `undecided`の`reason`: 配置か中の定義の`unavailable_reason`、中の定義が解析したファイルの外などで分からなければ`unknown_target`、対応する型が決まらなければ`ambiguous_name`。確かめられないことを`same`と言わない。
- `result`: `base_snapshot_id`、`head_snapshot_id`、`evaluated_on`、`failing`、`incompatibilities`、`base_only_build_profile_ids`・`head_only_build_profile_ids`（ID順）、`same`、`types`。`types`の1件は型と構成の組で、`name`（タグ、なければ最初の別名）、`build_profile_id`、`status`、`reason`、`base`・`head`（`path`、`line`、`size_bytes`、`byte_order`。その側にない型はnull）、`differences`（道筋、`change`の順）。順は名前、ファイル、構成ID。
- `differences`の1件は`path`、`change`（`added`・`removed`・`moved`・`resized`・`retyped`・`array`・`renamed`・`value`）、`base`・`head`（`offset_bits`、`size_bits`（配列は要素の幅）、`array`（外側から`length`と`stride_bits`）、`kind`、`spelling`、`constant`・`value`（`enum`の定数の違いのときだけ）。その側にないものはnull）。
- `types`の1件は`exception`（適用した除外の`reason`と`expires`。なければnull）も持つ。
- `same`は、`types`に出したかにかかわらず、`same`の（型、構成）の数。`--type`も`--config`もなければ`same`の型は`types`に出さず、あれば行にも出る。比べる構成のどれもコンパイルしていない型は**報告しない**。`--type`か`types`で指定したその型は、`build_profile_id`がnullの`undecided`一行になる。片側だけの構成でコンパイルされていれば、`reason`は`missing_build_profile`。
- 名前のない定義（その構成でタグも`aliases`も`typedef_names`もない定義）は、それを値で含む型の中でだけ比べる。名前のある型に値で含まれない名前のない定義が、比べる構成のどれかでコンパイルされていれば、警告`unnamed_record_not_compared`を出す。一つの定義につき1件で、baseとheadは**別々に数え**、`message`に両方の件数を書く（`diagnostics`の形は固定で`details`を持たない）。`--type`・`--config`で型を指定したときは出さない。
- 名前が「分からない」定義は、タグがなく、`aliases`がnullで、その構成の配置が利用不可（`typedef_names`がnull）の定義。片方の版だけヘッダーが足りないときに起こる（ADR-112）。片側にしかない型が`aliases`か`typedef_names`の名前を持ち、もう片側のその構成に名前が分からない定義があれば、`added`・`removed`ではなく`undecided`にする（その定義がその型かもしれない）。`reason`は、名前が分からない定義の配置の`unavailable_reason`（同じファイルのもの、なければパスと位置の順で最初のもの）。タグだけの型は`added`・`removed`のまま。全部を比べるときは、名前が分からない定義の件数も`unnamed_record_not_compared`の`message`に、名前のない定義とは分けてbaseとheadで別々に書き、一つでもあれば封筒の`status`は`partial`。
- スキーマ版が違えば`base_snapshot_mismatch`（終了32）。`--allow-incompatible`で、`diagnostics`の警告`incompatible_base`を付けて比べる（§2.6と同じ。metricは比べないので、式の版は見ない）。構成のないスナップショットは`build_profile_required`（終了10）。
- `--config`がなければ、違いがあっても終了コードは0で、`evaluated_on`と`failing`はnull。

`--config PATH`（`lcm.toml.example`）は、保存データの型の配置が変わったらCIで止めるためのもの:

- `[persistent]`の`types`: `--type`と同じ`[FILE:]NAME`の配列で、同じ規則で当てる（baseにもheadにもなければ`unknown_entity`、定義が重なれば`ambiguous_entity`）。別の書き方の二つが同じ型を選んでも、行は一度だけ。`types`がないか空なら`invalid_config`（`details.key`は`persistent.types`）。保存される型は推測しない。
- `[[persistent.exceptions]]`: `type`（`[FILE:]NAME`。行のbaseかheadの定義のタグか`typedef`名に当て、その型の全構成に当たる）、`reason`（必須、空白だけは不可）、`expires`（必須、`YYYY-MM-DD`の文字列、UTC）。同じ`type`の文字列を二度書くのも、`types`の重複も`invalid_config`。一つの行に複数の除外が当たれば、設定の先頭を適用する。
- `extended`・`changed`・`removed`・`undecided`の行で、除外が当たらないものを`failing`に数え、1件以上なら終了コード30。`same`・`renamed`・`added`は数えない。
- 除外は`expires`の日（UTC）まで適用し、翌日からは適用せず警告`layout_exception_expired`を出す。期限内でどの行にも適用しなかった除外は警告`layout_exception_unused`。警告は`diagnostics`に設定の順で出る（CSV・HTMLの扱いは§2.8・§2.8.1）。判定の日付は`evaluated_on`。
- `lcm gate`は数値の指標と上限の検査で、型の配置は扱わない。
- 行の`name`は、タグ、なければ`aliases`の最初、それもなければ、その行の構成の配置の`typedef_names`の最初（headの定義を先に見て、空でない最初のもの）。`base`・`head`は、その構成の`typedef_names`（利用不可ならnull）も持つ。
- `--format csv`・`html`: §2.8・§2.8.1の規則で、違い一つにつき1行（違いのない型は1行）。列は`base_byte_order`、`base_line`、`base_path`、`base_size_bytes`、`base_typedef_names`、`build_profile_id`、`difference_base_array`、`difference_base_constant`、`difference_base_kind`、`difference_base_offset_bits`、`difference_base_size_bits`、`difference_base_spelling`、`difference_base_value`、`difference_change`、`difference_head_array`、`difference_head_constant`、`difference_head_kind`、`difference_head_offset_bits`、`difference_head_size_bits`、`difference_head_spelling`、`difference_head_value`、`difference_path`、`exception_expires`、`exception_reason`、`head_byte_order`、`head_line`、`head_path`、`head_size_bytes`、`head_typedef_names`、`name`、`reason`、`status`（配列はJSONテキスト）。HTMLの要約は、`--config`があれば`evaluated_on`と`failing`も持つ。
- **限界**: 配置はClangの計算で、実際のコンパイラとの一致は確かめない（ADR-080）。製品のビルドのコマンドをそのまま渡す（ARMのベアメタル用GCCのenumの大きさは`lcm`が合わせる。`-fshort-enums`を足したりClangのコマンドに書き換えたりしない）。型の外で決まる配列の要素の数（登録のマクロなど）と、製品が持つ版の番号は見ない。値の意味（単位など）、`#define`の定数の値、手で組み立てたバイト列、圧縮や暗号化は見えない。

## 3. Skill

`.github/skills/legacy-c-metrics/SKILL.md`に、エージェント向けの手順（解析、差分解析、カタログ参照、partialの読み方）を記載する。

- Skill内のコマンド例はコードブロックとして機械抽出できる形式で書く
- CIはSkillのコマンド例をfixtureに対して実行し、終了コードと封筒スキーマを検証する
- Skillと`lcm --help`の内容が食い違う変更はCIで失敗させる

## 4. 拡張境界

- 1.0の拡張は、カタログに定義してコンパイル時に登録するbuilt-in実装に限る（ADR-088）。動的ロード、外部プロセスplugin、任意コード評価、利用者が式を書くderived metricはない。
- 外部の入力は、`--stack-usage`・`--coverage`（§2.5.1、§2.5.3）と`--sarif`（§2.5.2）のファイルで取り込む。外部ツールは起動しない。

| 事象 | 扱い |
|---|---|
| 未知metric ID | 終了コード10 |
| 版の違うスナップショット同士の比較（`compare`・`gate --base`・`findings --base`・`variables --base`・`layout`） | `base_snapshot_mismatch`、終了コード32（`--allow-incompatible`で実行） |
| このツールと違うスキーマ版の`--db` | `storage_error`、終了コード40 |
| エンジンの結果の版が違う | 終了コード20。部分的に採用しない |

## 5. 非対象

- MCP server、remote実行、LLM API呼び出し
- 1.0での任意native plugin読み込み

## 6. 検証

- 封筒・終了コードのcontract testをWindows/Linux/macOSのCIで実行する
- partial結果を`status=complete`として出力しないことをfixtureで検証する
- Skillのコマンド例をCIで実行する
