# 悪化をCIで止める

今ある複雑な関数は許し、**今より悪くする変更だけ**を失敗にします。

`lcm.toml`に、上限を書きます。

```toml
[[gate.rules]]
metric = "S_COMPLEXITY"
entity = "function"
max = 20
```

変更の前と後を**同じデータベース**に解析し、比べます。

```sh
git checkout main     && lcm analyze --db gate.sqlite --compile-commands build/compile_commands.json --summary
git checkout my-topic && lcm analyze --db gate.sqlite --compile-commands build/compile_commands.json --summary
lcm gate --db gate.sqlite --config lcm.toml --snapshot 2 --base 1
```

`--snapshot`と`--base`は、それぞれの解析が出した`result.snapshot_id`です。上限を超えた関数のうち、新しいものと、前より悪くなったものがあれば、終了コード30になります。上限の中での変化は止めません。

GitHub ActionsとGitLab CIでそのまま使える例が[`examples/ci/`](https://github.com/tya5/legacy-c-metrics/tree/main/examples/ci)にあります。結果をプルリクエストの上に表示するSARIFも出します。

## 決めること

- **上限は、低すぎる値から始めないでください。** 超えている関数は、`lcm report`で先に数えられます。上限は、直すべきものの一覧ではなく「これ以上は増やさない」線です。
- **どの指標にするか。** 直したい困りごとに合うものを一つか二つ選びます（[負債の順位を付ける](debt-ranking.md)の表）。
- **例外。** 理由と期限を付けて`[[gate.exceptions]]`に書きます（書き方は[`lcm.toml.example`](https://github.com/tya5/legacy-c-metrics/blob/main/lcm.toml.example)）。

## 0.3.1で知っておくこと

公開関数を`CJSON_PUBLIC(int) f(void)`のようなマクロで包むプロジェクトでは、上の行数が変わっただけの関数を「新しい違反」と数えることがあります（[#101](https://github.com/tya5/legacy-c-metrics/issues/101)）。次の版で直します。
