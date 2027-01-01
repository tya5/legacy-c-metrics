# 困りごとから選ぶガイド

`lcm`を入れたら（[利用の手引き §1](../user-guide.md#1-入れる)）、知りたいことから選んでください。どれも、一度`lcm analyze`で保存した結果（`lcm.sqlite`）を使います。

| 知りたいこと | 使うコマンド | ガイド |
|---|---|---|
| 解析の準備。`compile_commands.json`がない | `lcm analyze` | [解析の準備](build-inputs.md) |
| 古くて手を入れにくい。何から見ればよいか分からない | `lcm report`、`lcm variables` | [何から見ればよいか分からないとき](first-look.md) |
| グローバル変数が多すぎる。どこから減らすか | `lcm variables` | [グローバル変数を減らす](global-variables.md) |
| この変数や関数を変えると、どこに響くか | `lcm impact` | [変更の影響を調べる](change-impact.md) |
| `#if`が多く、構成ごとに動きが違う関数はどれか | `lcm report` | [`#if`の多いコードを読む](conditional-code.md) |
| 今より悪くなる変更を、CIで止めたい | `lcm gate` | [悪化をCIで止める](ci-gate.md) |
| 前の版が保存したデータを、新しい版が読めるか心配 | `lcm layout` | [保存データの互換性を守る](stored-data.md) |
| 技術的負債の大きい順に並べたい | `lcm report`と短いスクリプト | [負債の順位を付ける](debt-ranking.md) |
| 結果を、`lcm`を知らない人に見せたい | （自由） | [結果を見せる](presenting-results.md) |

AIエージェントに任せるときは、[エージェントに渡す](https://github.com/tya5/legacy-c-metrics/blob/main/README.ja.md#aiエージェントに任せる)を見てください。

## どのガイドでも同じこと

- **値がないことは、0ではありません。** 出せなかった値は空で、`unavailable_reason`に理由が付きます。
- **値はビルド構成ごとに別です。** 構成をまたいで足したり、どの構成か書かずに並べたりしないでください。
- **使い方が分かるのは、渡した構成でコンパイルされるコードだけです。** 無効な`#if`の中などに変数や関数の名前が書かれていれば、`impact`は`uncompiled`、`variables`は`uncompiled_files`に場所だけを出します。渡していないファイルの中は出ません（[ファイルを全部渡す](build-inputs.md#コンパイルしないファイルも渡す)）。
- **結果は候補です。** 変える前に、必ずソースを読んで確かめてください。
