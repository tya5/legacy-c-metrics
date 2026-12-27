# record-move

`lcm compare`（と`lcm gate --base`）が、IDが変わったrecordを種類と名前で対応させる契約（ADR-054補足）の入力。
`base/`と`head/`を同じ名前のファイルで対にして解析し、metricは`TYPE_MEMBER_COUNT`（recordのメンバ数）を見る。
行の期待値は手で導いたもの。recordのIDはキーワード（`struct`・`union`）の`[行, 列]`で、`source_range`はキーワードから`}`まで。

| ファイル | base → head | 期待する行 |
|---|---|---|
| `inserted.c` | 先頭に`struct n`（2メンバ、1–4行）が入り、`a`が5–9行へ、`b`が10–12行へ動く。`a`はメンバが2→3 | `n` `added`（値2、ID `[1,1]`）。`a` `modified` 2→3（delta 1）、`moved: true`、`entity_id` `[5,1]`、`base_entity_id` `[1,1]`、`source_range` 5–9、`base_source_range` 1–4。`b`は対応して値が同じなので行なし |
| `renamed.c` | `p`が`m`に改名（どちらも`[1,1]`）、`q`は`[4,1]`のままメンバ2→3 | `m` `added`（`[1,1]`）、`p` `removed`（`[1,1]`）。IDが同じでも名前が違うので対応しない。`ambiguous`なし。`q` `modified` 2→3、`base_entity_id`・`moved`なし |
| `twins.c` | `#ifdef`の両腕に同じタグ`t`（base `[2,1]`と`[6,1]`、head `[3,1]`と`[7,1]`）。ファイルの先頭に1行入る | 4行（`removed` `[2,1]`、`added` `[3,1]`、`removed` `[6,1]`、`added` `[7,1]`）がすべて`ambiguous: true`で、`candidates`は相手側の二つのID |
| `anon.c` | 無名の`struct { ... } v;`が1行下がる（`[1,1]`→`[2,1]`） | `removed` `[1,1]`、`added` `[2,1]`。名前がnullなので対応せず、`ambiguous`・`base_entity_id`なし |
| `kinds.c` | `#ifdef`の腕に`struct s`、`#else`の腕に`union s`。先頭に1行入り、`union s`はメンバが2→3 | `union s`だけ`modified` 2→3、`moved: true`、`entity_id` `[7,1]`、`base_entity_id` `[6,1]`、`source_range` 7–11、`base_source_range` 6–9。`struct s`は種類が同じ相手とだけ対応し、値が同じなので行なし |

`lcm gate --base`は同じ対応を使うので、`TYPE_MEMBER_COUNT`の上限1のルールで、`a`・`union s`・`q`は`base_value`を持つ違反（悪化）、`n`・`twins.c`の`t`は`base_value`のない新規の違反になる。
