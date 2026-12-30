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

1. **構成を選ぶ。** 結果に出るのは、渡した構成でコンパイルされるコードだけです。機能を有効にした構成と、アサートを有効にした構成を入れてください（[構成が複数あるとき](build-inputs.md#構成が複数あるとき)）。
2. **書く関数を先に見る。** `write`・`read_write`の関数が、値の意味を決めています。次に、読む関数がその意味に頼っていないかを見ます。
3. **`limits`を必ず読む。** 一覧に出ないものがあり得る理由です。`address_taken`は、アドレスを渡した先での読み書きを追っていないことを、`called_through_pointer`は、関数ポインタから呼ばれ得ることを示します。
4. **使う行は、ソースで探す。** 出るのは使う関数までです。関数の中に変数の名前がなければ、マクロを通して使っています（lwIPの`ip_data`は`ip_current_netif()`などから使われます）。変数の名前を置換リストに持つマクロを`git grep`で探し、そのマクロ名を関数の中で探します。
5. **`git grep`と突き合わせる。** `limits`が空でも、**無効な`#if`の中、空のマクロに渡された引数、解析していないファイルの使用は出ません。**

   ```sh
   git grep -n -w net_state -- '*.c' '*.h' '*.s' '*.S'
   ```

   `grep`にあって一覧にない関数は、どの構成で有効かを確かめ、必要ならその構成を足して解析し直します。
6. **次の段は、もう一度調べる。** たどるのは一段だけです。一覧の関数が大事なら、その関数を`--function`に指定します。

## 割り込みとの関係

`lcm impact`は、関数が割り込みから呼ばれるかを示しません。`lcm variables`の`isr_shared`が手がかりになりますが、ハンドラの名前を`lcm.toml`の`[embedded]`の`isr_names`に書く必要があります。`...FromISR`のように、名前の決まりで割り込みから呼ばれるAPIは、ソースと文書を読んで確かめてください。
