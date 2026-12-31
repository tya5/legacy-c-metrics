# 保存データの互換性を守る

フラッシュやEEPROMに構造体をそのまま書く製品では、構造体を少し変えただけで、前の版が書いたデータを新しい版が読めなくなります。`lcm layout`は、二つの版の間で構造体と共用体の配置が変わったかを、出荷の前に示します。準備は[解析の準備](build-inputs.md)を見てください。`compile_commands.json`が要ります。

`sizeof`の検査では見つからない変化も出ます。

| 変えたこと | 大きさ | `status` |
|---|---|---|
| メンバーの順を入れ替えた | 同じ | `changed`（`moved`） |
| 詰め物だった所にメンバーを足した | 同じ | `extended`（`added`） |
| `int`を`unsigned`か`float`に変えた | 同じ | `changed`（`retyped`） |
| `enum`の途中に値を足した | 同じ | `changed`（`value`） |
| 別のヘッダーにある、配列の長さのマクロを変えた | 変わる | `changed`（`array`） |

## 調べる

**製品に入っている版**と、これから出す版を、**同じデータベース**に、**同じ構成の名前**（下では`fw`）で解析します。

```sh
git checkout v1.2.0   # 製品に入っている版
lcm analyze --db layout.sqlite --compile-commands fw=build/compile_commands.json --summary
git checkout my-topic # これから出す版
lcm analyze --db layout.sqlite --compile-commands fw=build/compile_commands.json --summary
lcm layout --db layout.sqlite --base 1 --head 2 --type nv_config_t --format html > layout.html
```

- `--base`と`--head`は、それぞれの解析が出した`result.snapshot_id`です。
- 版を切り替えたら、`compile_commands.json`もその版のビルドで作り直します。
- `--type`は、タグ（`struct nv_config`の`nv_config`）でも、`typedef`の名前でも構いません。何度でも書けます。`typedef`の名前は、`typedef struct { … } nv_config_t;`のように**構造体の定義と同じ宣言**で付けたものだけが当たります（`PACKED`のような属性のマクロがあっても構いません）。`typedef struct nv_config nv_config_t;`のように別の宣言で付けた名前はたどらないので、タグ`nv_config`で指定してください。付けなければ、名前のある型を全部比べます。どの型を保存しているかは`lcm`には分からないので、**保存する型は人が選びます**。
- **直前のコミットとではなく、製品に入っている版と比べてください。** 直前とだけ比べると、一度通した変更が、次からは見えなくなります。

## 結果の読み方

| `status` | 意味 | すること |
|---|---|---|
| `same` | 違いがない | なし |
| `renamed` | メンバーか`enum`の定数の、名前だけが変わった | 意味まで変えていないかを確かめる |
| `extended` | 前からあるものはそのままで、足されたか、全体が大きくなった | 前の版のデータには、足した所の値がない。読む側がそれを扱えるかを見る |
| `changed` | 前からあるものの、位置・大きさ・型・値が変わったか、なくなった | 前の版のデータを、そのままでは正しく読めない。変えるのをやめるか、版の番号を上げて読み替える |
| `added`・`removed` | 片方の版にしかない型 | `removed`なら、残っているデータをどうするかを決める |
| `undecided` | 確かめられない所がある | `reason`を見て、ヘッダーなどを足して解析し直す |

- **`undecided`が一つでもあれば、`reason`によっては結果を`complete`と言いません。** 配置が利用できない型、中の定義を読めなかった型（`unknown_target`）があると、封筒の`status`は`partial`になります（終了コードは変わりません）。`status`も見てください。
- **`same`は「互換である」という意味ではありません。** 配置が同じでも、単位や意味を変えれば、前のデータは正しく読めません。`lcm`は互換かどうかを判定しません。
- **`enum`の数を表す最後の値も、値が変われば出ます。** `enum {A, B, COUNT}`の`COUNT`の前に足すと、`COUNT`の値が変わるので`changed`です。`COUNT`を保存していないなら、下の除外に理由を書いて通します。
- 結果の`same`は、同じだった（型、構成）の数です。`--type`を付けても数え、0なら同じ型がなかったということです。
- **警告`unnamed_record_not_compared`**は、名前のない`struct`・`union`の定義で、名前のある型の中に値で含まれていないものを、比べていないことを示します（baseとheadの件数を別々に書きます）。`typedef`の名前を付けるか、それを含む名前のある型で比べてください。`--type`か`--config`で型を指定したときは出ません。
- **ヘッダーが足りないと、型の名前そのものが分からないことがあります。** 片方の版にだけ見える`typedef`名の型は、もう片方に名前が分からない定義があると、`removed`や`added`ではなく`undecided`になります。同じ警告に件数が出て、結果は`partial`です。ヘッダーを足して解析し直してください。
- **警告`build_profile_not_compared`**は、片方の版にしかない構成があり、比べていないことを示します。名前を変えただけなら、揃えて解析し直してください。

## CIで止める

`lcm.toml`に、保存する型を書きます。

```toml
[persistent]
types = ["nv_config_t", "src/calib.h:calib"]
```

```sh
lcm layout --db layout.sqlite --base 1 --head 2 --config lcm.toml
```

`extended`・`changed`・`removed`・`undecided`の型があれば、終了コード30になります。型の名前がどちらの版にもなければ、書き間違いとして終了コード10になります。見つからない名前は、一度に全部が`details.names`に出ます。

わざと変えたときは、理由と期限を書いて通します。

```toml
[[persistent.exceptions]]
type = "nv_config_t"
reason = "版番号を3に上げ、migrate_v2()で読み替える。#123"
expires = "2027-03-31"
```

新しい版を製品に入れたら、比べる相手をその版に変えます。要らなくなった除外は、警告`layout_exception_unused`で分かります。

## 見えないもの

- **配置は、Clangが計算したものです。** 製品のビルドの`compile_commands.json`を、書き換えずにそのまま渡してください。`--target`や`-fpack-struct`は、コマンドにあるものを使います。`arm-none-eabi-gcc`のようなベアメタルのARM用GCCのコマンドでは、enumの大きさを`lcm`がGCCの既定に合わせます（[解析の準備](build-inputs.md)）。`-fshort-enums`を自分で足したり、Clangのコマンドに書き換えたりしないでください。
- **型の外で決まるものは比べません。** 保存する配列の要素の数を、型ではなく配列の宣言や登録のマクロ（`REGISTER_ARRAY(config_t, 8)`のようなもの）で決めていれば、その数が変わっても出ません。数を決めるマクロの値の変化は、ソースの差分で見てください。
- **製品が持つ版の番号は見ません。** `changed`の型があれば、保存データの版の番号（`CONFIG_VERSION`のようなもの）を上げたか、読み替えを書いたかを、人が確かめます。番号を上げると前のデータを全部捨てる製品もあるので、上げる前に影響を確かめてください。
- **途中に一つ足すと、その後ろが全部`moved`になります。** 後ろのメンバーは、足したものの分だけずれただけです。`differences`の最初の`added`か`resized`が原因です。
- 値の意味、`#define`で決めた定数の値、1バイトずつ組み立てて書くデータ、圧縮や暗号化は見えません。
- ポインタの先は比べません。保存する型にポインタがあれば、それ自体を見直してください。
