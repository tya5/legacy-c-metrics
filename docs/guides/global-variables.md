# グローバル変数を減らす

`lcm variables`は、ファイルの直下で定義された変数を、**減らすのに要る作業**で分けます。準備は[解析の準備](build-inputs.md)を見てください。`compile_commands.json`が要ります。

```sh
lcm variables --db lcm.sqlite --format html > variables.html
lcm variables --db lcm.sqlite --kind single_file --kind multiple_writer_files --format csv > work.csv
```

| `kind` | 意味 | 作業 | 重さの目安 |
|---|---|---|---|
| `constant` | `const`が付いている | なし | |
| `file_private` | すでに`static` | なし | |
| `never_written` | 誰も書かない | `const`を付ける | 軽い |
| `never_read` | 書くだけで、誰も読まない | 書き込みごと消す | 軽い |
| `unreferenced` | 誰も使わない | 消す | 軽い |
| `single_function` | 一つの関数だけが使う | その関数の中へ移す（値を保つなら`static`のまま） | 軽い |
| `single_file` | 一つのファイルだけが使う | `static`にして、`extern`の宣言を消す（`declared_files`のファイルにある） | 軽い |
| `single_writer_file` | 書くのは一つのファイル、読むのは複数 | 読む側を関数経由にする | 中くらい |
| `multiple_writer_files` | 複数のファイルが書く | 持ち主のファイルを決め、書き込みを集める | 重い |
| `writer_unknown` | アドレスを渡しているなどで、誰が書くか決まらない | 人が確かめる | 確かめてから |
| `undetermined` | 解析が足りないなどで決まらない | `reasons`を見て直し、解析し直す | |

一つの変数は、どれか一つにだけ入ります。`multiple_writer_files`は早い順に見るので、複数のファイルが書く変数がほかの軽い分類に入ることはありません。

複数の構成を解析したときは、すべての構成の使われ方を合わせて、一つの分類にします。直すソースは一つなので、どれかの構成で使っていれば「使う」と数えます。構成ごとの使われ方は、`lcm impact --variable`の行（`build_profile_id`）で分かります。

`function_count`は、使う関数の数です。ほかの変数の初期化子からの使用は、`files`には入りますが、この数には入りません。

## lwIPで試す

```sh
git clone https://github.com/lwip-tcpip/lwip && git -C lwip checkout af676ca4
cp lwip/contrib/examples/example_app/lwipcfg.h.example lwip/contrib/examples/example_app/lwipcfg.h
cmake -S lwip -B build -DCMAKE_EXPORT_COMPILE_COMMANDS=ON
lcm analyze --root lwip --compile-commands build/compile_commands.json --db lwip.sqlite --summary
lcm variables --db lwip.sqlite --format html > variables.html
```

macOSでは、`lcm analyze`に`--system-include "$(xcrun --show-sdk-path)/usr/include"`も付けます。ポート（`contrib/ports`）がOSで変わるので、個数はmacOSの484個と少し違うことがあります。

## 進め方

1. **テストなど、ビルドに入らないファイルも渡して解析する。** `compile_commands.json`にないファイルが変数を使っていても、何も出ません。`--source-list`で渡すと、名前の書かれた場所が`uncompiled_files`に出ます（[渡し方](build-inputs.md#コンパイルしないファイルも渡す)）。
2. **全体を見る。** `result.counts`の件数で、軽い作業と重い作業がどれだけあるかをつかみます。マクロが作る変数（`macro`に名前がある）は、いくつあっても直す場所は一つです。
3. **組で見る。** `result.groups`は、同じファイルたちが使う変数の集まりです。一つずつ直すより、組でまとめて直すほうが早く済みます。
4. **最初の数件を決める。** 軽いものから始めて手順に慣れるか、`multiple_writer_files`のように効果の大きいものから始めるかは、プロジェクトで決めます。`lcm`は順位を付けません。
5. **一つずつ、使う所を確かめる。** `lcm impact --variable src/net.c:net_state --db lcm.sqlite`（[変更の影響を調べる](change-impact.md)）。
6. **直したら、もう一度解析して比べる。** `lcm variables --db lcm.sqlite --base 1`で、分類の変わった変数と、なくなった変数が分かります（`1`は直す前の解析の`snapshot_id`）。

## 間違えやすい所

- **外の人が使う変数。** ライブラリの利用者が読む変数（`h_errno`など）も、解析した範囲で誰も読まなければ`never_read`になります。`unreferenced`や`single_file`も同じです。消したり`static`にしたりする前に、行の`declared_files`を見てください。その変数の`extern`宣言が書かれたファイルです。`h_errno`なら`src/include/lwip/netdb.h`が出ます。利用者に公開しているヘッダーがあれば、解析していないプログラムが使っているかもしれません。公開かどうかは、`lcm`には分かりません。
- **`static`にするときに消す宣言。** `extern`の宣言が残っていると、`static`にした定義とぶつかります。`declared_files`のファイルから宣言を消してください。`.c`に直接書いた`extern`も出ます。無効な`#if`の中の宣言は`uncompiled_files`のほうに出ます。`declared_files`がnullのときは「宣言がない」ではなく「決まらない」です。同じ名前の変数がほかにもあり、どちらのものか分からない宣言があるので、`git grep -n -w 変数名`で探してください。CSVとHTMLでは、nullは空白、宣言がないときは`[]`です。
- **解析していない設定での使用。** `kind`は、渡した構成でコンパイルされるコードだけで決まります。lwIPの`udp_pcbs`は、SNMPを入れない構成では一つのファイルだけの変数ですが、SNMPを入れると別のファイルからも使われます。変える前に、行の`uncompiled_files`を見てください。無効な`#if`の中などに、その変数の名前か、その変数を使うマクロの名前が書かれているファイルです。場所は`lcm impact`の`uncompiled`に行番号で出ます。どの構成にもないファイルも、[`--source-list`で渡す](build-inputs.md#コンパイルしないファイルも渡す)と入ります。
- **マクロが作る変数。** `macro`に名前があれば、変数の名前はそのマクロが作っています。直す場所は変数ではなくマクロです。
- **`static`は「作業なし」です。** この分類は「どこからでも触れる」ことを減らすためのものです。状態そのものを減らしたい（複数のインスタンスを動かしたいなど）ときは、`file_private`も見てください。
- **割り込みとの共有。** `isr_shared`は、割り込みハンドラが分かるときだけ決まります。ハンドラの名前は`lcm.toml`の`[embedded]`の`isr_names`に書きます。空（null）は「共有していない」ではなく「分からない」です。
