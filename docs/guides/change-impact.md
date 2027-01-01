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
5. **`uncompiled`の場所を開いて読む。** 無効な`#if`の中、空のマクロに渡された引数、どの構成にもないファイルに、その名前が書かれている場所です。HTMLでは一覧のすぐ下に、CSVでは件数だけが警告に出ます。コンパイラは見ていないので、読むか書くか、そもそも同じ変数かは分かりません（消した機能の残りや、同じ名前の別のものもあります）。大事な場所なら、それが有効になる構成を足して解析し直します。
6. **残りは`git grep`で見る。** `uncompiled`は、**変数の名前そのもの**が書かれた場所だけです。次の二つは出ません。
   - **コンパイルされないコードの中で、マクロを通して使う所。** 無効な`#if`の中に`ip_current_netif()`と書いてあっても、`ip_data`の一覧には出ません。`uses`の`macro`に出た名前と、その変数を置換リストに書いているマクロの名前を集め、そのマクロを使うマクロの名前も足して、全部を検索します。一覧の行と比べ、ない行をソースで読んでください。

     ```sh
     git grep -n -w ip_data -- '*.h'                              # 変数を書いているマクロを探す
     git grep -n -w -e ip_current_netif -e ip_current_src_addr    # 見つけたマクロの名前を全部並べる
     ```
   - **アセンブリと、渡していないファイルの中。**

     ```sh
     git grep -n -w net_state -- '*.s' '*.S' '*.ld'
     ```
7. **次の段は、もう一度調べる。** たどるのは一段だけです。一覧の関数が大事なら、その関数を`--function`に指定します。

## 割り込みとの関係

`lcm impact`は、関数が割り込みから呼ばれるかを示しません。`lcm variables`の`isr_shared`が手がかりになりますが、ハンドラの名前を`lcm.toml`の`[embedded]`の`isr_names`に書く必要があります。`...FromISR`のように、名前の決まりで割り込みから呼ばれるAPIは、ソースと文書を読んで確かめてください。
