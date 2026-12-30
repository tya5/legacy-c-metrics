# `declared`: 変数の宣言が書かれたファイル（ADR-105）

構成`p`と、`-DFEATURE_Q`を付けた構成`q`で、同じ`.c`を解析する。`NEVER`はどこにも定義がない。

## `own.c`の変数（`own.c`と`use.c`を解析する）

| 変数 | 宣言 | `declared_files` |
|---|---|---|
| `level` | `shared.h:3`と、`use.c:2`に直接書いた`extern` | `shared.h`、`use.c` |
| `mode` | `p`では`use.c:7`（関数の中）、`q`では`shared.h:5` | 和なので`shared.h`、`use.c` |
| `lost` | `shared.h:8`。どの構成も通らない | 空（`uncompiled_files`が`shared.h`） |
| `made` | `use.c:4`の`DECLARE(made)`。マクロの定義は`shared.h`だが、展開された所のファイル | `use.c` |
| `late` | 定義と同じファイルの`own.c:6` | `own.c` |
| `set` | `extern int set = 1;`は定義であり、宣言ではない | 空 |
| `hidden` | `static`の変数。`own.c:10`の`extern`は内部リンケージのまま。`use.c:3`は外部リンケージの別の名前で、定義がない | 空 |

## 二つのプログラムの変数（`prog1.c`と`prog2.c`が、それぞれ`verbose`と`trace`を定義する）

`common.h`は二つの変数を宣言する。

| 解析するファイル | `verbose` | `trace` |
|---|---|---|
| `prog1.c`・`prog2.c` | `common.h`。どちらの翻訳単位も自分の定義に結び付く | 同じ |
| それに`util.c` | `common.h`。`util.c`が読む`common.h`の宣言は決まらないが、もう一覧にある | null。`p`では、決まらない宣言が`util.c:3`にもある（`q`では`common.h`だけ） |
