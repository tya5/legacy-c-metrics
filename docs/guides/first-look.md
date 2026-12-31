# 何から見ればよいか分からないとき

「このコードは古くて手を入れにくい」と感じても、何が悪いのかを言葉にするのは難しいものです。このガイドは、レガシーコードによくある負債の種類を一つずつ見て、自分のプロジェクトで当てはまるものを選ぶための手順です。選んだら、それぞれのガイドに進みます。

`lcm`は、負債の点数や、プロジェクトの良し悪しは出しません。何が負債かは、プロジェクトと、そのコードをどう変えていくかで違うからです。`lcm`は事実を出し、どれに取り組むかは人が決めます。

## 1. 解析する

```sh
lcm analyze --db lcm.sqlite --compile-commands build/compile_commands.json --summary
```

準備は[解析の準備](build-inputs.md)を見てください。`compile_commands.json`がないと、下の半分（マクロ、グローバル変数、絡み合い）が見えません。

**製品と同じ構成で解析してください。** デバッグ用の構成（ログを出すマクロを有効にしたものなど）では、ログのマクロの中の分かれ道が、マクロに隠れた処理（`D_COMPLEXITY`）の多くを占め、本当の処理が見えにくくなります。

## 2. 調べられなかった所を先に見る

`--summary`の`status`が`partial`なら、`incomplete`に、値を出せなかった理由ごとの件数があります。`missing_headers`は、見つからなかったヘッダーです。ここが多いと、下の結果に抜けがあります。直せるもの（ヘッダーの場所など）は直して、解析し直してください。理由ごとの意味と、直さなくてよい理由は、[利用の手引き](../user-guide.md#partial-のとき)にあります。

## 3. よくある負債を一つずつ見る

それぞれのコマンドの表を、表計算ソフトなどで大きい順に並べ、上位の10個ほどをソースで開いてみてください。全部を見る必要はありません。「これは確かに困る」と思うものを探します。

| 負債の種類 | 何が困るか | 見る値 |
|---|---|---|
| 長く入り組んだ関数 | 読み違えやすく、試しにくい。直すたびに壊れやすい | `COGNITIVE_COMPLEXITY`（入れ子の深さで重みを付けた分かれ道の数）、`NESTING_DEPTH`、`FUNCTION_LOC` |
| マクロに隠れた処理 | 書かれたコードと、実際に動くコードが違う。マクロの中の`return`や`goto`で、読んだ通りに進まない | 関数の`D_COMPLEXITY`（展開して増えた分かれ道）、マクロの`M_CONTINUATION_CONTRIBUTION`（呼んだ側の流れを変える数）、`M_SIDE_EFFECT_COUNT` |
| 構成ごとに違うコード | `#if`の組み合わせごとに別のコードになる。全部の組み合わせを試さないと、壊したことに気付かない | `P_COMPLEXITY`、`PP_DEPTH`（`#if`の入れ子） |
| グローバル変数 | どこで値が変わるかを追えない。一つを直すと、離れた所が壊れる | `lcm variables`の`counts`（減らすのに要る作業ごとの数） |
| ファイル同士の絡み合い | 一つのヘッダーを変えると、多くのファイルに響く。循環があると、切り分けられない | `INCLUDE_FAN_IN`（そのヘッダーを読むファイルの数）、`CIRCULAR_INCLUDE_COUNT` |

```sh
lcm report --db lcm.sqlite --group-by function --metric COGNITIVE_COMPLEXITY,NESTING_DEPTH,FUNCTION_LOC --format csv > functions.csv
lcm report --db lcm.sqlite --group-by function --metric D_COMPLEXITY --format csv > expansion.csv
lcm report --db lcm.sqlite --group-by macro --metric M_CONTINUATION_CONTRIBUTION,M_SIDE_EFFECT_COUNT --format csv > macros.csv
lcm report --db lcm.sqlite --group-by file --metric P_COMPLEXITY,PP_DEPTH --format csv > conditionals.csv
lcm variables --db lcm.sqlite
lcm report --db lcm.sqlite --group-by file --metric INCLUDE_FAN_IN,CIRCULAR_INCLUDE_COUNT --format csv > includes.csv
```

- 1行は、1つの関数（ファイル、マクロ）と1つの構成です。指標ごとの列が横に並ぶので、表計算ソフトでそのまま、`COGNITIVE_COMPLEXITY_S_sum`の大きい順に並べたり、`NESTING_DEPTH_S_sum`と並べて見たりできます。展開前（S）と展開後（E）の両方を持つ指標は、列の名前にその印が付きます（`COGNITIVE_COMPLEXITY_S_sum`、`COGNITIVE_COMPLEXITY_E_sum`）。印が一つだけの指標は付きません（`FUNCTION_LOC_sum`）。列の一覧は[エージェント用の説明書](../agent-integration.md)の§2.9にあります。
- 値が空のセルは、0ではなく、出せなかった値です。`<指標>_availability`と`<指標>_unavailable_reason`の列で理由が分かります。並べるときに0として扱わないでください。
- `D_COMPLEXITY`は、展開後の分かれ道（`E_COMPLEXITY`）から展開前の分かれ道（`S_COMPLEXITY`）を引いた数です。その構成で読まない`#if`のアームに分かれ道があると、負になります。その構成でコンパイルしない関数では空です。
- `compile_commands.json`を2つ以上渡したときは、構成ごとの値は、構成ごとの行になります（`build_profile_id`）。構成をまたいで足さないでください。構成によらない値（展開前のもの）は、どの行にも同じ値が入ります。
- 大きい値は、悪いという意味ではありません。たとえば、エラー処理をまとめたマクロは、読みやすくしていることもあります。必ずソースを読んで決めます。

## 4. よく変える所と重ねる

めったに触らないコードは、複雑でも急ぐ必要はないかもしれません。この1年でよく変えたファイルは、次で分かります。

```sh
git log --since=1.year --name-only --format= -- '*.c' '*.h' | sort | uniq -c | sort -rn | head -20
```

履歴が要ります。`git clone --depth 1`で取ったクローンでは、最後のコミットしか数えません。

上の表の上位と、よく変えるファイルが重なる所が、手を付けたときに効きやすい所です。

## 5. 選んで、次のガイドに進む

一つか二つ選んでください。種類の違う値を一つの点数に混ぜないでください。何が悪いのか分からない順位になります。

| 選んだもの | 次のガイド |
|---|---|
| 長く入り組んだ関数、マクロに隠れた処理 | [負債の順位を付ける](debt-ranking.md) |
| 構成ごとに違うコード | [`#if`の多いコードを読む](conditional-code.md) |
| グローバル変数 | [グローバル変数を減らす](global-variables.md) |
| 変えたときに響く所を先に知りたい | [変更の影響を調べる](change-impact.md) |
| これ以上悪くしたくない | [悪化をCIで止める](ci-gate.md) |

AIエージェントに「分析して」とだけ頼んだときも、エージェントはこの手順で種類ごとの例を見せ、どれに取り組むかを聞いてきます。勧めてきた理由を読んで、決めてください。
