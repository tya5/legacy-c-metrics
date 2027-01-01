# 解析の準備

## まず、ビルドの指定なしで試す

ファイルを指定するだけで、書かれたままのソースから分かる値（分岐、ネスト、`#if`の数など）が出ます。

```sh
lcm analyze --db lcm.sqlite --summary src/app.c src/util.c
```

変数の使われ方（`variables`）、変更の影響（`impact`）、展開後の値（`E_COMPLEXITY`など）には、どのオプションでコンパイルするかを書いた`compile_commands.json`が要ります。

## `compile_commands.json`を作る

- **CMake**: `cmake -S . -B build -DCMAKE_EXPORT_COMPILE_COMMANDS=ON`。`build/compile_commands.json`ができます。
- **Make**など: `bear -- make`のように、ビルドを[Bear](https://github.com/rizsotto/Bear)で包みます。途中までビルド済みなら、先に`make clean`をします。
- **どちらも使えない**（組み込みのIDE、ほかのOS向けのビルドなど）: 自分で書きます。リンクはしないので、要るのは、ファイルの一覧、`-I`、`-D`、`-std`だけです。

  ```python
  import json, pathlib

  root = pathlib.Path(".").resolve()
  include = ["include", "port/include", "config"]  # 設定ヘッダーのある場所も入れる
  define = ["TARGET_BOARD=1"]
  args = ["cc", "-std=gnu11"]
  args += [f"-I{root / d}" for d in include] + [f"-D{d}" for d in define]
  files = sorted(root.glob("src/**/*.c"))
  entries = [{"directory": str(root), "file": str(f), "arguments": args + ["-c", str(f)]} for f in files]
  pathlib.Path("compile_commands.json").write_text(json.dumps(entries, indent=2))
  print(len(entries), "files")
  ```

  `-I`と`-D`は、IDEのプロジェクトの設定か、ビルドのログにあるものを写します。推測で書くと、有効になる`#if`が製品と変わり、答えも変わります。

**ライブラリだけのリポジトリ**は、利用者が書く設定ヘッダーを別に求めることがあります（lwIPの`lwipopts.h`と`arch/cc.h`、FreeRTOSの`FreeRTOSConfig.h`と`portmacro.h`など）。自分の製品のものを使うのがいちばん確かです。なければ、同梱の例やテンプレートのディレクトリを`-I`に足します。このときの結果は「その例の設定での結果」です。

**組み込み向けのコードをPCで解析する**ときは、macOSやLinuxの標準ヘッダーではなく、クロスコンパイラのものを使います。PC向けの設定のままだと、`section`などの属性やヘッダーがエラーになることがあります。

- `compile_commands.json`に、製品のCPUの`--target`を入れます（例: `--target=arm-none-eabi`）。
- `--system-include`に、クロスコンパイラのヘッダーの場所を渡します（[調べ方](../user-guide.md#partial-のとき)）。
- 設定ヘッダーが`#define`し直すマクロは、`-D`では変えられません。ヘッダーの写しを直して、そちらを`-I`に入れます。

## 解析して、足りないものを直す

```sh
lcm analyze --compile-commands build/compile_commands.json --db lcm.sqlite --summary
```

1. `result.missing_headers`に、見つからなかったヘッダーの名前と、困った翻訳単位の数が、多い順に出ます。すべてのファイルで失敗していても、足りないのは一つのヘッダーだけということがよくあります。上から直して、解析し直してください。
   - 標準ヘッダー（`stdio.h`など）なら、`--system-include DIR`を足します（[場所の調べ方](../user-guide.md#partial-のとき)）。
   - プロジェクトのヘッダーなら、`compile_commands.json`の`-I`を直します。
2. `status`が`partial`なら、`result.incomplete`に理由と件数が出ます。[手引きの表](../user-guide.md#partial-のとき)にある理由は直せます。ほかはコードの書き方で決まる理由で、`partial`のままで構いません。`partial`は「出せなかった値が一つでもある」という意味です。変数の調査に響くときは、`lcm variables`の分類が`undetermined`になり、`lcm impact`の`limits`に`incomplete_translation_unit`が出ます。どちらもなければ、響いていません。
3. `frontend_error`が出たら、`result.diagnostics`の`first`に、最初の一つのファイル（`path`）とエラーの文（`message`）が出ます。直して解析し直してください。解析が完全でなかった翻訳単位の数と最初のファイルは、要約の`incomplete_translation_units`に出ます。一つの`.c`が失敗すると、全部の`.c`がそろわないと決まらない値（マクロの使われた回数、ヘッダーを読むファイルの数など）がほかのファイルでも抜けますが、その理由は`incomplete_translation_unit`です。要約の`files`は、その理由の値が一つでも抜けたファイルの数です。関数の値が抜けるのは、失敗した`.c`とそれが読むヘッダーだけです。

ファイルを引数で指定するときのパスは、今いるディレクトリから見たものです。`--root`は、出力に書くパスの基準を変えるだけです。

結果を速くするためのキャッシュは、ホームの下に作られます。作りたくなければ`--no-cache`、場所を変えるなら`--cache-dir DIR`を付けます。

## 構成が複数あるとき

`#if`の多いコードは、一つの構成だけでは一部しか見えません。製品の種類、コア数、デバッグ版など、動きの変わる構成を名前を付けて並べます。

```sh
lcm analyze --db lcm.sqlite --summary \
  --compile-commands single=build-single/compile_commands.json \
  --compile-commands smp=build-smp/compile_commands.json
```

**アサートを有効にした構成も一つ入れてください。** `configASSERT(x)`や`assert(x)`が空に定義される構成では、括弧の中で読んでいる変数は、使われていないことになります（名前が書かれた場所だけは、`lcm impact`の`uncompiled`に出ます）。

## コンパイルしないファイルも渡す

変数や関数を変える前に使う所を調べるなら、どの構成もコンパイルしないファイルも渡してください。構成は`compile_commands.json`から、解析するファイルは一覧から取ります。

```sh
git ls-files '*.c' > sources.txt
lcm analyze --db lcm.sqlite --summary \
  --compile-commands build/compile_commands.json --source-list sources.txt
```

- コンパイルされないファイルには、コンパイラの値（E）がなく、その理由は`missing_build_profile`です。書かれた名前は、`lcm impact`の`uncompiled`と`lcm variables`の`uncompiled_files`に出ます。
- 一覧には、`--root`のディレクトリ（付けなければ今いるディレクトリ）からの相対パスを書きます。絶対パスは使えません。
- 解析するのは一覧のファイルと、それが読むヘッダーだけです。ビルドのときに作られる`.c`があれば、一覧に足してください。
