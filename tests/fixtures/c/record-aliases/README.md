# record-aliases

ADR-082の契約（`records[]`の`aliases`と、それを名前に使う対応）の入力。期待値はADRの文から手で導いたもの。
位置は`struct`・`union`キーワードの`[行, 列]`。

## aliases.c

| 位置 | タグ | aliases | 理由 |
|---|---|---|---|
| `[1,9]` | null | `["a_t"]` | タグのない定義。`*p_t`はポインタの宣言子なので入らない |
| `[2,9]` | `tag` | `["tag_t"]` | タグと別名の両方。`name`はタグのまま |
| `[3,9]` | null | `["last_t"]` | `*q_t`はポインタ、`r_t[4]`は配列、`(*f_t)(void)`は関数へのポインタ、`g_t(int)`は関数。`last_t`は二度書かれているが一度だけ |
| `[4,1]` | `plain` | `[]` | `typedef`がない |
| `[5,1]` | null | `[]` | `variable`は変数で、`typedef`でない |
| `[6,1]` | null | `["late_t"]` | 宣言指定子の順は自由で、`typedef`が本体の後にある |
| `[7,9]` | null | `["outer_t"]` | |
| `[8,5]` | null | `[]` | 本体の中の定義は、外側の宣言の別名を持たない。`in`はmember |
| `[9,5]` | `inner` | `[]` | 同じ |
| `[11,9]` | null | `["attr_t"]` | `__attribute__((…))`は、`{`の前でも`}`の後でも読み飛ばす |
| `[12,9]` | null | null | `PACKED macro_t`は裸の識別子が二つで、どれが名前か分からない |
| `[13,9]` | null | `[]` | 名前は分からないが、ポインタの宣言子なので別名でない |
| `[14,9]` | null | `["cv_t"]` | `const`はキーワードで、裸の識別子でない |
| `[15,9]` | null | `["std_t"]` | `[[maybe]]`は属性で、配列の宣言子でない（unionの例） |
| `[16,20]` | null | null | 定義が`typedef`の宣言の括弧の中にあり、`enclosed_t`がその型の名前かは括弧の意味による |
| `[17,9]` | `only` | `[]` | 宣言子がない |
| `[18,16]` | `arg` | `[]` | 引数の宣言。`typedef`がない |
| `[20,13]` | null | `["local_t"]` | 関数の本体の中 |

## arms.c

| 位置 | aliases | 理由 |
|---|---|---|
| `[1,9]` | `["a_t","b_t"]` | 名前がアームで違う。全アームの名前を読む順で |
| `[8,9]` | null | 宣言の終わり（`;`）がアームの中にある |
| `[14,9]` | null | 宣言子の区切り（`,`）がアームの中にある |
| `[19,9]` | `["star_t"]` | `A`のとき`*star_t`、そうでないとき`star_t` |
| `[24,9]` | null | `A`のとき`word_t SUFFIX`で、名前が分からない |
| `[31,1]`、`[33,1]` | `["shared_t"]` | 定義がアームごとにあり、`typedef`と宣言子は共通 |
| `[39,1]` | null | `typedef`かどうかがアームで違う |
| `[43,1]` | `[]` | どのアームでも変数 |
| `[49,1]` | `[]` | 前の`typedef`の宣言は、どのアームでも`;`で終わっている。変数の宣言子の`PACKED after`は見ない |
| `[51,9]` | `["own_a_t"]` | 宣言全体が一つのアームの中 |
| `[53,9]` | `["own_b_t"]` | 同じ |

## base/とhead/（`lcm compare`・`lcm gate --base`）

metricは`TYPE_MEMBER_COUNT`。どの定義もタグがない。

| ファイル | base → head | 期待する行 |
|---|---|---|
| `moved.c` | 先頭に`gpio_t`（1–3行）が入る。`uart_t`は`[1,9]`→`[4,9]`でmemberが2→3、`spi_t`は`[5,9]`→`[9,9]`で1→2、`PACKED adc_t`（aliasesがnull）は`[8,9]`→`[13,9]`で変わらない | `gpio_t` `added` 1。`uart_t` `modified` 2→3、`spi_t` `modified` 1→2（どちらも`moved`、`base_entity_id`つき）。`adc_t`は名前がないので、対応せず`removed`と`added`（`symbol`はnull、`ambiguous`なし） |
| `renamed.c` | `[1,9]`の`old_t`が`new_t`に変わる。`same_t`は`[4,9]`のままで1→2 | `new_t` `added`と`old_t` `removed`（IDが同じでも名前が違う）。`same_t` `modified` 1→2、`moved`なし |

上限1の規則の`lcm gate --base`では、`uart_t`（3、baseは2で超えていた）が`worsened`、`spi_t`（2、baseは1）と
`same_t`（2、baseは1）が`new`。`symbol = "uart_t"`の例外は、`uart_t`の違反だけに当たる。
