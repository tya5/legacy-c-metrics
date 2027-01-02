# legacy-c-metrics（`lcm`）

[English](README.md)

`#if`とマクロの多いCコードを調べ、**どこから直すか、変えると何に響くか、前より悪くなっていないか**を答えるコマンドです。
書かれたままのコードと、ビルド構成ごとに実際にコンパイルされるコードを、分けて数えます。

https://github.com/user-attachments/assets/7454f413-e657-4427-b6b2-9f71c74dcb15

動画（32秒、音なし）は、lwIP 2.2.0を調べたものです。画面は`lcm`の出力からAIエージェントが作ったもので、`lcm`自体の画面ではありません。**[ギャラリーで画面を開く](https://tya5.github.io/legacy-c-metrics/gallery/)**と、元の名前と数字を見られます。

| 知りたいこと | コマンド | ガイド |
|---|---|---|
| 古くて手を入れにくい。何から見ればよいか分からない | `lcm report`、`lcm variables` | [何から見ればよいか分からないとき](docs/guides/first-look.md) |
| グローバル変数が多すぎる。どれを、どう減らせるか | `lcm variables` | [グローバル変数を減らす](docs/guides/global-variables.md) |
| この変数や関数を変えると、どこに響くか | `lcm impact` | [変更の影響を調べる](docs/guides/change-impact.md) |
| `#if`が多く、構成ごとに動きが違う関数はどれか | `lcm report` | [`#if`の多いコードを読む](docs/guides/conditional-code.md) |
| 今より悪くなる変更を、CIで止めたい | `lcm gate` | [悪化をCIで止める](docs/guides/ci-gate.md) |
| 前の版が保存したデータを、新しい版が読めるか心配 | `lcm layout` | [保存データの互換性を守る](docs/guides/stored-data.md) |
| 技術的負債の大きい順に並べたい | `lcm report` | [負債の順位を付ける](docs/guides/debt-ranking.md) |
| 結果を、ほかの人に見せたい | | [結果を見せる](docs/guides/presenting-results.md)、[分析ギャラリー](https://tya5.github.io/legacy-c-metrics/gallery/) |

![lwIPの変数ip_dataの名前がある行は39、使う行は235。19ファイルのうち12には名前が出てこない](docs/images/ip_data.svg)

lwIPの`ip_data`は、ほとんどの所で`ip_current_netif()`などのマクロを通して使われるので、名前で検索すると19ファイルのうち12を見落とします。`lcm impact`はマクロをたどります。`--callers`を付けると、そこへ着くまでに呼ばれる途中の関数も出ます（[変更の影響を調べる](docs/guides/change-impact.md)）。

たとえば、公開されているTCP/IPスタックのlwIP（コミット`af676ca4`）を、付属の例の構成で調べると、`lcm variables`は484個の変数を、直すのに要る作業で分けます（[同じ結果を出す手順](docs/guides/global-variables.md#lwipで試す)）。

| 分類 | 個数 | 要る作業 |
|---|--:|---|
| `constant` | 196 | なし（`const`が付いている） |
| `file_private` | 188 | なし（すでに`static`） |
| `never_written` | 13 | `const`を付ける |
| `never_read` | 2 | 書き込みごと消す |
| `single_function` | 32 | 関数の中へ移す |
| `single_file` | 37 | `static`にする |
| `single_writer_file` | 7 | 読む側を関数経由にする |
| `multiple_writer_files` | 7 | 持ち主のファイルを決める |
| `writer_unknown` | 2 | 誰が書くかを人が確かめる |

## 使い始める

1. [GitHub Releases](https://github.com/tya5/legacy-c-metrics/releases)から、使う環境の実行ファイルと`SHA256SUMS`を取ります。Linux x86_64（glibc 2.28以上）、macOS arm64・x86_64（11.0以上）、Windows x86_64があります。ほかのインストールは要りません。

   ```sh
   shasum -a 256 -c SHA256SUMS --ignore-missing
   mv lcm-*-macos-arm64 lcm
   chmod +x lcm
   ```

   実行ファイルは署名していません。起動を止められたときの手順、上げ方、消し方は[利用の手引き](docs/user-guide.md)にあります。

2. 解析して、保存します。

   ```sh
   ./lcm analyze --compile-commands build/compile_commands.json --db lcm.sqlite --summary
   ```

   `compile_commands.json`の作り方と、ないときの方法は[解析の準備](docs/guides/build-inputs.md)にあります。

   - `missing_header`が出たら、標準ヘッダーの場所を足します。macOSではほとんどの場合に要ります: `--system-include "$(xcrun --show-sdk-path)/usr/include"`
   - 2回目を速くするためのキャッシュを、ホームディレクトリの下に作ります。場所を変えるには`--cache-dir DIR`、作らないなら`--no-cache`を付けます。

3. 上の表から、知りたいことのガイドを選びます。

`lcm`は技術プレビューです。変更は[リリースノート](https://github.com/tya5/legacy-c-metrics/releases)、公開ファームウェアを実際に解析した記録（`lcm`に不利な結果も含みます）は[Betaflightの実例](docs/case-study-betaflight.md)にあります。

## AIエージェントに任せる

エージェント用の説明書[`SKILL.md`](.github/skills/legacy-c-metrics/SKILL.md)があります。スキルに対応したエージェントには、`legacy-c-metrics`のディレクトリごと、エージェントがスキルを読む場所に置きます（Claude Codeなら、プロジェクトの`.claude/skills/`）。対応していなければ、「このファイルを読んでから始めて」と渡します。

頼むときは、次を伝えると手戻りが減ります。

- 何を決めたいか（「最初に直す変数を5つ選びたい」など）と、結果を誰が見るか
- どの製品のどの構成か（`compile_commands.json`の場所）と、除いてよいコード

数えるのは`lcm`、質問と説明と見せ方はエージェントの仕事です。何を負債と考えるかは、エージェントと相談して人が決めてください。

## 数え方の原則

1. 値は決定的なパーサーとASTの処理で求めます。同じ入力なら、いつも同じ値です。AIは値を作りません
2. 展開前、プリプロセッサ、展開後の値を、別のものとして持ちます
3. ビルド構成ごとに値を分けます
4. マクロの展開元と展開先を、ソースの位置で対応させます
5. 出せなかった値は、0にせず、理由を付けて「ない」と言います

おもな指標は、書かれたままの分岐の複雑さ`S_COMPLEXITY`、`#if`の複雑さ`P_COMPLEXITY`、構成ごとに実際にコンパイルされる分岐の複雑さ`E_COMPLEXITY`、その差`D_COMPLEXITY`です。すべての定義は`lcm catalog`か[メトリクスカタログ](docs/metric-catalog.md)で読めます。

## 詳しい資料

- 使う人: [ガイドの一覧](docs/guides/README.md)、[利用の手引き](docs/user-guide.md)、[設定ファイルの例](lcm.toml.example)、[CIの例](examples/ci)
- 出力を読むプログラムを書く人: [出力・終了コード・JSONの仕様](docs/agent-integration.md)、[JSONスキーマ](schemas)、[集計](docs/aggregation.md)、[差分](docs/diff-analysis.md)
- 選ぶ人: [ほかのツールとの比較](docs/competitive-analysis.md)、[ライセンスの監査](docs/license-audit.md)
- 開発する人: 入口は[AGENTS.md](AGENTS.md)（ビルド、規則、設計文書の一覧）

不具合の報告は[GitHub Issues](https://github.com/tya5/legacy-c-metrics/issues)へお願いします。公開の場なので、会社のコードや名前を貼らないでください（[報告の書き方](docs/user-guide.md#6-不具合を報告する)）。

## ライセンス

[MIT License](LICENSE)
