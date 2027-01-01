# `uncompiled`のうち、マクロを通して着く名前（ADR-114）

構成`p`は`a.c`と`b.c`を解析する。`out.c`はどの構成のデータベースにもなく、一覧で渡す。`macros.h`は二つの翻訳単位が読む。
`FEATURE_X`はどこにも定義がない。

## 名前と、見える`#define`

- `data`（`a.c`）、`other`（`b.c`）: 外部リンケージの変数。`count`: `a.c`の`static`の変数で、候補は`a.c`と`macros.h`の中だけ。
- `reset`（`a.c`）、`reset_at`（`b.c`）: 外部リンケージの関数。
- `macros.h`のマクロは、どのファイルからも見える。`out.c`の`LATE`も、翻訳単位のエントリがないので、どのファイルからも見える。
- `BUF`は`a.c`と`b.c`に別々にあり、どちらもヘッダーとして読まれないので、それぞれのファイルの中だけで見える。

## 記録

「-」は、名前そのものが書かれている（`macro`がnull）。

| 場所 | 名前 | マクロ | 理由 |
|---|---|---|---|
| `a.c:6` | `data` | - | `a.c`では展開されない`BUF`の置換リスト |
| `a.c:14` | `data` | `cur_level` | 一つのマクロを通す |
| `a.c:15` | `data` | `show_level` | `show_level`→`cur_level`→`data` |
| `a.c:16` | `other` | `PING` | `PING`→`PONG`→`PING`の輪で終わる |
| `a.c:17` | `count` | - | 引数。`SET`の`data`は仮引数なので、`SET`からはどこにも着かない |
| `a.c:18` | `count` | `COUNT` | 内部リンケージの名前が、その定義のあるファイルに書かれている |
| `a.c:19` | `reset` | - | 関数の名前 |
| `a.c:19` | `reset_at` | `reset` | 同じ字句がマクロの名前でもある |
| `a.c:20` | `data` | `PICK` | 無効なアームの`#define` |
| `a.c:20` | `other` | `PICK` | もう一方のアームの`#define` |
| `a.c:21` | `data` | `BUF` | `a.c`の`BUF`だけ |
| `a.c:22` | `data` | `LATE` | `LATE`→`show_level`→`cur_level`→`data` |
| `b.c:6` | `other` | - | `b.c`では展開されない`BUF`の置換リスト |
| `b.c:11` | `other` | `BUF` | `b.c`の`BUF`だけ |
| `macros.h:7` | `data` | `cur_level` | 展開されない`show_level`の置換リスト |
| `macros.h:8` | `other` | - | 展開されない`PING`の置換リスト |
| `macros.h:8` | `other` | `PONG` | `PONG`→`PING`→`other` |
| `macros.h:9` | `other` | `PING` | 展開されない`PONG`の置換リスト |
| `macros.h:11` | `count` | - | 展開されない`COUNT`の置換リスト。`macros.h`は`a.c`が読む |
| `macros.h:12` | `reset_at` | - | 展開されない`reset`の置換リスト |
| `macros.h:14` | `data` | - | 無効なアームの`PICK`の置換リスト |
| `macros.h:16` | `other` | - | 展開されない`PICK`の置換リスト |
| `out.c:3` | `data` | `show_level` | 展開されない`LATE`の置換リスト |
| `out.c:9` | `data` | - | 名前が書かれている |
| `out.c:9` | `data` | `cur_level` | 同じ行のマクロ。別の記録になる |

入らないもの:

- `macros.h:6`の`data`と、`b.c:14`の`cur_level`（`b.c:14`で展開される）。
- `b.c:12`と`out.c:8`の`COUNT`（`count`は`a.c`の内部リンケージの名前）。
- `out.c:7`の`BUF`（`a.c`と`b.c`の`BUF`は、`out.c`からは見えない）。

## `lcm impact`・`lcm variables`

- 変数`other`の`uncompiled`: `a.c:16`、`a.c:20`、`b.c:6`、`b.c:11`、`macros.h:8`（2件）、`macros.h:9`、`macros.h:16`の8件。
- 関数`reset_at`の`uncompiled`: `a.c:19`と`macros.h:12`の2件。
- `uncompiled_files`: `data`は`a.c`・`macros.h`・`out.c`、`other`は`a.c`・`b.c`・`macros.h`、`count`は`a.c`・`macros.h`。
