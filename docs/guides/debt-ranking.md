# 負債の順位を付ける

`lcm`には「負債の点数」がありません。何が負債かは、プロジェクトによって違うからです。困りごとから指標を選び、短いスクリプトで並べます。

## 1. 先に決める

- **何に困っているか。** 読みにくい、直すと別の所が壊れる、構成ごとに動きが違う、など。
- **どのコードをよく変えるか。** `git log`で分かります。めったに触らない複雑な関数は、急がないかもしれません。
- **何を除くか。** 外部のライブラリ、生成したコード、テストなど。

AIエージェントに任せるときも、ここは人が決めます。エージェントが質問せずに順位を出してきたら、仮に置いた答えを確かめてください。

## 2. 困りごとに合う指標を選ぶ

| 困りごと | 指標 |
|---|---|
| 読みにくい | `COGNITIVE_COMPLEXITY`、`NESTING_DEPTH`、`FUNCTION_LOC` |
| 分岐がマクロに隠れている | `D_COMPLEXITY`、`E_MACRO_BODY` |
| 直すと別の所が壊れる | `FAN_IN`、`GLOBAL_ACCESS_COUNT`、`STATE_MUTATION_COUNT` |
| 構成ごとに動きが違う | `E_RANGE`、`E_CONFIG_COUNT`（`--profile-stats`が要る）、`P_COMPLEXITY` |
| グローバル変数が多い | 順位ではなく`lcm variables`（[ガイド](global-variables.md)） |

**違う困りごとの指標を、一つの点数に混ぜないでください。** 何が悪いのか分からない順位になります。困りごとごとに別の一覧を作ります。

## 3. 並べる

元になる表は、次で出ます。

```sh
lcm report --db lcm.sqlite --group-by function --format csv \
  --metric COGNITIVE_COMPLEXITY,NESTING_DEPTH,FUNCTION_LOC > functions.csv
```

並べるスクリプトの例は、[エージェント用の説明書 §9](https://github.com/tya5/legacy-c-metrics/blob/main/.github/skills/legacy-c-metrics/SKILL.md#9-ranking-technical-debt)にあります。最初の数行を書き換えて使います。除くコード（`EXCLUDE`）は、`lcm`の出力にあるパスの始まりで書きます。クローンの外から解析すると、パスは`cjson/tests/`のようになり、`tests/`では当たりません。`lcm analyze --root cjson`のように、プロジェクトの場所を`--root`で渡すと、どこから解析しても`tests/`になります。スクリプトをプロジェクトに置いておけば、次も同じ基準で並びます。

## 4. 確かめる

- 上位の数個をソースで読み、本当に困っている関数かを確かめます。違えば、**基準を直して並べ直します**。手で順番を入れ替えないでください。
- 値がなくて順位に入らなかった関数の数と理由を、順位と一緒に書きます。大事な関数が抜けていることがあります。
- 展開前（S）と展開後（E）のどちらの値で並べたかを書きます。
