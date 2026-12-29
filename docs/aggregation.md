# グルーピング・集計仕様

文書番号: LCM-AGG-001
状態: Draft

## 1. 目的

メトリクスを関数・ファイル・ディレクトリ・モジュール・リポジトリ単位で集計し、
ビルド構成と解析スコープを混同せずに比較できるようにする。
NFR-003の100万物理LOCは入力規模の測定条件であり、この仕様の集約ポリシーやビルド構成の扱いは変更しない（ADR-015）。

## 2. グルーピング次元

| 次元 | 値の例 | 説明 |
|---|---|---|
| scope | S/P/M/E/D/I/C/EMB/EXT | メトリクスが測った層 |
| entity | function/macro/file/directory/module/repository | 集約対象単位 |
| build profile | target-a/debug/arm-none-eabi | コンパイル構成 |
| snapshot | commit、タグ、スナップショットID | 時系列点 |
| metric | S_COMPLEXITY、PP_BRANCH_COUNT等 | 指標 |
| source path | `src/driver/spi.c` | 正規化リポジトリ相対パス |
| module | `hal`、`bootloader` | ユーザー定義論理コンポーネント |
| spelling origin | source_file/macro_replacement/builtin_or_generated/unresolved | 構造の起源 |
| activation | unconditional/selected_conditional_arm/condition_unknown | 条件選択の根拠 |
| evidence status | measured/estimated/unknown | 証拠状態 |

複数の次元を同時に指定し、pivot可能な集計結果を生成する。

## 3. 集計階層

```text
function
  -> file
  -> directory
  -> module
  -> repository
```

ディレクトリはリポジトリ相対パスの親子関係から算出する。
モジュールは`lcm.toml`で明示的に定義し、ディレクトリ規則から推測しない。

同じファイルが複数モジュール規則に一致する場合は設定エラーとし、
明示的な重複許可がある場合のみ重複集計する。

## 4. 集約統計

### 4.1 加算可能な指標

カウント、LOC、複雑度ポイントなど、対象集合の合計として意味を持つ指標:

```text
sum
```

例: 関数複雑度合計、マクロ数、分岐数、SLOC。

### 4.2 分布統計

関数単位複雑度、関数LOC、ネスト深度等:

```text
sum
min
max
mean
median
p90
p95
count_above_threshold
top_n
```

`mean`は対象件数と一緒に返す。空集合の平均は0ではなく`null`とする。

`median`・`p90`・`p95`は昇順に並べた対象集合の最近順位の値（ADR-040）。`count_above_threshold`と`top_n`は作らない（ゲートと`--group-by function`の並べ替えで足りる）。

### 4.3 比率・密度

比率を子要素比率の単純平均で集約しない。

```text
group_ratio = sum(numerator) / sum(denominator)
```

例:

- コメント比率 = 合計CLOC / 合計LOC
- 固定幅型比率 = 固定幅整数型数合計 / 整数型宣言数合計
- マクロ追跡率 = resolved合計 / (resolved合計 + unresolved合計)

分母が0なら値は`null`となる。

### 4.4 最大・最小・範囲

メトリクス定義の最大/最小を集約し、単一のメトリクス値と統計要約を混在させない。

```text
max_complexity: max(function_complexity)
total_complexity: sum(function_complexity)
mean_complexity: mean(function_complexity)
```

## 5. ビルド構成の扱い

ビルド構成は独立した第一級次元とする。

既定動作:

- EおよびE由来値は構成ごとに別レコードで出力
- 異なる構成間で自動的に合算しない
- 未指定の構成集約は`error`または分割出力
- 明示的な集約要求時のみmin/max/mean/rangeを計算
- worst profileはメトリクス名、値、プロファイルIDを一緒に返す

例:

```text
group by directory, build_profile, scope
```

一つのソースファイルを複数構成で解析しても、ソースLOCやS-complexityを構成数分重複加算しない。
Eは構成ごとに保持する。必要な場合、明示的な`source_view`または`effective_view`を選択する。

## 6. ヘッダーと翻訳単位

ヘッダー定義が複数翻訳単位に展開されると、Effective ASTには利用コンテキストごとの値が現れる。
これを一つのファイル値として扱うと、二重計上または設定依存の欠落が起こる。

そのため、以下の帰属方式を選択可能にする。

| view | 帰属 | 用途 |
|---|---|---|
| `source_owner` | 物理ファイル・関数定義元へ帰属 | ソース資産・保守性集計 |
| `translation_unit` | コンパイル単位とプロファイルへ帰属 | 実効コード・ビルド負荷分析 |
| `both` | 両方を別ビューとして出力 | 全体監査 |

同一メトリクスのビューを混ぜた集計は禁止する。

## 7. CLIインターフェース案

```text
lcm report \
  --snapshot <id> \
  --group-by directory \
  --metric S_COMPLEXITY,E_COMPLEXITY,D_COMPLEXITY \
  --stats sum,max,mean,p95 \
  --profile target-a \
  --format json
```

差分:

```text
lcm compare --db metrics.db --base <base-id> --head <head-id>
lcm gate --config lcm.toml --db metrics.db --snapshot <head-id> --base <base-id> --format sarif
```

`--profile`を指定せず複数のprofileがある場合、E/Dの結果はprofile別に分割する。

## 8. `lcm.toml`モジュール規則例

```toml
[[modules]]
id = "hal"
paths = ["src/hal/**", "include/hal/**"]

[[modules]]
id = "bootloader"
paths = ["src/boot/**"]
```

パスはリポジトリ相対、POSIX区切りへ正規化する。
シンボリックリンク解決後のパスがリポジトリ外へ出る場合、既定で除外する。

## 9. 出力モデル

```json
{
  "group": {
    "entity": "directory",
    "path": "src/hal/spi",
    "module": "hal",
    "scope": "E",
    "build_profile_id": "target-a"
  },
  "metric_id": "E_COMPLEXITY",
  "stats": {
    "sum": 31,
    "max": 9,
    "mean": 5.17,
    "p95": 9,
    "entity_count": 6
  },
  "evidence": {
    "measured_count": 6,
    "unknown_count": 0,
    "not_available_count": 0,
    "excluded_count": 1
  },
  "worst_profile": [
    {"metric_id": "E_COMPLEXITY", "stat": "sum", "value": 31, "build_profile_id": "target-a"}
  ]
}
```

G1の`lcm report`の入力・集合規則・`evidence`・`worst_profile`はADR-021による。各行は常にscopeとbuild profileで分かれるので、`--group-by`には集計単位（`function`/`macro`/`record`/`variable`/`file`/`directory`/`repository`。`module`はADR-040（`--config`の`[[modules]]`）。`macro`はADR-031、`record`はADR-054）だけを書く。

まとめ方の決まっていない集約分類（profile statistic、distinct set、graph-derived、内部countのないratio）は、値を持つentityそのものの単位でだけ行を出し、保存した値・可用性・理由をそのまま1行にする（`stat`は`sum`）。それより粗い単位は`unsupported_aggregation`（ADR-094）。どのentityの値かはカタログの`entity_kinds`による。

## 10. 増分差分との統合

差分解析はbase/headの両方を同じグループ規則・同じ集約定義で評価する。

```text
group_delta = aggregate(head entities) - aggregate(base entities)
```

ただし比率は差を単純に引かず、base/headの分子・分母と各比率を併記する。
追加・削除された関数は該当グループの統計へ含め、移動・リネームが曖昧な場合は別集計としてマークする。

## 11. テスト要件

- 深いディレクトリ階層
- 同じファイルの複数ビルド構成
- ヘッダーの複数翻訳単位利用
- モジュール規則の重複
- 分母0の比率
- null/unknownを含む集計
- 追加・削除・移動を含むdiff集計
- 比率の加重集計
- 構成を跨ぐ誤集計が起きないこと

## 12. 規範的な集計例

対象関数値が`[1, 4, 9]`の場合:

```text
sum=14, min=1, max=9, mean=14/3
median=4, p90=9, p95=9 (nearest-rank)
```

coverage分子/分母がそれぞれ`1/2`と`1/8`の場合、group coverageは`2/10=0.2`。
子比率`0.5`と`0.125`の算術平均`0.3125`は採用しない。

分母が0、または対象集合が空なら`null`とし、0へ置換しない。
