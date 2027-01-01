# lcm 利用の手引き

`lcm` は、C のソースコードのメトリクスを調べるコマンドです。この手引きは、配布されている実行ファイルを使う人に向けて、入れる・使い始める・上げる・消す・困ったときに調べる・報告する方法をまとめます。版は 0.6.0 を例にしています。

**0.x は技術プレビューです。** 直した内容は次の版にだけ入ります。不具合の報告は [GitHub Issues](https://github.com/tya5/legacy-c-metrics/issues) へお願いします。

## 1. 入れる

[GitHub Releases](https://github.com/tya5/legacy-c-metrics/releases) から、使う環境の実行ファイルと `SHA256SUMS` を同じディレクトリに保存します。Clang は実行ファイルに入っているので、別に入れる必要はありません。

| 環境 | ファイル |
|---|---|
| Linux x86_64 | `lcm-0.6.0-linux-x86_64` |
| macOS arm64（Apple シリコン） | `lcm-0.6.0-macos-arm64` |
| macOS x86_64（Intel） | `lcm-0.6.0-macos-x86_64` |
| Windows x86_64 | `lcm-0.6.0-windows-x86_64.exe` |

### チェックサムを確かめる

macOS（`OK` と出れば、保存したファイルは配布されたものと同じです）:

```sh
shasum -a 256 -c SHA256SUMS --ignore-missing
```

Linux:

```sh
sha256sum -c SHA256SUMS --ignore-missing
```

Windows（PowerShell）。表示された値を、`SHA256SUMS` の同じファイル名の行と見比べます（大文字・小文字の違いは無視します）:

```powershell
Get-FileHash .\lcm-0.6.0-windows-x86_64.exe -Algorithm SHA256
```

### 起動できるようにする

macOS と Linux では実行の権限を付け、名前を `lcm` にして、`PATH` の通ったディレクトリへ置きます。次は macOS arm64 で `~/bin` に置く例です。

```sh
chmod +x lcm-0.6.0-macos-arm64
mkdir -p ~/bin
mv lcm-0.6.0-macos-arm64 ~/bin/lcm
~/bin/lcm --version
```

`~/bin` が `PATH` になければ、シェルの設定に足してください。以下の例は `lcm` だけで起動できるものとして書きます。Windows では、ファイル名を `lcm.exe` に変えて、`PATH` の通ったディレクトリへ置きます。

### 署名していない実行ファイルについて

配布する実行ファイルには、コード署名も公証もしていません。そのため、ブラウザで保存したファイルは初回の起動で止められることがあります。先にチェックサムを確かめてから、許可してください。

- macOS: 一度起動してから、「システム設定」の「プライバシーとセキュリティ」で実行を許可します。または、次のコマンドで「インターネットから保存した」という印を外します（印がないときはエラーが出ますが、そのまま起動できます）。

  ```sh
  xattr -d com.apple.quarantine ~/bin/lcm
  ```

- Windows: SmartScreen の確認が出ることがあります。「詳細情報」から実行を選びます。

## 2. 最初の解析

コンパイラのオプションを書いた `compile_commands.json`（CMake などが出力します）があるプロジェクトでは、プロジェクトのディレクトリで次を実行します。

```sh
lcm analyze --compile-commands build/compile_commands.json --db lcm.sqlite --summary
lcm report --db lcm.sqlite --group-by function --metric E_COMPLEXITY,S_COMPLEXITY --format html > report.html
```

`--db` は結果を保存するファイルです。`--summary` は画面の出力を件数だけにします（`--db` と一緒にだけ使えます）。`compile_commands.json` がなくても、`lcm analyze src/app.c` のようにファイルを指定すれば解析できます。この場合は、書かれたままのソースから分かる値だけになります。

次に何を調べるかは、[困りごとから選ぶガイド](guides/README.md)で選べます。`compile_commands.json` の作り方と、足りないヘッダーの直し方は [解析の準備](guides/build-inputs.md) にあります。

解析を速くするために、結果の一部をホームの下のキャッシュに保存します（場所は [4](#4-消す)）。作りたくなければ `--no-cache`、場所を変えるなら `--cache-dir DIR` を付けます。

出る指標の一覧は `lcm catalog`、ほかのコマンドは `lcm --help` で確かめられます。出力の形式は [`agent-integration.md`](agent-integration.md) にあります。

## 3. 上げる

新しい版の実行ファイルを、1 と同じ手順で置き換えます。先に、その版の[リリースノート](https://github.com/tya5/legacy-c-metrics/releases)を読んでください。

- **データベース**: 1.0 より前は、古い版で作った `--db` のファイルを新しい版で開けないことがあります。この場合は終了コード 40 で止まり、ファイルは変わりません（`the database schema version is ...` と出ます）。`--db` に新しいファイル名を指定して、解析し直してください。
- **比較の基準**: `compare` や `gate --base` で比べていた変更前の結果も、作り直します。変更前のソースを取り出して新しい版で解析し、次に今のソースを同じ新しいファイルへ解析します。
- **JSON を読むプログラム**: スナップショットのスキーマの版が変わることがあります。新しい版の [`schemas/`](https://github.com/tya5/legacy-c-metrics/tree/main/schemas) に合わせてください。
- **キャッシュ**: 操作は要りません。必要なものは最初の解析で作り直されます。

## 4. 消す

消すものは 3 つです。

1. **キャッシュ**: 解析を速くするために、`lcm` が自動で保存するものです。実行ファイルを消す前に、次を実行します。

   ```sh
   lcm cache info     # 場所（directory）と大きさを表示する
   lcm cache clean    # 中身を消す
   ```

   `clean` のあともディレクトリは残ります。古い版の分も含めてすべて消すときは、次のディレクトリを削除します。`--cache-dir` で場所を指定していた場合は、その場所です。

   | 環境 | 場所 |
   |---|---|
   | macOS | `~/Library/Caches/lcm` |
   | Linux | `$XDG_CACHE_HOME/lcm`（設定がなければ `~/.cache/lcm`） |
   | Windows | `%LOCALAPPDATA%\lcm\cache` |

2. **実行ファイル**: 置いた `lcm`（Windows では `lcm.exe`）を削除します。
3. **自分で作ったファイル**: `--db` に指定した SQLite ファイル、保存した JSON・CSV・HTML、書いた `lcm.toml` です。`lcm` はこれらを自動では消しません。

## 5. 困ったとき

### まず見るところ

`lcm` は結果を JSON で標準出力に出します。最初に次の 3 つを見てください。

- **終了コード**（直前のコマンドの結果。macOS・Linux は `echo $?`、PowerShell は `$LASTEXITCODE`）
- **`status`**: `complete`、`partial`、`error` のどれか
- **`diagnostics`** と **`error`** の `code` と `message`。`--summary` を付けると、`diagnostics` は種類ごとの件数と最初の一つ（`first`）になります。全部の内容は、付けずに実行して確かめます。

### 終了コード

各コードの正式な定義と `error.code` の一覧は [`agent-integration.md` の終了コード](agent-integration.md#23-終了コード) にあります。

| コード | 起きたこと | すること |
|---|---|---|
| 0 | 成功。ただし `partial` のこともあります | `status` も確かめます |
| 10 | 指定や入力の誤り（ファイルがない、オプションの誤りなど） | `message` の内容を直します |
| 20 | ファイルを解析できなかった | `message` のファイルを確かめます。直らなければ報告してください |
| 30 | `gate`・`findings` の検査に違反した、または `--require-complete` で足りない値があった | 違反を直すか、下の「`partial` のとき」を直します |
| 31 | `--cache-verify` で、キャッシュと解析し直した結果が違った | 報告してください |
| 32 | 比べる 2 つの結果の版が合わない | 両方を同じ版の `lcm` で解析し直します |
| 40 | 保存や出力ができなかった、または解析用のプロセスを動かせなかった（`engine_error`） | `--db` の場所と権限、空き容量を確かめます。古い版のファイルなら 3 を見てください。`cache_error` なら `--no-cache` を付けます。`engine_error` は、実行できるプログラムの制限で `lcm` が `lcm` 自身を起動できないときにも出ます。心当たりがなければ、`message` を添えて報告してください |

### `partial` のとき

`partial` は、一部の値を出せなかったという意味です。出せた値はそのまま使えます。出せなかった値は 0 にはならず、理由（`unavailable_reason`）が付きます。何が `partial` にしたかは `--summary` の `incomplete`（理由ごとの件数）で、見つからなかったヘッダーの名前は `missing_headers` で分かります。

直せる理由と、することは次のとおりです。

| 理由 | 意味 | すること |
|---|---|---|
| `missing_header` | `#include` したヘッダーが見つからない | `--summary` の `missing_headers` にヘッダー名が出ます。`compile_commands.json` の `-I` を確かめるか、`--system-include DIR` を足します（下を参照） |
| `missing_build_profile` | そのファイルのコンパイルの指定がない | `compile_commands.json` を作り直すか、`--compile-commands` を指定します。どの構成でもビルドしないファイルなら、そのままで構いません（これだけでは `partial` になりません） |
| `unsupported_compiler_flag` | Clang が知らないコンパイルオプションがある | `message` に出たオプションを除いた `compile_commands.json` を作ります |
| `frontend_error` | Clang が解析に失敗した | `diagnostics` のエラーを直します。多くはヘッダーやマクロの指定の不足です |
| `incomplete_translation_unit` | ほかの翻訳単位の解析が完全でないので、マクロやincludeの値を決められない（失敗したのはこのファイルではない） | `--summary` の `incomplete_translation_units` に数と最初のファイルが出ます。そちらを直して解析し直します |
| `source_path_invalid`（`diagnostics`） | データベースにあるファイルを使えない | `compile_commands.json` を作り直すか、`--root` を広げるか、除外します |
| `incomplete_call_graph`、`incomplete_symbol_references`、`incomplete_dependency_graph` | 解析できなかったファイルがあるので、全体にまたがる値を決められない | 上の理由を先に直します |
| `missing_evidence` | 外部の結果（スタック使用量、カバレッジなど）を渡していない | 必要なら `--stack-usage`・`--coverage`・`--artifact` などで渡します（`partial` にはなりません） |
| `missing_api_list` | ブロックする関数の一覧がない | 必要なら `lcm.toml` の `[embedded]` に `blocking_apis` を書きます（`partial` にはなりません） |

ほかの理由は、ソースコードの書き方で決まるもので、多くは直さなくて構いません。抜けるのはその関数やファイルの、その値だけで、ほかの値はそのまま使えます。

| 理由 | 意味 |
|---|---|
| `ambiguous_source_range` | `#if`のアームによって関数の始まりや終わりが違い、展開前には関数の範囲を決められない（アームごとに違う関数の頭を書いて、本体を共有するなど） |
| `unproven_source_structure` | 関数の範囲は決まったが、中の制御構造の範囲を展開前には決められない（`;`のないマクロの呼び出し、アームの間で括弧の対応が違うなど）。展開前の値（`S_COMPLEXITY`など）だけが抜ける |
| `analysis_limit_exceeded` | `#if`の組み合わせが多すぎて、展開前の値を数えきれない。その関数だけが抜ける |
| `translation_unit_dependent` | ヘッダーの中の関数や型が、読んだ`.c`によって違う値になる（読む前の`#define`や`#pragma pack`が違うなど）。代表の値は選ばない |
| `inclusion_dependent` | 一つの`.c`の中で、同じヘッダーを読むたびに値が違う |
| `unmatched_function` | 展開前に見つけた関数が、その構成でコンパイルされたかどうかを確かめられない |
| `unresolved_effective_structure` | コンパイルされたが、展開後の値を正確には数えられない |
| `unsupported_language_extension` | Clangが知らない書き方（属性など）があり、値を決められない |

**同じ関数が、違う範囲で2行以上出るとき。** `#if`のアームごとに関数の終わりが違うと、範囲ごとに別の関数として出ます。間でマクロが変わらない同じ条件の`#if`は、いつも同じ選択をするものとして読みます。ただし、同じ条件と分かるのは、書き方まで同じときだけです。`#ifdef M`と`#if defined(M)`のように、意味は同じでも書き方が違う条件や、`#ifdef M`と`#ifndef M`のような逆の条件の間に関数の波かっこが分かれていると、実際にはない長い範囲が一緒に出ることがあります。後ろの関数まで含む行があれば、ソースで終わりを確かめてください。

**標準ヘッダーが見つからないとき。** `stdio.h` などで `missing_header` になる場合は、コンパイラのシステムヘッダーの場所を指定します。macOS では次のとおりです。

```sh
lcm analyze --compile-commands build/compile_commands.json \
  --system-include "$(xcrun --show-sdk-path)/usr/include" --db lcm.sqlite --summary
```

組み込み向けのクロスコンパイラでは、次のコマンドが表示する `#include <...>` の場所を、`--system-include` で 1 つずつ指定します（コンパイラ名は使っているものに変えてください）。

```sh
arm-none-eabi-gcc -E -Wp,-v -xc /dev/null
```

**不足を失敗にしたいとき**（CI など）は `--require-complete` を付けます。足りない値があると、結果を保存せずに終了コード 30 になります。

**解析しないファイルを決めるとき**は、プロジェクトのディレクトリの `lcm.toml` に書きます（ほかの書き方は [`lcm.toml.example`](https://github.com/tya5/legacy-c-metrics/blob/main/lcm.toml.example)）。

```toml
[analysis]
exclude = ["vendor/**", "src/io.c"]
```

### 解析が遅い、メモリが足りない

- `--jobs N` は、同時に解析する数です（既定は 2）。メモリに余裕があれば、`--jobs 6` のように増やすと速くなります。足りないときは `--jobs 1` に減らします。結果は変わりません。
- 2 回目からは、変わっていないファイルの結果をキャッシュから使います。キャッシュが原因だと疑うときは `--no-cache`（使わない）か `--cache-verify`（解析し直して比べる）を付けます。

### 診断に `internal_error` が出る

`lcm` の不具合です。解析に使う Clang が異常終了したときも、`diagnostics` にそのファイルの `internal_error` が出て、ほかのファイルの結果は出ます。入力を直す必要はありません。`message` を添えて報告をお願いします。

## 6. 不具合を報告する

[GitHub Issues](https://github.com/tya5/legacy-c-metrics/issues) は公開されています。**会社のソースコード、ファイルのパス、社名や製品名をそのまま貼らないでください。** 出力の JSON、`compile_commands.json`、SQLite ファイルにも、パスや名前が入っています。

次を書いてください。

- `lcm --version` の出力と、OS・CPU
- 実行したコマンド（パスは短い例に置き換えます）
- 終了コード、`status`、`diagnostics` や `error` の `code`（`message` は、名前やパスを置き換えてから）
- 期待した結果と、実際の結果

### 小さな例にする

1. 問題のある関数やマクロを、新しい空のディレクトリの `.c` ファイルに写します。
2. 関数名、変数名、型名、文字列、コメントを、意味のない名前に置き換えます。
3. `lcm analyze example.c` を実行し、同じ問題が出ることを確かめます。コンパイルの指定が要る問題なら、そのファイル 1 つだけの `compile_commands.json` も作ります。
4. 関係のない行を少しずつ消し、問題が残る最も短い形にします。
5. 貼る前に、もう一度すべての行を読んで、外に出せない内容がないことを確かめます。

## 7. 対応する環境

| 項目 | 内容 |
|---|---|
| OS と CPU | Linux x86_64（glibc 2.28 以降）、macOS arm64 と x86_64（11.0 以降）、Windows x86_64 |
| 解析に使う Clang | 18.1.8（実行ファイルに入っています） |
| 言語 | C（`c89`・`c99`・`c11`・`c17` と、対応する GNU 方言） |

GCC など別のコンパイラ向けの `compile_commands.json` でも、解析するのは Clang 18.1.8 です。コンパイラ独自の書き方によっては、解析できないことや、大きさ・配置がコンパイラと違うことがあります（[詳しい説明](agent-integration.md#255-gccのコンパイルコマンド-enumの大きさadr-084)）。
