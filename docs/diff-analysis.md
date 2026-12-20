# 差分解析仕様

文書番号: LCM-DIFF-001
状態: Draft

## 1. 対応入力

差分解析は次の入力を正規化する。

| 入力 | 必要情報 | 備考 |
|---|---|---|
| unified diff | 変更ファイル、ベース状態 | パッチのみでは行範囲の整合性検証を行う |
| Git diff/format-patch | リポジトリ、base/head | リネーム・削除・バイナリを区別 |
| Git base/head範囲 | 2コミット、ビルド情報 | PRとローカル差分に共通利用 |
| GitHub/GitLab PR | PR識別子、ベーススナップショット | APIまたは取得済みpatchを使用 |
| 変更ファイル一覧 | ファイルハッシュ、ヘッド内容 | ベーススナップショットとの整合性検証必須 |

パッチファイルだけではプリプロセッサやinclude変更のヘッド状態が不足する場合がある。
不足情報は推定せず、`insufficient_diff_input`エラーとして返す。
自動で完全解析へ切り替えない。利用者はGit base/head入力または`--mode full`を明示して再実行する。

## 2. 正規化モデル

```json
{
  "repository": "owner/repository",
  "base_snapshot_id": "snap-001",
  "base_commit": "abcdef",
  "head_commit": "123456",
  "files": [
    {
      "status": "modified",
      "old_path": "src/control.c",
      "new_path": "src/control.c",
      "old_hash": "...",
      "new_hash": "...",
      "added_lines": [[20, 25]],
      "removed_lines": [[20, 22]],
      "patch": "..."
    }
  ]
}
```

ステータスは`added`、`modified`、`deleted`、`renamed`を持つ。

## 3. ベーススナップショット

ベーススナップショットには次を含める。

- ソースファイルハッシュ
- ビルドプロファイル
- マクロ逆参照
- include逆参照
- シンボル参照
- コールグラフ
- 関数範囲
- メトリクス値
- 式・カタログ・スキーマバージョン

ベーススナップショットの照合結果は次のとおり扱う（FR-024）。

| 不一致 | 既定 | `--allow-incompatible`指定時 |
|---|---|---|
| リポジトリ識別子、ベースコミット/スナップショットID、ソースファイルハッシュ、ビルド構成ハッシュ | エラー（終了コード32） | エラー（終了コード32） |
| カタログ・式・スキーマ・計数プロファイルのバージョン | エラー（終了コード32） | 実行し、`incompatible_base`警告を結果へ保持 |

どちらの場合も自動で完全解析へ切り替えない。

## 4. 影響範囲

影響範囲は次の順序で展開する。

1. 直接変更ファイル
2. 直接変更関数
3. マクロ逆参照
4. include逆参照
5. シンボル参照
6. コールグラフ呼び出し側
7. プリプロセッサバリアント

影響範囲の型:

```text
direct
macro-dependent
include-dependent
symbol-dependent
call-dependent
variant-dependent
unknown
```

`unknown`依存は再解析対象とする。

## 5. 再解析モード

### fast

- キャッシュ済みベース値を再利用
- 直接・逆参照で影響した翻訳単位のみ再解析
- 最速フィードバック向け

### verified

- fastの差分を完全再解析で検証
- 差分と完全再解析が一致しない場合は不一致として返す
- PR品質ゲート推奨

### full

- 差分を無視
- ベースとヘッドの両方を完全再解析
- キャッシュ破損・監査・リリース検証向け

## 6. 差分出力

リポジトリ、ファイル、関数、ビルドプロファイル単位で出力する。

```json
{
  "metric_id": "S_COMPLEXITY",
  "scope": "S",
  "entity": "function",
  "source": "src/control.c",
  "symbol": "control_update",
  "base_value": 8,
  "head_value": 11,
  "delta": 3,
  "delta_type": "modified",
  "base_formula_version": "LCM-BC-v1",
  "head_formula_version": "LCM-BC-v1",
  "base_profile_id": "target-a",
  "head_profile_id": "target-a",
  "cache_status": "mixed",
  "impact_kind": "direct",
  "verified": true
}
```

関数追加・削除は値を`null`にし、`added`または`removed`を付ける。
関数移動や名前変更は推測しない。候補を複数保持し、`ambiguous=true`を返す。

差分結果は関数、ファイル、ディレクトリ、モジュール、リポジトリへ集約できる。
集約方式・比率再計算・profile分離は[グルーピング・集計仕様](aggregation.md)に従う。

## 7. キャッシュ

キャッシュは`lcm-cache`の永続stage cacheをfull解析と共有する（[設計決定記録](decisions.md) ADR-009）。
キャッシュの有無にかかわらず、解析ジョブの実行・保存には[基本設計 §8](basic-design.md#8-大規模入力並列実行スナップショット確定)の上限と原子的公開を適用する。
`effective` stageのキー:

```text
source_hash
build_profile_hash        # 正規化profile
tool_version              # エンジン版
formula_version           # 式バージョン集合
schema_version
dependency_hash           # プリプロセッサが読んだ全ファイルの(パス, 内容ハッシュ)集合
```

`source` stageのキーは`build_profile_hash`と`dependency_hash`を含まない。

キャッシュミス時は再解析する。
キャッシュエントリが古い式・ツール・スキーマを参照する場合は再利用しない。

キャッシュ統計:

```text
files_reused
files_reanalyzed
functions_reused
functions_reanalyzed
macros_reused
macros_reanalyzed
cache_hit_ratio
```

## 8. 品質ゲート

差分解析品質ゲートは次を検証する。

- 式・スキーマ・カタログが一致
- ベーススナップショットが一致
- 未解決マクロ率が許容範囲
- 影響範囲が完全再解析と一致
- `verified`で不一致がない
- 閾値超過時の終了コード
- base/head双方のmetric availability

一方のみavailable、または両方not_availableの場合は数値deltaを生成せず、availability transitionを返す。

推奨終了コード:

| コード | 意味 |
|---|---|
| 0 | 差分解析成功、ゲート合格 |
| 20 | 解析エラー |
| 30 | 品質ゲート違反 |
| 31 | fast/verified不一致 |
| 32 | ベーススナップショット不一致 |

## 9. PR連携

PR連携は差分解析結果を次へ出力できる。

- JSON
- SARIF
- GitHub Check annotation
- PRサマリーコメント
- GitLabレポート

コメントにはメトリクス値の根拠を含める。
外部システムへソース全文を送信しない構成を既定にする。
