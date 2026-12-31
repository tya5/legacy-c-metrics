# `#if`の多いコードを読む

条件コンパイルの多い関数は、エディタで見えるコードと、実際に動くコードが違います。どの関数に注意すべきかを、いくつかの値を並べて探します。

```sh
lcm analyze --db lcm.sqlite --summary --profile-stats \
  --compile-commands single=build-single/compile_commands.json \
  --compile-commands smp=build-smp/compile_commands.json
lcm report --db lcm.sqlite --group-by function --format csv \
  --metric P_COMPLEXITY,S_COMPLEXITY,E_COMPLEXITY,E_MACRO_BODY,E_RANGE > conditional.csv
```

| 値 | 意味 | 大きいとき |
|---|---|---|
| `P_COMPLEXITY` | 関数の中の`#if`などの多さ | 同じ関数に、いくつもの版が重なっている |
| `S_COMPLEXITY` | 書かれたままの分岐の多さ（すべての`#if`の枝を数える） | 読む量が多い |
| `E_COMPLEXITY` | その構成で実際にコンパイルされる分岐の多さ | 実際に動く分岐が多い |
| `E_MACRO_BODY` | `E_COMPLEXITY`のうち、マクロの中から来た分岐 | 見た目より多くの分岐が、マクロに隠れている |
| `E_RANGE` | 構成による`E_COMPLEXITY`の差（`--profile-stats`が要る） | 構成によって動きが大きく違う |

指標の正確な定義は`lcm catalog`で読めます。

## 読み方

- **1行は、1関数・1構成で、指標が横に並びます。** `build_profile_id`を確かめてから並べてください。値は`P_COMPLEXITY_sum`・`S_COMPLEXITY_sum`・`E_COMPLEXITY_sum`のように、`<指標>_sum`にあります（最大値で表す指標は`<指標>_max`）。`P_COMPLEXITY`・`S_COMPLEXITY`は構成によらないので、どの構成の行にも同じ値です。
- **一つの値の順位だけで選ばないでください。** 次の形は、`P_COMPLEXITY`の順位には出ません。
  - `#if`一つで、関数の本体が丸ごと入れ替わる。`P_COMPLEXITY`は小さくても、構成ごとの`E_COMPLEXITY`が大きく違います。
  - 関数の外の`#if`で、同じ名前の関数が二つある。出力では別の行になります。
  - 分岐がマクロの中にある。`S_COMPLEXITY`は小さく、`E_COMPLEXITY`は大きくなります。
- **`E_RANGE`が大きくても、処理の差とは限りません。** `do { } while (0)`で包んだマクロも、1つの繰り返しとして数えます。`E_MACRO_BODY`を並べて、差がマクロから来ていないかを見てください。
- **`not_applicable`は、その構成ではコンパイルされないという意味です。** 0ではありません。
