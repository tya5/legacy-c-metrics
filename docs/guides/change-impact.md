# 変更の影響を調べる

一つの変数か関数を変えたとき、どの関数に響くかを一覧にします。準備は[解析の準備](build-inputs.md)を見てください。`compile_commands.json`が要ります。

```sh
lcm impact --db lcm.sqlite --variable src/net.c:net_state --format html > impact.html
lcm impact --db lcm.sqlite --function src/net.c:net_send --format html > impact-send.html
```

- `--variable`: その変数を使う関数と、使い方（`read`、`write`、`read_write`、`address`、`address_const`）。
  | 使い方 | 意味 |
  |---|---|
  | `read` | 値を読む |
  | `write` | 代入する（`x = 1`、`a[i] = 1`、`s.x = 1`） |
  | `read_write` | 読んで書く（`x += 1`、`x++`） |
  | `address` | アドレスを取る。渡した先で書かれるかもしれない |
  | `address_const` | `const`の付いたポインタとしてアドレスを取る |

- `--function`: その関数を**呼ぶ**関数（`relation`が`caller`）と、その関数が書く変数を使うほかの関数（`relation`が`variable`）。呼び出しには現れないつながりが、後のほうで分かります。

`FILE:`は、同じ名前が複数のファイルにあるときに要ります。パスは、`lcm variables`などの出力にあるものをそのまま書きます。

## 進め方

1. **構成を選び、ファイルを全部渡す。** 使い方（読むか書くか）が分かるのは、渡した構成でコンパイルされるコードだけです。機能を有効にした構成と、アサートを有効にした構成を入れてください（[構成が複数あるとき](build-inputs.md#構成が複数あるとき)）。どの構成にもないファイルは、[`--source-list`で渡す](build-inputs.md#コンパイルしないファイルも渡す)と、次の`uncompiled`で名前を探せます。
2. **書く関数を先に見る。** `write`・`read_write`の関数が、値の意味を決めています。次に、読む関数がその意味に頼っていないかを見ます。
3. **`limits`を必ず読む。** 一覧に出ないものがあり得る理由です。`address_taken`は、アドレスを渡した先での読み書きを追っていないことを、`called_through_pointer`は、関数ポインタから呼ばれ得ることを示します。`counts`の`incomplete_translation_units`が0でない構成は、解析が完全でないファイルがあるので、`functions: 0`でも「使う関数はない」とは読めません。`limits`の`incomplete_translation_unit`の`path`を直して、解析し直してください。
4. **`uses`の行を開いて読む。** 関数ごとに、変数を使っているファイル、行、使い方が並びます。`macro`がある行には、変数の名前ではなく、そのマクロの名前が書かれています（lwIPの`ip_data`は`ip_current_netif()`などから使われるので、名前で検索しても見つかりません）。行は解析した時のソースのものなので、ソースを変えたら解析し直してください。
5. **`uncompiled`の場所を開いて読む。** 無効な`#if`の中、空のマクロに渡された引数、どの構成にもないファイルに、その名前か、その名前に着くマクロが書かれている場所です。`macro`がある行には、変数の名前ではなく、そのマクロの名前が書かれています（無効な`#if`の中の`ip_current_netif()`も、`ip_data`の一覧に出ます）。HTMLでは一覧のすぐ下に、CSVでは件数だけが警告に出ます。コンパイラは見ていないので、読むか書くか、そもそも同じ変数かは分かりません（消した機能の残りや、同じ名前の別のもの、その設定では別の中身になるマクロもあります）。大事な場所なら、それが有効になる構成を足して解析し直します。
6. **残りは`git grep`で見る。** アセンブリと、渡していないファイルの中は出ません。渡していないヘッダーのマクロも、たどれません。`##`で組み立てた名前も出ません。コンパイルされるコードのマクロが、別の設定でだけその変数を使うとき（lwIPの`ip_current_is_v6()`は、IPv4だけの構成では`0`です）は、その設定の構成を足すと`uses`に出ます。

   ```sh
   git grep -n -w net_state -- '*.s' '*.S' '*.ld'
   ```
7. **呼び出し元は`--callers`で上までたどる。** 変数を引数渡しに変えるときは、値を作る所から使う所までの間の関数にも引数が要ります。`--callers`を付けると、一覧の関数（`--function`ならその関数）を呼ぶ関数を、構成ごとに、新しい関数がなくなるまでたどります。

   ```sh
   lcm impact --db lcm.sqlite --variable src/net.c:net_state --callers --format html > impact.html
   ```

   呼ぶ関数が空（`callers`が`[]`）でも、**そこが入口とは限りません**。関数ポインタで呼ばれる（`called_through_pointer`）、名前から呼び先が決まらない（`ambiguous_name`）、コンパイラが見なかった所に名前が書かれている（`uncompiled_files`）、解析が完全でないファイルから呼ばれる（`incomplete_translation_unit`）、アセンブリや渡していないファイルから呼ばれる、という場合があります。また、始まるのは一覧（`rows`）の関数からです。`uncompiled`の場所にある関数の呼び出し元は出ないので、構成を足すか、ソースで確かめてください。変数を通したつながりは一段だけです。ほかの関数の先を調べるときは、その関数を`--function`に指定します。

## 割り込みとの関係

`lcm impact`は、関数が割り込みから呼ばれるかを示しません。`lcm variables`の`isr_shared`が手がかりになりますが、ハンドラの名前を`lcm.toml`の`[embedded]`の`isr_names`に書く必要があります。`...FromISR`のように、名前の決まりで割り込みから呼ばれるAPIは、ソースと文書を読んで確かめてください。
