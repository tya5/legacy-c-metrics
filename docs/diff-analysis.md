# 差分解析仕様

文書番号: LCM-DIFF-001
状態: Draft（2026-12-27、ADR-056で影響範囲の推定をやめ、翻訳単位キャッシュの再利用に改めた）

## 1. 入力

差分解析の入力は、baseとheadのGitチェックアウト（それぞれのツリー全体とビルド情報）である。
unified diff・パッチファイル・PRのAPIからの取得は受け付けない。ツリー全体がなければ
プリプロセッサの結果を確定できず、推定は行わない（ADR-056）。

## 2. 流れ

1. baseを`lcm analyze`で解析し、スナップショットを作る（キャッシュに書く）。
2. headを同じキャッシュで`lcm analyze`する。入力が変わらない翻訳単位は再利用し、それ以外を解析する。
3. `lcm compare`または`lcm gate --base`でbaseと照合する（ADR-033、ADR-036）。

翻訳単位をまたぐ値（呼び出しグラフ、includeグラフ、`FAN_IN`、マクロの参照数、ヘッダーの一致判定）は、
毎回すべての翻訳単位の結果から作り直す。

## 3. ベーススナップショットの照合

スキーマ版と式の版が違えば比較しない（ADR-033）。どの場合も自動で完全解析へ切り替えない。

## 4. キャッシュ

キャッシュは`lcm-cache`の永続stage cacheをfull解析と共有する（ADR-009、ADR-056）。

`source` stageのキー:

```text
root相対パス
内容のSHA-256
エンジン版
式の版の集合
結果のスキーマ版
```

`effective` stageは2段で引く。1段目のキー:

```text
--rootとコンパイルコマンドのdirectoryの絶対パス
コンパイルコマンドの引数（書かれたまま）
`--system-include`のディレクトリ
主ファイルのroot相対パスと内容のSHA-256
エンジン版
式の版の集合
結果のスキーマ版
```

1段目の下に、結果ごとの読み取りの記録（エンジンがファイルシステムへ問い合わせた全パスと答え:
内容のSHA-256、なし、ディレクトリ、実パス、ディレクトリの一覧）と、前処理に効く環境変数を置く。記録のすべての問い合わせが今も同じ答えになるときだけ再利用する。違えばミス（`probe_changed`）で、同じ1段目のキーの下に別の記録の結果として置く。`__DATE__`・`__TIME__`・`__TIMESTAMP__`を使う翻訳単位は置かない（`uncacheable`）。

キャッシュの統計（結果に出す）:

```text
source:    reused, reanalyzed
effective: reused, reanalyzed
miss理由:  not_found, probe_changed, cache_corrupt, cache_stale, uncacheable
```

## 5. モード

| モード | `lcm analyze`のオプション | 動作 |
|---|---|---|
| `fast` | 既定 | キャッシュを使う |
| `verified` | `--cache-verify` | 全翻訳単位を解析し直し、キャッシュの結果と違えば`verification_mismatch`の診断と終了コード31 |
| `full` | `--no-cache` | キャッシュを読み書きしない |

3つのモードでスナップショットの値・可用性・解析診断は一致する（NFR-008）。

## 6. 差分出力

差分の行の形は`lcm compare`（ADR-033）による。
関数追加・削除は値を`null`にし、`added`または`removed`を付ける。
関数・recordの移動や名前変更は推測しない（IDが変わっても、署名、種類と名前、または`effective_only`の関数ではClangの名前が同じで、ファイル内に一つずつなら同じものとして対応させる）。候補が複数あれば`ambiguous=true`を返す。
差分の集約は[グルーピング・集計仕様](aggregation.md)に従う。

## 7. 品質ゲート

差分の品質ゲートは`lcm gate --base`（ADR-036）が行う。
一方のみavailable、または両方not_availableの場合は数値deltaを生成せず、availability transitionを返す。

| コード | 意味 |
|---|---|
| 0 | 成功、ゲート合格 |
| 20 | 解析エラー |
| 30 | 品質ゲート違反 |
| 31 | `--cache-verify`の不一致 |
| 32 | ベーススナップショット不一致 |

## 8. PR連携

CIの例（ADR-045）がbase/headの解析と照合を行う。キャッシュのディレクトリはCIのキャッシュで保存・復元する。
外部システムへソース全文を送信しない。
