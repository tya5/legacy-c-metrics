# 100万物理LOCベンチマーク (testing.md §8, ADR-015, NFR-003)

通常の `cargo test` とは別に、手で実行する。入力も出力も `/tmp` に作り、コミットしない。

```sh
python3 tests/benchmark/generate.py --out /tmp/lcm-bench-1m          # 決定的（--seed 既定 1）
python3 tests/benchmark/measure.py --lcm PATH/lcm --data /tmp/lcm-bench-1m --out /tmp/lcm-bench-run
```

- `generate.py` は標準ライブラリだけで、同じ引数なら同じバイト列を出す（`--out` が違うと
  `compile_commands.json` とマニフェストの絶対パスだけが変わる）。システムヘッダーを使わず、型を自前で宣言する。
  既定: 3,000 翻訳単位（対数正規分布のサイズ: 最小30行〜最大約2.4万行）+ 共有ヘッダー302個
  （関数形式・入れ子マクロ、`#if defined(CFG_A)/CFG_B` 分岐、インライン関数）で合計ちょうど 1,000,000 物理行。
  `sources.list`（全 .c/.h、各パス1回）、`alpha/` と `beta/` の `compile_commands.json`
  （`-DCFG_A=1` / `-DCFG_B=1`。分岐の選択でEが変わる）、`manifest.json` を作る。
- `measure.py` は release の `lcm` で (a) source-only、(b) 2構成の `--compile-commands`、
  (c) (b) に `--db` を、(a)〜(c) は `--no-cache`（永続stage cacheに依存しない初回実行、ユーザーの
  キャッシュディレクトリも使わない）で、1つずつ順に実行する。(d)(e) は (c) に `--cache-dir` を付けた
  1回目（空のキャッシュ）と2回目、(f)(g) は source-only の同じ組。`--jobs N` で全実行に `--jobs` を渡し、
  `--only a,b` で一部だけ走らせる。実時間と、`lcm` とその子プロセス（ADR-097）の RSS の合計のピークを `ps` で 0.1 秒ごとに取り
  （子が共有するコードのページを子の数だけ数える。閾値の判定に使う補正は testing.md §8）、`report.json` に
  機械・ツール版・入力数・レコード数・キャッシュの報告・出力サイズ・DBサイズ・キャッシュのサイズ・
  一時ディスクを書く。重い実行なので `rust-slot` 経由で1回に1つ。
