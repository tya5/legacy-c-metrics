# AIエージェント連携仕様

文書番号: LCM-AGT-001
状態: Draft
規範: [設計決定記録](decisions.md) ADR-007、[要件仕様書](requirements.md) FR-036〜FR-038

## 1. 目的

AIエージェントとCIが、MCP serverなしでshellから`lcm`を呼び出し、解析結果を決定的に利用できるようにする。
AIは結果の要約・説明・閾値提案に使うものであり、メトリクス算出には関与しない（基本設計書 §10）。

## 2. 出力契約

### 2.1 ストリーム

- stdout: 1コマンドにつき1つのJSON文書（封筒）だけを出力する
- 大規模解析でも、確定したスナップショットを安定順で読み出して同じ単一JSON封筒を出力する。分割したJSON文書を連ねたり、進捗を混ぜたりしない（ADR-015）。
- stderr: 人間向けログ・進捗・警告。機械処理の対象にしない
- 全コマンドは非対話。プロンプト、ページャ、色付け、TTY判定による出力形式の切り替えをしない
- このstdout契約に人間向け表示の例外は設けない。FR-008の別形式のレポートとは区別する。
- エラー封筒の保証は、結果の出力開始前にエラーが確定しstdoutに書き込める場合に限る。書き込み障害は終了40とし、途中まで書いた文書に第二の封筒を追記しない。利用側は欠けたJSONを破棄する。

### 2.2 封筒

```json
{
  "lcm_output_version": 1,
  "command": "analyze",
  "status": "partial",
  "result": {},
  "diagnostics": [
    {"severity": "warning", "code": "missing_header", "message": "...", "source_range": null}
  ],
  "error": null
}
```

- `status`は`complete`、`partial`、`error`のいずれか。必須
- `status=error`の場合、`result`はnull、`error`は`{"code": "...", "message": "...", "details": {}}`
- `lcm_output_version`は封筒の版。`result`はコマンドごとのJSONスキーマ（`schemas/`）で定義する。`analyze`は封筒v1のまま、`result.snapshot_schema_version=2`を出力する。読み手は両方の版を確認し、`schemas/snapshot.schema.json`の対応版で検証する。snapshot v1の理由enumだけを許す読み手には互換でない。v1出力モードは提供しない。
- 確定済み関数の`S_COMPLEXITY`を証明できない場合は、値を`unknown`（数値null）とし、物理位置を持つ警告を封筒に出す。対象ファイルと封筒は`partial`になるが、通常の終了コードは0であり、関数の範囲・`FUNCTION_LOC`、他ファイル、独立して確定した値は残る（ADR-006）。
- 値がavailableでないmetricは数値を出さず、`availability`と`unavailable_reason`で状態と理由を示す。スナップショットの`value`はnullとし、0に置き換えたり、nullだけで状態と理由を代用したりしない（基本設計 §6）。

### 2.3 終了コード

| コード | 意味 |
|---|---|
| 0 | 成功（`status`が`complete`または`partial`） |
| 10 | 入力・設定・使用法エラー（未知metric ID、未知オプション、スキーマ不一致を含む） |
| 20 | 解析エラー |
| 30 | 品質ゲート違反（`--require-complete`の未完了を含む） |
| 31 | fast/verified不一致 |
| 32 | ベーススナップショット不一致 |
| 40 | 保存・出力エラー |

通常のpartialは終了コード0だが、`status=partial`と各値のavailabilityで必ず区別できる。`--require-complete`で必須範囲が未完了の場合は、部分スナップショットではなく`status=error`の封筒を返し、終了30とする。
エージェントは終了コードだけでなく`status`を確認する。

### 2.4 結果サイズ制御

| オプション | 効果 |
|---|---|
| `--summary` | entity別レコードを省き、集計とdiagnostics件数だけを返す |
| `--changed-only` | 差分解析で`unchanged`以外の差分だけを返す |
| `--metric ID[,ID...]` | 指定metricだけを返す。カタログにないIDは終了コード10。カタログにあるが`catalog_status=planned`のIDは`unsupported` diagnosticを返す |

省略したレコードの件数は`result.omitted_count`で返す。黙って切り詰めない。
出力制御は保存済みスナップショットの内容を変更しない。

## 3. Skill

`.github/skills/legacy-c-metrics/SKILL.md`に、エージェント向けの手順（解析、差分解析、カタログ参照、partialの読み方）を記載する。

- Skill内のコマンド例はコードブロックとして機械抽出できる形式で書く
- CIはSkillのコマンド例をfixtureに対して実行し、終了コードと封筒スキーマを検証する
- Skillと`lcm --help`の内容が食い違う変更はCIで失敗させる

## 4. 拡張境界

### 4.1 内部インターフェース

| インターフェース | 役割 | 実装場所 |
|---|---|---|
| Input | 解析・差分入力の取得と正規化 | `lcm-config`、`lcm-diff` |
| Frontend | 解析エンジン呼び出し（C ABI） | `lcm-cpp-bridge` |
| Metric | metric IDごとの計算またはderived定義 | C++ `metrics`、カタログ |
| Evidence | 外部証跡の取り込み | `lcm-evidence` |
| Reporter | 出力形式への変換 | `lcm-report` |

各インターフェースは`interface_version`を持ち、実装は対応するmetric ID・入力種別などのcapabilityを宣言する。
インターフェース型は`lcm-core`に置く。

### 4.2 登録

- 1.0の実装はすべてコンパイル時に静的登録する。動的ロード、外部プロセスplugin、任意コード評価はしない
- 外部plugin transportとsandboxの方式は1.0の対象外とし、必要になった時点で別ADRで決める

### 4.3 宣言型derived metric

カタログは、同一entity・同一build profileの他metric値だけを入力とする算術式でmetricを定義できる。

- 演算は`+`、`-`、`*`、`/`と括弧のみ
- 入力のいずれかがavailableでない場合、結果は数値を持たず、最初の非available入力の`unavailable_reason`を引き継ぐ
- 除数0の結果はnull
- 異なるentityやprofileを跨ぐ式は書けない（集約は`lcm-aggregate`の責務）

### 4.4 明示エラー

| 事象 | 扱い |
|---|---|
| 未知metric ID | 終了コード10 |
| interface_version・スキーマ版の不一致 | 終了コード10。読み替えない |
| 拡張が契約外の出力を返した | 終了コード20。部分的に採用しない |

## 5. 非対象

- MCP server、remote実行、LLM API呼び出し
- 1.0での任意native plugin読み込み

## 6. 検証

- 封筒・終了コードのcontract testをWindows/Linux/macOSのCIで実行する
- partial結果を`status=complete`として出力しないことをfixtureで検証する
- Skillのコマンド例をCIで実行する
