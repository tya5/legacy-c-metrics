# `uncompiled`: コンパイラが見なかった所に書かれた名前（ADR-102）

構成`p`は`main.c`・`own.c`、構成`q`は同じ二つを`-DFEATURE_Q`で解析する。`other.c`はどの構成のデータベースにもなく、
一覧で渡す。`shared.h`は二つの翻訳単位が読む。`FEATURE_X`はどこにも定義がない。`broken.c`は別の試験の構成`r`のもので、
宣言のない名前のためにエラーになる。

## 名前

- `level`: `main.c`の外部リンケージの変数。どのファイルに書かれたものも候補になる。
- `count`: `main.c`と`own.c`の、別々の`static`の変数。候補は、それぞれのファイルと、その翻訳単位が読む`shared.h`の中だけ。
- `idle`・`mode`・`mem_free`・`step`など: 解析したファイルに定義のある関数。
- `errors`・`undeclared`: 解析したファイルに定義も参照もないので、名前に入らない。

## 記録（構成`p`・`q`、`other.c`）

| 場所 | 名前 | 理由 |
|---|---|---|
| `main.c:10`（`step`） | `level` | `TRACE`が捨てた引数。同じ行のコメントは対象にしない |
| `main.c:12`（`step`） | `level` | どの構成も通らないアーム |
| `main.c:13`（`step`） | `idle` | 同上 |
| `other.c:5`（`outside`） | `level` | データベースにないファイル。`count`は`main.c`・`own.c`の`static`なので入らない |
| `other.c:5`（`outside`） | `mode` | 同上 |
| `own.c:11`（`next`） | `count`、`level` | どの構成も通らないアーム |
| `shared.h:14`（関数の外） | `level` | 展開されない`RESET`の置換リスト。`count`はその仮引数なので入らない |
| `shared.h:15`（関数の外） | `count` | 展開されない`CLEAR_COUNT`の置換リスト |

入らないもの:

- `main.c:14`と`other.c:5`の`b->level`（`->`の直後）。
- `main.c:17`の`count`（構成`q`では有効）。
- `main.c:20`の文字列と、`mem_free`（展開されたマクロの名前。同じ名前の関数が`own.c`にある）。
- `main.c:23`の`sizeof level`、`main.c:27`・`28`のローカル変数、`shared.h:4`の宣言、`shared.h:9`のメンバー（どれもコンパイラが見た）。
- `shared.h:13`の`level`（`BUMP`が展開される）。
- `main.c:32`・`34`の`mode`（展開前の走査が見つけた関数の頭の名前。どちらのアームも）。
- `other.c:3`の`outside`（同上）。

## `lcm impact`・`lcm variables`

- `level`: `main.c:10`・`12`、`other.c:5`、`own.c:11`、`shared.h:14`の5件。
- `main.c:count`: `shared.h:15`の1件。`own.c`は自分で`count`を定義するので、その中の記録を除く。
- `own.c:count`: `own.c:11`と`shared.h:15`の2件。
- 関数`idle`: `main.c:13`の1件。関数`mode`: `other.c:5`の1件。関数`mem_free`: 0件。

## 構成`r`（`broken.c`だけ）と`main.c`

`broken.c`の翻訳単位はEを出せないので、何も見なかったものとする。`main.c`を構成`p`で解析すれば`level`は名前に入り、
`broken.c:3`（`after`）が記録になる。
