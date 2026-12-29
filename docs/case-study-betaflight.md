# 実例: Betaflight 2026.12.2 を `lcm` で解析する

公開されている組み込みCのファームウェアを `lcm` で最初から最後まで解析した記録（[Issue #85](https://github.com/tya5/legacy-c-metrics/issues/85)）。都合の悪い結果もそのまま載せる。一つのプロジェクトの結果で、一般の精度ではない。

## 1. 結果の要約

- **構成ごとの違いは見える。** 3構成のうち2つ以上でEが出るBetaflight自身の関数4685個のうち、52個は構成でEが違う。`RCC_ClockCmd` は F405 で4、F745 で13、H743 で28（Lizardは42の一つだけ）。
- **技術的負債の上位10件は、この規則では `lcm` が Lizard に劣った。** 本物と判定したのは `lcm` 8件、Lizard 10件。重なりは1件。Lizardの上位は大きい関数がそろい、すべて保守上の問題を具体的に言えた。
- **割り込みの判定は、名前の指定に頼っている。** Cの本体を持つベクターテーブルのハンドラーは全部ISRと判定したが、根拠はすべて `isr_names` の名前で、指定しなければ0件。
- **解析の途中で `lcm` の不具合が見つかった。** 直してから全部やり直した（§7）。

## 2. 対象と版

| 項目 | 内容 |
|---|---|
| 対象 | [Betaflight 2026.12.2](https://github.com/betaflight/betaflight/tree/2026.12.2)（`f2dcc029b93038e3bb7db1f6add578cea8463cbb`） |
| 比較の元 | [2026.12.1](https://github.com/betaflight/betaflight/tree/2026.12.1)（`f788303e009a5d3b5f151345db622bd756b0b7e0`） |
| 構成 | `STM32F405`、`STM32F745`、`STM32H743` |
| `lcm` | `f75a4c650914b6f6be3816503f11e7fe06c554ea`（表示される版は0.2.0）、Clang 18.1.8 |
| コンパイラ | Arm GNU Toolchain 16.2.Rel1（`arm-none-eabi-gcc` 16.2.1） |
| Lizard | 1.26.2 |
| 環境 | macOS 26.3.1（Apple Silicon、メモリ8 GB）、GNU Make 3.81 |

Betaflightが指定するコンパイラは13.3.1で、ここでは16.2.1を使ったため `GCC_REQUIRED_VERSION` を上書きした。公式のビルドと同じ結果になるとは限らない。

## 3. 再現手順

対象のソースはこのリポジトリに置かない。使ったスクリプトは付録にある。

1. 2つのタグを別々のディレクトリに取得し、サブモジュール `src/config` と `lib/modules/dronecan/libcanard` を初期化する。変更回数を数えるため、2024-12-11より前からの履歴が要る。
2. 各タグの3構成をビルドし、`.su` と `compile_commands.json` を作る（`$t` は構成名）。

   ```sh
   make -j4 TARGET=$t GCC_REQUIRED_VERSION=16.2.1 EXTRA_FLAGS=-fstack-usage EXTRA_LD_FLAGS=-fstack-usage V=1
   mkdir -p ../su/$t && cp obj/main/betaflight_$t.elf.ltrans*.su ../su/$t/
   make -n -B -j1 TARGET=$t GCC_REQUIRED_VERSION=16.2.1 EXTRA_FLAGS=-fstack-usage EXTRA_LD_FLAGS=-fstack-usage V=1 > ../$t.dry.log
   python3 ccdb.py ../$t.dry.log "$PWD" ../cc/$t/compile_commands.json
   ```

   ビルドのログを並列に取ると行が混ざるので、コンパイルコマンドは直列の `make -n` から取った。
3. `lcm` をビルドする: `git checkout f75a4c6 && cargo build --release -p lcm-cli`（LLVM 18.1.8）。
4. `lcm.toml` を置く（`cc/`・`su/` と同じディレクトリ。2つのタグで同じ内容）。

   ```toml
   [embedded]
   isr_names = ["*_IRQHandler", "*_Handler"]
   register_types = ["*_TypeDef"]

   [rules]
   banned_apis = ["gets", "strcpy", "sprintf"]
   fail_on = ["lcm:banned-api"]

   [[gate.rules]]
   metric = "S_COMPLEXITY"
   entity = "function"
   max = 15

   [[gate.rules]]
   metric = "E_COMPLEXITY"
   entity = "function"
   max = 15

   [[profiles]]
   name = "STM32F405"
   compile_commands = "cc/STM32F405/compile_commands.json"
   system_include = ["/Applications/ArmGNUToolchain/16.2.rel1/arm-none-eabi/arm-none-eabi/include"]
   stack_usage = ["su/STM32F405"]
   # STM32F745、STM32H743 も同じ形
   ```

5. 2026.12.1、2026.12.2 の順に同じDBへ解析し、結果を読む。

   ```sh
   lcm analyze --root . --config ../lcm.toml --profile-stats --jobs 2 --cache-max-size 8GiB --db lcm.sqlite > analysis.json
   lcm report   --db lcm.sqlite --snapshot 2 --group-by file --metric S_COMPLEXITY,E_COMPLEXITY
   lcm findings --db lcm.sqlite --snapshot 2 --config ../lcm.toml
   lcm gate     --db lcm.sqlite --config ../lcm.toml --snapshot 2 --base 1
   lcm compare  --db lcm.sqlite --base 1 --head 2
   ```

6. Betaflight自身のファイルを分け、順位とLizardを出す。

   ```sh
   python3 own.py betaflight > own.txt
   python3 rank.py analysis.json own.txt rank.json
   cd betaflight && lizard --csv -l c $(awk '$1=="own"{print $2}' ../own.txt) > ../lizard.csv && cd ..
   python3 lizard_top.py rank.json lizard.csv own.txt lizard-top.json
   python3 commits.py betaflight 2026.12.2 2024-12-11 パス:開始行:終了行 ...
   ```

### 所要時間と出力の大きさ

| 命令 | 時間 | 最大メモリ |
|---|---|---|
| `analyze`（1タグ、3構成） | 約6分 | 約550 MB |
| `report`（ファイル） / `findings` | 約33秒 / 35秒 | 約550 MB |
| `gate --base` / `compare` | 約96秒 / 58秒 | 約1.0 GB / 1.1 GB |

普段の使い方は、`--db` に保存して `--summary` を付ける形（ADR-088）。標準出力は件数と `snapshot_id` だけになり、詳細は `report` などでDBから読む。

```sh
lcm analyze --root . --config ../lcm.toml --profile-stats --db lcm.sqlite --summary
```

2026.12.2で出力は8,424バイトだった（キャッシュがある状態で約62秒）。

ここでは順位のスクリプトが全部の値を使うので、`--summary` を付けずに全件のJSONを標準出力に出した。このJSONは2026.12.2だけで約3.3 GB、2タグを入れたSQLiteは約3.4 GBになる。JSONは一度に読み込めず、付録のスクリプトはファイルごとに読む。

## 4. 実例

### 選び方

3構成のうち2つ以上でEが出るBetaflight自身の関数4685個のうち、値が構成で違うのは52個。この一覧から、Lizardの値があるものを作業者が読んで選んだ。機械的な抽出ではない。展開前と展開後の値が違うだけの関数は数えていない。次の3つは、差の出かたが違うものにした。

### 4.1 `bbDMAClearFlags`: この3構成では本体は1行、H743だけ分岐が多い

[dshot_bitbang_impl.h#L396-L408](https://github.com/betaflight/betaflight/blob/2026.12.2/src/platform/common/stm32/dshot_bitbang_impl.h#L396-L408)

| | F405 | F745 | H743 |
|---|---|---|---|
| Lizard | 2 | 2 | 2 |
| `lcm` S | 1 | 1 | 1 |
| `lcm` E | 3 | 3 | 7 |
| `lcm` D | 2 | 2 | 6 |

本体には `#if defined(UM324xF)` があり、UM324xF用の側は `DMA_CLEAR_FLAG` の呼び出しが5行ある。ここで解析した3構成は `#else` の側の1行だけがコンパイルされる。

- **差を作ったもの:** 呼び出している `DMA_CLEAR_FLAG` マクロが、H7用と、それ以外用の別の定義（[dma.h](https://github.com/betaflight/betaflight/blob/2026.12.2/src/platform/STM32/include/platform/dma.h#L117-L163)）。
- **ソースで確かめたこと:** H7の定義はBDMAかどうかを含む3方向の分岐で、引数を変換する `DMA_TO_BDMA_FLAGS` に三項演算子が3つある。F405・F745の定義は2方向の分岐。マクロを包む `do { } while (0)` も `lcm` はループ1点に数える（ADR-004。回らないループなので、この1点は読む負担を表さない。`E_MACRO_BODY` に分かれて出る）。
- **呼び出し側の本文からは分からないこと:** 同じ1行が、H743では別の制御の流れになる。

### 4.2 `RCC_ClockCmd`: 一つの数（42）は、どの構成の値でもない

[rcc_stm32.c#L24-L225](https://github.com/betaflight/betaflight/blob/2026.12.2/src/platform/STM32/rcc_stm32.c#L24-L225)

| | F405 | F745 | H743 |
|---|---|---|---|
| Lizard | 42 | 42 | 42 |
| `lcm` S | 34 | 34 | 34 |
| `lcm` E | 4 | 13 | 28 |
| うち `E_MACRO_BODY` | 0 | 8 | 18 |
| `lcm` `NESTING_DEPTH`（E） | 1 | 3 | 3 |

- **差を作ったもの:** `USE_HAL_DRIVER` の有無と、`switch` の中のMCUごとの `#if`。
- **ソースで確かめたこと:** F405はStdPeriphの分岐で `case` が3つ（E = 1 + 3）。F745はHALの分岐で `case` が4つ、各 `case` がマクロ `__HAL_RCC_CLK`（`if` と `do-while(0)`）を展開する（1 + 4×3）。H743は `case` が9つ（1 + 9×3）。
- **読み取れること:** 直すときに確かめる分岐の数は、対象のMCUで7倍違う。`switch` に `default` がないので、その構成でコンパイルされないバスを渡すと何もしない。

### 4.3 `max7456Init`: 古いMCUのほうが分岐が多い

[max7456.c#L345-L449](https://github.com/betaflight/betaflight/blob/2026.12.2/src/main/drivers/max7456.c#L345-L449)

| | F405 | F745 | H743 |
|---|---|---|---|
| Lizard | 12 | 12 | 12 |
| `lcm` S | 12 | 12 | 12 |
| `lcm` E | 20 | 20 | 8 |
| うち `E_MACRO_BODY` | 8 | 8 | 0 |

- **差を作ったもの:** `#if defined(USE_OVERCLOCK)`。[platform.h](https://github.com/betaflight/betaflight/blob/2026.12.2/src/platform/STM32/include/platform/platform.h) はF40x/F411とF7で定義し、H7では定義しない。
- **ソースで確かめたこと:** このブロックに、`case`・`default` のラベル4つと、`DEBUG_SET` マクロ（`do { if ... } while (0)`）の呼び出し4つがある。差の12は4 + 8で合う。
- **注意:** 8点のうち4点は、回らない `do-while(0)` の分。

### 当てはまらなかった候補

- **展開前と後の違いだけの関数:** 数えない。
- **`spiInternalStartDMA`**（[bus_spi_ll.c#L512](https://github.com/betaflight/betaflight/blob/2026.12.2/src/platform/STM32/bus_spi_ll.c#L512-L712)、S=4、E は F745 で8、H743 で27）: Lizardはこのファイルの373行より後の関数を一つも出さず、比べる値がないので実例にしなかった。
- **F745の割り込みの値:** 構成ごとの利用不可の理由が見える例だが、`lcm` が値を出せない例でもある（§5）。

## 5. 割り込みの判定

各構成のスタートアップファイルのベクターテーブルと、`ISR_COMPLEXITY` が出た関数を全件比べた。関数名はClangが見る名前で対応させた（`TIMx_IRQHandler` はマクロで `TIM7_IRQHandler` になる）。「Cの本体がある」は、ELFのシンボルが `Default_Handler` と違う番地にあること。

| | F405 | F745 | H743 |
|---|---|---|---|
| ベクターテーブルの名前 | 92 | 105 | 148 |
| うち本体がある | 56 | 57 | 71 |
| ISRと判定し、テーブルにある | 55 | 56 | 70 |
| 見逃し | 1 | 1 | 1 |
| ISRと判定し、テーブルにない | 7 | 21 | 23 |
| 根拠が名前（`isr_names`） | 62/62 | 77/77 | 93/93 |
| 根拠が属性など | 0 | 0 | 0 |
| `isr_names` なしの判定数 | 0 | 0 | 0 |

- **見逃し1件** は3構成とも `Reset_Handler`。アセンブリで書かれ、`lcm` はCだけを解析する。
- **テーブルにない判定** は、どれも名前がパターンに当たった関数。ベクターのハンドラーから呼ばれる `HAL_*_IRQHandler`、DMAのコールバックとして登録する関数（`motor_DMA_IRQHandler`、`WS2811_DMA_IRQHandler` など）、`EXTI_IRQHandler`、`USBD_OTG_ISR_Handler`、F405の `TIM6_IRQHandler`・`TIM8_UP_IRQHandler`（F405のテーブルの名前と違う）、`Error_Handler`（割り込みではない）。割り込みの中で動くものと動かないものが混ざる。ベクターテーブルを基準にすると誤検出で、この表はその区別をしていない。
- **値を出せないもの:** F745だけ、69個の関数の `ISR_COMPLEXITY` と21ファイルの `ISR_COUNT` が `unknown/unsupported_language_extension`。F7では `FAST_CODE` がGCCの `optimize()` 属性を含む（`platform.h` の `ITCM_RAM_OPTIMISATION`）。`lcm` の出力は属性の名前を示さないので、利用者は自分で探すことになる。
- 上の一致は、名前の指定が合っていたことを示す。名前以外の根拠で割り込みを見つける力は、この対象では確かめられていない。

## 6. 利用可能な値と利用不可の理由

Betaflight自身の、ソースに定義がある関数6115個の全指標・全構成の値（788,835個）。

| 状態 | 理由 | 値の数 | 割合 |
|---|---|---|---|
| `available` | | 526,366 | 66.7% |
| `not_applicable` | | 157,230 | 19.9% |
| `not_available` | `missing_evidence` | 47,830 | 6.1% |
| `not_available` | `missing_build_profile` | 35,280 | 4.5% |
| `not_available` | `missing_api_list` | 14,239 | 1.8% |
| `unknown` | `indirect_call_path` | 4,610 | 0.6% |
| `unknown` | `recursive_call_path` | 2,453 | 0.3% |
| `unknown` | `external_call_path` | 493 | 0.1% |
| `unknown` | `unsupported_language_extension` | 138 | 0.0% |
| `unknown` | `inclusion_dependent` | 100 | 0.0% |
| `unknown` | `unproven_source_structure` | 70 | 0.0% |
| `unknown` | `unbounded_dynamic_stack` | 24 | 0.0% |
| `unknown` | `ambiguous_source_range` | 2 | 0.0% |

- `missing_evidence` は、カバレッジを渡していないことと、`.su` に行がない関数（インライン化など）。
- `missing_api_list` は `blocking_apis` を設定していないため。
- **呼び出しの経路の指標は欠けが多い。** `CALL_CHAIN_DEPTH` が利用可能なのは18345値のうち9498（間接呼び出し3076、再帰1665）。
- **`FAN_IN`** が利用可能なのは18345値のうち14242（該当なし3095、`missing_build_profile` 1008）。順位の対象6115個のうち1052個は全構成で出ない。
- `compare` は1363行、`gate --base` は新規1関数（`cliMotorMix`、S 15→17、E 15→19）と悪化1関数（`processRcCommand`、E 24→25）を失敗にした。しきい値15を超える既存の違反はSが408、Eが958（構成ごとに数える）。Eの検査は14681値が対象外（利用不可か該当なし）。
- `findings` は禁止API `strcpy` の呼び出しが構成ごとに24件、`-Wconditional-uninitialized` が13件。中身は確かめていないので、不具合の数とは言えない。

## 7. 技術的負債の候補

### 規則（順位を見る前に決めた）

- 対象: `src/main` と `src/platform` の、ヘッダーコメントに「part of Cleanflight / Betaflight」があるファイルの、ソースに定義がある関数。3構成を入れた一つのスナップショットにあるもの。6115個。
- `E_MAX`、`NESTING_DEPTH`（E）、`D_COMPLEXITY`、`E_RANGE`、`P_COMPLEXITY`、`FAN_IN` のうち上位5%に入る指標の数が多い順。同数なら `E_MAX` の大きい順、パス、開始行。`D_COMPLEXITY`・`NESTING_DEPTH`・`FAN_IN` は構成の中の最大。
- 上位5%: 値がある関数の数をNとして、自分より大きい値の関数が0.05×N未満で、値が最小値より大きい。
- Lizardの循環的複雑度の上位10件は、両方の道具にある6021個から選ぶ。
- 本物: 保守で困ることを具体的に言えるもの。数が大きいだけのものは本物としない。

**規則は順位を見る前に決めた。順位を 0625b70 で一度計算した後、[#92](https://github.com/tya5/legacy-c-metrics/issues/92) の不具合が見つかったので、直した版で同じ規則のまま全部やり直した。** #92 は、`__typeof__`・`__auto_type`・`__atomic_*` を含む関数のEがすべて利用不可になる不具合で、`MIN`・`MAX` を使う大きい関数が順位から漏れていた。直す前後で、Eが `unresolved_effective_structure` の自身の関数は141個から0個、`E_MAX` が出る関数は4921個から5062個になった。

指標ごとに値がなく外れた関数の数: `E_MAX` 1053、`NESTING_DEPTH` 1053、`D_COMPLEXITY` 1055、`E_RANGE` 1053、`P_COMPLEXITY` 0、`FAN_IN` 1052。上位5%の下限: `E_MAX` 15、`NESTING_DEPTH` 3、`D_COMPLEXITY` 1、`E_RANGE` 1、`P_COMPLEXITY` 4、`FAN_IN` 10。

`lcm` と Lizard の対応: `lcm` だけの関数94個、Lizardだけの関数3002個。Lizardは指定した全ファイルを読み、`lcm` は3構成の `compile_commands.json` にあるファイルとそこから読むヘッダーだけを解析するので、ほかのMCU向けのファイルなどがLizardだけに出る。

判定は、AIの作業者1人（Claude）がソースを読んで行った。指標の計算にAIは使わないが、この判定は人の確認を経ていない主観である。「境界」は、基準を厳しくすれば本物としない可能性があるもの。変更回数は2024-12-11からタグまでのコミット数（関数の行 / ファイル）で、順位には使っていない。

### `lcm` の上位10件

| 順 | 関数 | 指標数 | `E_MAX` | 変更回数 | 判定と理由 |
|---|---|---|---|---|---|
| 1 | [`validateAndFixGyroConfig`](https://github.com/betaflight/betaflight/blob/2026.12.2/src/main/config/config.c#L639-L756) | 5 | 28 | 4 / 22 | 本物。名前はジャイロの設定だが、モーターの周期の制約と、レート・PID・バッテリーの各プロファイルの読み込みもする |
| 2 | [`RCC_ClockCmd`](https://github.com/betaflight/betaflight/blob/2026.12.2/src/platform/STM32/rcc_stm32.c#L24-L225) | 5 | 28 | 4 / 6 | 本物（境界）。MCUごとの `case` の並びを `RCC_ResetCmd` にも同じ形で持つので、バスの追加は2か所。対象外のバスは黙って何もしない |
| 3 | [`spiInternalStartDMA`](https://github.com/betaflight/betaflight/blob/2026.12.2/src/platform/STM32/bus_spi_ll.c#L512-L712) | 5 | 27 | 7 / 15 | 本物。フラグを消す・止める・割り込みを許可する・初期化する・有効にする、の同じ手順がDMAの種類ごとに繰り返される |
| 4 | [`blackboxWrite`](https://github.com/betaflight/betaflight/blob/2026.12.2/src/main/blackbox/blackbox_io.c#L113-L171) | 5 | 16 | 2 / 3 | 本物でない。出力先の単純な `switch` とデバッグの集計 |
| 5 | [`motor_DMA_IRQHandler`](https://github.com/betaflight/betaflight/blob/2026.12.2/src/platform/STM32/pwm_output_dshot_hal.c#L184-L215) | 5 | 16 | 1 / 12 | 本物（境界）。`if` の開き括弧と閉じ括弧が別々の `#ifdef` にあり、別ドライバーの同名の関数と同じ流れを持つ |
| 6 | [`spiInternalStopDMA`](https://github.com/betaflight/betaflight/blob/2026.12.2/src/platform/STM32/bus_spi_ll.c#L714-L810) | 5 | 15 | 5 / 15 | 本物。止める手順がDMAの種類ごとに繰り返され、一部は途中で `return` する |
| 7 | [`bbDecodeTelemetry`](https://github.com/betaflight/betaflight/blob/2026.12.2/src/platform/STM32/dshot_bitbang.c#L583-L645) | 5 | 15 | 4 / 18 | 本物でない。モーターごとの復号という一つの仕事。深さはデバッグ用マクロの分が大きい |
| 8 | [`mspProcessInCommand`](https://github.com/betaflight/betaflight/blob/2026.12.2/src/main/msp/msp.c#L3057-L4744) | 4 | 295 | 39 / 71 | 本物。命令ごとの解析・範囲検査・設定の反映が一つの関数にあり、長さによる版の分岐が多い |
| 9 | [`cmsDrawMenuEntry`](https://github.com/betaflight/betaflight/blob/2026.12.2/src/main/cms/cms.c#L399-L627) | 4 | 88 | 1 / 4 | 本物。数値の型ごとの6つの分岐が型以外同じで、直しは6か所になる |
| 10 | [`scheduler`](https://github.com/betaflight/betaflight/blob/2026.12.2/src/main/scheduler/scheduler.c#L503-L847) | 4 | 85 | 3 / 9 | 本物。リアルタイムの実行、ジャイロとの周期合わせ、統計、タスクの選択が一つの関数にある |

### Lizardの上位10件

| 順 | 関数 | CCN | `lcm` の順位 | 変更回数 | 判定と理由 |
|---|---|---|---|---|---|
| 1 | [`mspProcessInCommand`](https://github.com/betaflight/betaflight/blob/2026.12.2/src/main/msp/msp.c#L3057-L4744) | 363 | 8 | 39 / 71 | 本物（上と同じ） |
| 2 | [`mspProcessOutCommand`](https://github.com/betaflight/betaflight/blob/2026.12.2/src/main/msp/msp.c#L1186-L2390) | 198 | 50 | 36 / 71 | 本物（境界）。命令ごとの直列化が一つの関数にあり、受ける側と並びを合わせ続ける必要がある |
| 3 | [`processRxModes`](https://github.com/betaflight/betaflight/blob/2026.12.2/src/main/fc/core.c#L1025-L1412) | 151 | 55 | 16 / 31 | 本物。自動解除、飛行モードの切り替え、テレメトリー、VTXが一つにあり、高度・位置・自動操縦の条件が似た形で繰り返される |
| 4 | [`validateAndFixConfig`](https://github.com/betaflight/betaflight/blob/2026.12.2/src/main/config/config.c#L217-L637) | 146 | 52 | 17 / 22 | 本物。無関係な設定の修正が並ぶ。受信方式の排他は方式ごとに書かれ、方式の追加は全部の直しになる |
| 5 | [`mspFcProcessOutCommandWithArg`](https://github.com/betaflight/betaflight/blob/2026.12.2/src/main/msp/msp.c#L2520-L3032) | 119 | 56 | 11 / 71 | 本物。再起動の制御、複数命令の詰め合わせ、各データの直列化が一つにある |
| 6 | [`processSmartPortTelemetry`](https://github.com/betaflight/betaflight/blob/2026.12.2/src/main/telemetry/smartport.c#L522-L903) | 118 | 53 | 1 / 3 | 本物（境界）。MSPの受信と応答、送る項目の順番、値の符号化が一つにある。項目ごとの分岐の多くは単純 |
| 7 | [`renderOsdWarning`](https://github.com/betaflight/betaflight/blob/2026.12.2/src/main/osd/osd_warnings.c#L174-L593) | 116 | 58 | 18 / 19 | 本物。警告の優先順位が並び順だけで決まり、同じ後処理が警告の数だけ繰り返される |
| 8 | [`cmsHandleKey`](https://github.com/betaflight/betaflight/blob/2026.12.2/src/main/cms/cms.c#L1058-L1378) | 112 | 51 | 0 / 4 | 本物。数値の型ごとの分岐が型以外ほぼ同じ |
| 9 | [`pidController`](https://github.com/betaflight/betaflight/blob/2026.12.2/src/main/flight/pid.c#L1160-L1657) | 110 | 57 | 18 / 36 | 本物。水平モードの状態、励振信号、P・I・D・FFの計算、起動制御が一つにある |
| 10 | [`esc4wayProcess`](https://github.com/betaflight/betaflight/blob/2026.12.2/src/main/io/serial_4way.c#L445-L945) | 107 | 54 | 0 / 6 | 本物。通信の枠組みと命令の実行が一つにあり、方式ごとの `switch` が命令の数だけ繰り返される |

### 結果

| | `lcm` | Lizard |
|---|---|---|
| 本物 | 8 / 10 | 10 / 10 |
| 境界を本物としない場合 | 6 / 10 | 8 / 10 |
| 片方だけが上位に出した本物 | 7 | 9 |
| 重なり | 1（`mspProcessInCommand`） | |

- **この順位の規則は、保守の問題を探す道具としてLizardの単純な上位10件に勝たなかった。** 上位5%に入る指標の数で並べるので、小さくても多くの指標に少しずつ当たる関数が、巨大な関数より上に来る。`E_MAX` が295の関数を除けば、Lizardの上位10件は `lcm` の順位では50位台に並ぶ。
- **`lcm` だけが出せたもの:** `spiInternalStartDMA`・`spiInternalStopDMA` はLizardが関数として認識せず、Lizardの順位には現れようがない。構成で値が大きく変わる `RCC_ClockCmd` も、`lcm` の上位にだけある。
- **変更回数:** 本物とした関数には、2年間の変更が0回のもの（`cmsHandleKey`、`esc4wayProcess`）もある。複雑さと、よく直す場所は一致しない。
- 規則と対象は結果を見て変えていない。

## 8. 読み取れること・読み取れないこと

読み取れること:

- 公開の手順だけで、8 GBの機械で3構成のファームウェアを解析し、保存・比較・品質ゲートまで通せた。
- 一つの数を出す道具では区別できない、構成ごとの分岐の違いと、その原因のマクロ・条件を示せた。
- 値がないときは、0ではなく理由が出る。

読み取れないこと:

- ほかのプロジェクト、ほかのコンパイラ、商用コンパイラでの精度。
- 名前を指定しない割り込みの検出。
- 欠陥の予測。ここの「本物」は保守のしにくさの主観的な判定で、不具合の有無ではない。
- 出力の大きさと時間が実用的かどうか（`--summary` を付けずに全件のJSONを標準出力に出すと約3.3 GBになり、そのままでは人にもエージェントにも読めない。`--summary` を付ければ要約だけになる。SQLiteの大きさは変わらない）。

## 9. グローバル変数を、どこから減らすか（`lcm variables`・`lcm impact`）

[Issue #89](https://github.com/tya5/legacy-c-metrics/issues/89)の五つの問いを、同じBetaflight 2026.12.2と同じ3構成で確かめた。`lcm` はこの節だけ `9ba388fc538672ab979a8633f08fa19fb6b0eef3` を使った（`lcm.toml` は3節と同じ）。数は3構成を合わせたもので、ベンダーのライブラリ（`lib/`）の変数も含む。

### 9.1 命令

```sh
lcm analyze  --root betaflight --config lcm.toml --jobs 2 --cache-dir cache --db lcm.sqlite --summary   # snapshot 1（約5分、DBは約1.5 GB）
lcm variables --db lcm.sqlite --snapshot 1                          # JSON。約11秒
lcm variables --db lcm.sqlite --snapshot 1 --format html
lcm variables --db lcm.sqlite --snapshot 1 --config modules.toml    # モジュールごとの件数
lcm impact    --db lcm.sqlite --snapshot 1 --variable ws2811LedDataTransferInProgress
```

`modules.toml` は `src/main/` の下の各ディレクトリ、`src/platform/`、`lib/` を一つずつ `[[modules]]` にしたもの。

### 9.2 種類ごとの件数

解析したファイルに定義のある変数は2,858個。定義が見つからず分類していない名前（`external_names`）は47個。

| `kind` | 件数 | うち割り込みと共有（true） | 要る作業 |
|---|--:|--:|---|
| `file_private` | 1,284 | 11 | なし（すでに `static`） |
| `constant` | 570 | 0 | なし |
| `single_file` | 371 | 15 | そのファイルへ移して `static` |
| `single_function` | 245 | 1 | 関数の中へ移す |
| `writer_unknown` | 178 | 6 | 誰が書くかを人が確かめる |
| `single_writer_file` | 74 | 2 | 読む側を関数経由にする |
| `multiple_writer_files` | 55 | 12 | 持ち主を決める設計の見直し |
| `never_written` | 46 | 0 | `const` を付ける |
| `never_read` | 24 | 0 | 書き込みごと消す |
| `unreferenced` | 11 | 0 | 消す |
| `undetermined` | 0 | 0 | ― |

**影響の大きい変数（問い1）。** 行は書くファイルの数の順に並ぶ。`lib/` を除く上位は、`debug`（書くファイル53、使うファイル58、使う関数133。調査用の出力配列）、`rssiSource`（12・13・26）、`telemetrySharedPort`（6・9・10）、`detectedSensors`（6・8・12）。

**すぐ狭められる候補（問い3）。** 件数が小さく中身を読める `unreferenced`（11）、`never_read`（24）、`never_written`（46）が最初の一組になる。`lcm variables --kind never_read --format csv` のように取り出す。候補であって、アセンブリ、リンカスクリプト、解析していない構成からの使用は見ていない。

**割り込みとの共有（問い4）。** trueは47個で、そのうち38個は `volatile` ではない。これは「割り込みの側と通常の側の両方から使っている」ことを示すだけで、不具合という意味ではない。

### 9.3 一つの変数から影響範囲まで

`multiple_writer_files` で割り込みと共有するものの一つ、[`ws2811LedDataTransferInProgress`](https://github.com/betaflight/betaflight/blob/2026.12.2/src/main/drivers/light_ws2811strip.c#L53)（`volatile bool`）。`lcm variables` の行は、書くファイル3、使うファイル3、`isr_shared` true。`lcm impact --variable` は、この変数を使う関数を構成ごとに並べる（問い2）。

| 関数 | ファイル | 使い方 | 構成 |
|---|---|---|---|
| `isWS2811LedStripReady` | `drivers/light_ws2811strip.c` | 読む | 3構成 |
| `ws2811UpdateStrip` | `drivers/light_ws2811strip.c` | 読む・書く | 3構成 |
| `ws2811LedStripStartTransfer` | `platform/STM32/light_ws2811strip_hal.c` | 書く | F745・H743 |
| `WS2811_DMA_IRQHandler` | `platform/STM32/light_ws2811strip_hal.c` | 書く | F745・H743 |
| `WS2811_DMA_IRQHandler` | `platform/STM32/light_ws2811strip_stdperiph.c` | 書く | F405 |

この変数の扱いを変えるなら、見る範囲はF405で3関数・2ファイル、F745とH743で4関数・2ファイル。割り込みハンドラが書き、本体側が読む。`limits` は空で、解析した範囲では見落としの原因は見つかっていない。

### 9.4 前との差（問い5）

作業用の複製に、答えが手で分かる変更を入れてsnapshot 2を作った。`core.c` に新しいグローバル変数 `lcmCaseCounter` とそれを書く関数を足し、`tasks.c` にその変数を書く関数を足して、同じ関数で `debugMode`（書くのは `init.c` だけだった）にも書いた。

```sh
lcm variables --db lcm.sqlite --snapshot 2 --base 1
lcm compare   --db lcm.sqlite --base 1 --head 2 --metric VARIABLE_FUNCTION_COUNT,VARIABLE_FILE_COUNT,VARIABLE_WRITER_FILE_COUNT
lcm gate      --db lcm.sqlite --config gate-vars.toml --snapshot 2 --base 1
```

`gate-vars.toml` は「書くファイルは1まで」の規則一つ。

```toml
[[gate.rules]]
metric = "VARIABLE_WRITER_FILE_COUNT"
entity = "variable"
max = 1
```

- `variables --base`: `lcmCaseCounter` は `new` の `multiple_writer_files`、`debugMode` は `changed`（`single_writer_file` から `multiple_writer_files`）。ほかの変数は `existing`、なくなった変数はない。
- `compare`: この2変数の追加と変化が出た。
- `gate`: 終了30。違反123件のうち、失敗に数える `new` は6件（2変数×3構成）で、117件は以前からある `existing`。

### 9.5 ソースを読んで確かめた範囲

全翻訳単位を `arm-none-eabi-gcc -E` で前処理して対象の名前がある行を集め（`lcm` と別の手段）、その行を読んだ。

- 出てきた10種類の `kind` それぞれの先頭3行（出力順）の30行: `kind`、`writer_files`、`files`。
- `isr_shared` がtrueの3行、falseの3行（falseは `constant` の行だけ）。
- `lcm impact` の読み手と書き手: `ws2811LedDataTransferInProgress`、`rssiSource`、`SystemCoreClock`（F7）の3変数。3変数とも、前処理後の行を含む関数を数え直して一覧と突き合わせた（順に5、26、31関数）。

食い違いはなかった。前処理後にだけ現れるファイルは、宣言、定義の行、同じ名前のローカル変数・引数・構造体のmemberだった。

### 9.6 `lcm` が決められなかったことと、使いにくいところ

組と `isr_limits` の数は、[Issue #97](https://github.com/tya5/legacy-c-metrics/issues/97)で出力を直した `ee670b2619cf7c4f36c187d506ed694c355e209c` で取り直した。`kind` の件数と `isr_shared` の値は全行が変わらない。

- **`isr_shared` の false は定数にしか出ない。** 定数でない2,288個のうちtrueが47、残り2,241はnull（判断できない）。理由は `isr_limits` に構成ごとに出る。出たのは `indirect_call` だけで、割り込みの側の関数（F405で28、F745で26、H743で33）に呼び先の分からない呼び出し（関数ポインタなど）がある。「この変数は割り込みと共有していない」とは一つも言えない。
- **`writer_unknown` の178個は、アドレスが渡っている**（うち16個は `volatile` で名前による書き込みもない）。その先の書き込みは追わない。
- **組（`groups`）から変数名へ進める。** 作業のない `constant`・`file_private` は組に入らないので、組は470、入る変数は993。大きい順の先頭は `src/main/cms/cms_menu_vtx_smartaudio.c` の18個（`single_file` 15、`never_read` 2、`never_written` 1）で、`members` に `saCmsBand`・`saCmsChan`・`saCmsDeviceFreq` などの名前と分類が並ぶ。`lcm variables` の出力だけで、直す変数の名前まで進める。
- **マクロが作る変数が候補に混ざる。** `src/` の `single_file` 353個のうち90個は `src/main/pg/` の `_fnv_hash`・`_Copy` などで、`PG_REGISTER` のマクロが名前を作る。一つずつ `static` にはできない。`9ba388f` の行からはマクロ由来と分からなかったが、今は行の `macro` に、名前を作ったマクロが出る（[Issue #97](https://github.com/tya5/legacy-c-metrics/issues/97)）。
- **ベンダーのコードが同じ一覧に入る。** `lib/` の139個は、`--config` のモジュールで分けて読み飛ばす。パスで絞る指定はない。

## 付録A: 順位の対象から外したファイル

`src/main` と `src/platform` の `.c`・`.h` 1563個のうち、ヘッダーコメントに印のない140個。`own.py` は INAV・Baseflight の表記も印として探すが、その表記だけで対象になったファイルは0個。

```text
src/main/common/explog_approx.c
src/main/common/printf.c
src/main/common/printf.h
src/main/common/strtol.c
src/main/drivers/accgyro/accgyro_spi_bmi160.c
src/main/drivers/accgyro/accgyro_spi_bmi160.h
src/main/drivers/flash/flash_w25q128fv.h
src/main/drivers/osd_symbols.h
src/main/drivers/serial_impl.c
src/main/io/frsky_osd.c
src/main/io/frsky_osd.h
src/main/msc/emfat.c
src/main/msc/emfat.h
src/main/msc/usbd_storage_emfat.c
src/main/msc/usbd_storage_sd_spi.c
src/main/msc/usbd_storage_sdio.c
src/main/rx/srxl2.h
src/main/rx/srxl2_types.h
src/platform/APM32/include/platform/usb_msc_storage.h
src/platform/APM32/startup/apm32f4xx_dal_cfg.h
src/platform/APM32/startup/system_apm32f4xx.c
src/platform/APM32/startup/system_apm32f4xx.h
src/platform/APM32/usb/msc/usbd_memory.c
src/platform/APM32/usb/msc/usbd_memory.h
src/platform/APM32/usb/msc/usbd_msc_descriptor.c
src/platform/APM32/usb/msc/usbd_msc_descriptor.h
src/platform/APM32/usb/usbd_board.h
src/platform/APM32/usb/usbd_board_apm32f4.c
src/platform/APM32/usb/vcp/usbd_cdc_descriptor.c
src/platform/APM32/usb/vcp/usbd_cdc_descriptor.h
src/platform/APM32/usb/vcp/usbd_cdc_vcp.c
src/platform/APM32/usb/vcp/usbd_cdc_vcp.h
src/platform/AT32/cdc_desc.h
src/platform/AT32/include/platform/usb_msc_storage.h
src/platform/AT32/msc_desc.h
src/platform/AT32/startup/at32f435_437.h
src/platform/AT32/startup/at32f435_437_clock.c
src/platform/AT32/startup/at32f435_437_clock.h
src/platform/AT32/startup/at32f435_437_conf.h
src/platform/AT32/startup/system_at32f435_437.c
src/platform/AT32/startup/system_at32f435_437.h
src/platform/AT32/usb_conf.h
src/platform/AT32/usbd_msc_mem.h
src/platform/ESP32/app_desc_esp32.c
src/platform/ESP32/bootloader/bootloader_components/betaflight_clock/clock.c
src/platform/ESP32/bootloader/main/main.c
src/platform/GD32/include/platform/usb_msc_storage.h
src/platform/GD32/startup/gd32f4xx_libopt.h
src/platform/GD32/startup/gd32h7xx.h
src/platform/GD32/startup/gd32h7xx_libopt.h
src/platform/GD32/startup/system_gd32f4xx.c
src/platform/GD32/startup/system_gd32f4xx.h
src/platform/GD32/startup/system_gd32h7xx.c
src/platform/GD32/startup/system_gd32h7xx.h
src/platform/GD32/usb_f4/gd32f4xx_it.c
src/platform/GD32/usb_f4/gd32f4xx_it.h
src/platform/GD32/usb_f4/sram_msd.h
src/platform/GD32/usb_f4/usb_bsp.c
src/platform/GD32/usb_f4/usb_cdc_hid.c
src/platform/GD32/usb_f4/usb_cdc_hid.h
src/platform/GD32/usb_f4/usb_conf.h
src/platform/GD32/usb_f4/usbd_conf.h
src/platform/GD32/usb_f4/usbd_desc.c
src/platform/GD32/usb_f4/usbd_desc.h
src/platform/GD32/usb_f4/usbd_msc_desc.c
src/platform/GD32/usb_f4/usbd_msc_desc.h
src/platform/GD32/usb_h7/gd32h7xx_it.c
src/platform/GD32/usb_h7/gd32h7xx_it.h
src/platform/GD32/usb_h7/sram_msd.h
src/platform/GD32/usb_h7/usb_bsp.c
src/platform/GD32/usb_h7/usb_cdc_hid.c
src/platform/GD32/usb_h7/usb_cdc_hid.h
src/platform/GD32/usb_h7/usb_conf.h
src/platform/GD32/usb_h7/usbd_conf.h
src/platform/GD32/usb_h7/usbd_desc.c
src/platform/GD32/usb_h7/usbd_desc.h
src/platform/GD32/usb_h7/usbd_msc_desc.c
src/platform/GD32/usb_h7/usbd_msc_desc.h
src/platform/PICO/bus_quadspi_pico.c
src/platform/PICO/dshot_pio_programs.h
src/platform/PICO/include/platform/usb_msc_storage.h
src/platform/PICO/osd/osd_tx.pio.h
src/platform/PICO/pico/config_autogen.h
src/platform/PICO/pico/version.h
src/platform/PICO/usbd_msc_mem.h
src/platform/SIMULATOR/udplink.c
src/platform/SIMULATOR/udplink.h
src/platform/STM32/bus_i2c_i3c.c
src/platform/STM32/include/platform/usb_msc_storage.h
src/platform/STM32/spa06_i3c_probe.c
src/platform/STM32/startup/stm32c5xx_hal2_compat.h
src/platform/STM32/startup/stm32c5xx_hal_conf.h
src/platform/STM32/startup/stm32f4xx_hal_conf.h
src/platform/STM32/startup/stm32f7xx_hal_conf.h
src/platform/STM32/startup/stm32g4xx_hal_conf.h
src/platform/STM32/startup/stm32h5xx_hal_conf.h
src/platform/STM32/startup/stm32h7xx_hal_conf.h
src/platform/STM32/startup/stm32n6xx_hal_conf.h
src/platform/STM32/startup/system_stm32c5xx.c
src/platform/STM32/startup/system_stm32f4xx.c
src/platform/STM32/startup/system_stm32f4xx.h
src/platform/STM32/startup/system_stm32f7xx.c
src/platform/STM32/startup/system_stm32f7xx.h
src/platform/STM32/startup/system_stm32g4xx.c
src/platform/STM32/startup/system_stm32g4xx.h
src/platform/STM32/startup/system_stm32h5xx.c
src/platform/STM32/startup/system_stm32h5xx.h
src/platform/STM32/startup/system_stm32h7xx.c
src/platform/STM32/startup/system_stm32h7xx.h
src/platform/STM32/startup/system_stm32n6xx.h
src/platform/STM32/usbd_msc_desc.c
src/platform/STM32/usbd_msc_desc.h
src/platform/STM32/vcp_hal/usbd_cdc_interface.c
src/platform/STM32/vcp_hal/usbd_cdc_interface.h
src/platform/STM32/vcp_hal/usbd_conf.h
src/platform/STM32/vcp_hal/usbd_conf_stm32c5xx.c
src/platform/STM32/vcp_hal/usbd_conf_stm32f7xx.c
src/platform/STM32/vcp_hal/usbd_conf_stm32g4xx.c
src/platform/STM32/vcp_hal/usbd_conf_stm32h5xx.c
src/platform/STM32/vcp_hal/usbd_conf_stm32h7xx.c
src/platform/STM32/vcp_hal/usbd_desc.c
src/platform/STM32/vcp_hal/usbd_desc.h
src/platform/STM32/vcpf4/stm32f4xx_it.h
src/platform/STM32/vcpf4/usb_bsp.c
src/platform/STM32/vcpf4/usb_conf.h
src/platform/STM32/vcpf4/usbd_cdc_vcp.c
src/platform/STM32/vcpf4/usbd_cdc_vcp.h
src/platform/STM32/vcpf4/usbd_conf.h
src/platform/STM32/vcpf4/usbd_desc.c
src/platform/STM32/vcpf4/usbd_desc.h
src/platform/STM32/vcpf4/usbd_usr.c
src/platform/UM32/exflash_um324xx_hal.c
src/platform/UM32/exflash_um324xx_hal.h
src/platform/UM32/startup/system_um324xx.c
src/platform/UM32/vcp_hal/cdc_acm.c
src/platform/UM32/vcp_hal/usbd_conf.h
src/platform/X32/include/platform/usb_msc_storage.h
src/platform/X32/pwm_output_dshot_x32.c
src/platform/X32/pwm_output_x32.c
src/platform/common/stm32/msc_sdio_storage.c
```

## 付録B: スクリプト

対象のソースは含まない。

### `own.py`

```python
#!/usr/bin/env python3
"""usage: own.py ROOT -- Betaflight's own sources: files under src/main and src/platform whose
header comment says they are part of Cleanflight/Betaflight. Prints "own" or "other" and the path."""
import os, re, sys
os.chdir(sys.argv[1])
mine = re.compile(r"part of (Cleanflight|Betaflight|INAV|Baseflight)")
for top in ("src/main", "src/platform"):
    for d, _, fs in os.walk(top):
        for f in fs:
            if f.endswith((".c", ".h")):
                p = os.path.join(d, f)
                head = open(p, errors="replace").read(3000)
                print("own" if mine.search(head) else "other", p)
```

### `ccdb.py`

```python
#!/usr/bin/env python3
"""usage: ccdb.py MAKE_LOG ROOT OUT  -- compile_commands.json from the compile commands of a `make V=1` log."""
import json, shlex, sys, os
log, root, out = sys.argv[1], sys.argv[2], sys.argv[3]
entries = []
for line in open(log, encoding="utf-8", errors="replace"):
    at = line.find("arm-none-eabi-gcc -c ")
    if at < 0:
        continue
    argv = shlex.split(line[at:])
    file = argv[-1]
    if not file.endswith(".c"):
        continue
    entries.append({"directory": root, "file": file, "arguments": argv})
os.makedirs(os.path.dirname(out), exist_ok=True)
json.dump(entries, open(out, "w"), indent=1)
print(len(entries), "entries")
```

### `common.py`

```python
import json, os
PROFILES = ("STM32F405", "STM32F745", "STM32H743")

def files(snapshot_json):
    """Yield result.files one object at a time (the output does not fit in memory)."""
    buf, inside = [], False
    with open(snapshot_json) as f:
        for line in f:
            if not inside:
                inside = line == '    "files": [\n'
            elif line in ("      },\n", "      }\n"):
                yield json.loads("".join(buf) + "}")
                buf = []
            elif line.startswith("    ]"):
                return
            else:
                buf.append(line)

def own_files(own_txt):
    out = set()
    for line in open(own_txt):
        kind, path = line.split(None, 1)
        if kind == "own":
            out.add(os.path.normpath(path.strip()))
    return out

def functions(snapshot_json, own):
    """The population of the Issue #85 rule: origin=source functions of Betaflight's own files."""
    for f in files(snapshot_json):
        if f["path"] not in own:
            continue
        for fn in f["functions"]:
            if fn["origin"] == "source":
                yield f["path"], fn
```

### `rank.py`

```python
#!/usr/bin/env python3
"""usage: rank.py SNAPSHOT.json OWN.txt OUT.json -- the debt ranking of Issue #85 (rules of 2026-12-29)."""
import json, sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import own_files, functions

own = own_files(sys.argv[2])
METRICS = ("E_MAX", "NESTING_DEPTH", "D_COMPLEXITY", "E_RANGE", "P_COMPLEXITY", "FAN_IN")
MINIMUM = {m: (1 if m == "P_COMPLEXITY" else 0) for m in METRICS}

def value(fn, metric):
    vs = [v for v in fn["values"] if v["metric_id"] == metric]
    if metric == "NESTING_DEPTH":
        vs = [v for v in vs if v["scope"] == "E"]
    ok = [v["value"] for v in vs if v["availability"] == "available"]
    return max(ok) if ok else None

rows = []
for path, fn in functions(sys.argv[1], own):
    rows.append({"path": path, "line": fn["source_range"]["start"][0], "end": fn["source_range"]["end"][0],
                 "name": fn["name"], "id": fn["id"], "values": {m: value(fn, m) for m in METRICS}})

available = {m: sorted((r["values"][m] for r in rows if r["values"][m] is not None), reverse=True) for m in METRICS}
import bisect
ascending = {m: available[m][::-1] for m in METRICS}

def top(metric, v):
    if v is None or v <= MINIMUM[metric]:
        return False
    n = len(ascending[metric])
    greater = n - bisect.bisect_right(ascending[metric], v)
    return greater < 0.05 * n

for r in rows:
    r["top"] = [m for m in METRICS if top(m, r["values"][m])]
rows.sort(key=lambda r: (-len(r["top"]), r["values"]["E_MAX"] is None, -(r["values"]["E_MAX"] or 0), r["path"], r["line"]))

summary = {"population": len(rows),
           "unavailable": {m: len(rows) - len(available[m]) for m in METRICS},
           "cutoff": {m: min((v for v in available[m] if top(m, v)), default=None) for m in METRICS},
           "in_top": {m: sum(1 for v in available[m] if top(m, v)) for m in METRICS}}
json.dump({"summary": summary, "ranking": rows}, open(sys.argv[3], "w"))
print(json.dumps(summary, indent=1))
```

### `lizard_top.py`

```python
"""usage: lizard_top.py RANK.json LIZARD.csv OWN.txt OUT.json -- Lizard's top 10 by CCN among the functions both tools see.

A function of one tool matches one of the other with the same path and name whose line range overlaps (nearest start first)."""
import csv, json, sys, os, collections
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import own_files

own = own_files(sys.argv[3])
rank = json.load(open(sys.argv[1]))["ranking"]
lizard = collections.defaultdict(list)
total = 0
for row in csv.reader(open(sys.argv[2])):
    path = os.path.normpath(row[6])
    if path in own:
        total += 1
        lizard[(path, row[7])].append({"path": path, "name": row[7], "ccn": int(row[1]), "line": int(row[9]), "end": int(row[10])})
lcm = collections.defaultdict(list)
for r in rank:
    lcm[(r["path"], r["name"])].append(r)

matched = []
for key, functions in lcm.items():
    pairs = sorted((abs(f["line"] - z["line"]), i, j) for i, f in enumerate(functions) for j, z in enumerate(lizard.get(key, []))
                   if f["line"] <= z["end"] and z["line"] <= f["end"])
    used_i, used_j = set(), set()
    for _, i, j in pairs:
        if i not in used_i and j not in used_j:
            used_i.add(i); used_j.add(j)
            matched.append(dict(lizard[key][j], id=functions[i]["id"], lcm_line=functions[i]["line"]))
matched.sort(key=lambda z: (-z["ccn"], z["path"], z["line"]))
out = {"lcm_functions": len(rank), "lizard_functions": total, "matched": len(matched),
       "lcm_only": len(rank) - len(matched), "lizard_only": total - len(matched), "top10": matched[:10]}
json.dump(out, open(sys.argv[4], "w"), indent=1)
print(json.dumps(out, indent=1))
```

### `commits.py`

```python
"""usage: commits.py REPO TAG SINCE PATH:START:END... -- commits since SINCE that touched each function's lines and its file."""
import subprocess, sys
repo, tag, since = sys.argv[1:4]

def log(*args):
    out = subprocess.run(["git", "-C", repo, "log", "--since=" + since, "--format=commit %H", *args], check=True, capture_output=True, text=True, errors="replace").stdout
    return sum(1 for line in out.splitlines() if line.startswith("commit "))

for spec in sys.argv[4:]:
    path, start, end = spec.rsplit(":", 2)
    print(spec, "function", log("-s", f"-L{start},{end}:{path}", tag), "file", log(tag, "--", path))
```

### `vectors.py`

```python
#!/usr/bin/env python3
"""usage: vectors.py STARTUP.s -- the handler names in g_pfnVectors (without the initial stack pointer and the reserved zeros)."""
import re, sys
names, inside = [], False
for line in open(sys.argv[1], errors="replace"):
    line = re.sub(r"/\*.*?\*/", "", line).strip()
    if line.startswith("g_pfnVectors:"):
        inside = True
        continue
    if not inside:
        continue
    m = re.match(r"\.(word|long)\s+([A-Za-z_]\w*|0x[0-9a-fA-F]+|0)", line)
    if m:
        v = m.group(2)
        if v not in ("0",) and not v.startswith("0x") and v != "_estack":
            names.append(v)
    elif line and not line.startswith(("/*", "*", "//", ".section", ".type", ".size", ".weak", ".thumb_set")):
        break
print("\n".join(names))
```

### `isr.py`

```python
"""usage: isr.py SCRIPTS_DIR SNAPSHOT.json (PROFILE VECTORS.txt NM.txt)... -- compare lcm's ISR judgement with the vector tables."""
import sys, json, collections
sys.path.insert(0, sys.argv[1])
from common import files

profiles = {}
for i in range(3, len(sys.argv), 3):
    name, vec, nm = sys.argv[i:i + 3]
    sym = {p[2]: (p[0], p[1]) for p in (l.split() for l in open(nm)) if len(p) == 3}
    profiles[name] = (open(vec).read().split(), sym)

judged = {p: collections.defaultdict(list) for p in profiles}
defined = {p: collections.defaultdict(list) for p in profiles}
other = {p: collections.Counter() for p in profiles}
isr_count = {p: collections.Counter() for p in profiles}
for f in files(sys.argv[2]):
    for v in f["values"]:
        if v["metric_id"].startswith("ISR_COUNT") and v.get("build_profile_id") in profiles:
            p = v["build_profile_id"]
            if v["availability"] == "available":
                isr_count[p]["sum"] += v["value"]
            else:
                isr_count[p][(v["availability"], v["unavailable_reason"])] += 1
    for fn in f["functions"]:
        for v in fn["values"]:
            p = v.get("build_profile_id")
            if v["metric_id"].startswith("ISR_COMPLEXITY") and p in profiles:
                where = (f["path"], fn["source_range"]["start"][0])
                ev = [e for e in fn.get("isr_evidence", []) if e["build_profile_id"] == p]
                other[p][(v["availability"], v.get("unavailable_reason"))] += 1
                name = fn.get("effective_name") or fn["name"] or "<unnamed>"  # Clang's name
                defined[p][name].append(where)
                if ev:
                    judged[p][name].append((where, sorted({e["kind"] for e in ev}), [e["detail"] for e in ev]))

for p, (vectors, sym) in profiles.items():
    default = sym["Default_Handler"][0]
    real = [n for n in vectors if n in sym and sym[n][0] != default]
    hit = [n for n in vectors if n in judged[p]]
    print("==", p, "vectors", len(vectors), "with a body in the ELF", len(real), "judged ISR (names)", len(judged[p]),
          "judged ISR (functions)", sum(map(len, judged[p].values())))
    print(" ISR_COUNT", dict(isr_count[p]))
    print(" ISR_COMPLEXITY availability", dict(other[p]))
    basis = collections.Counter("+".join(sorted({k for _, ks, _ in judged[p][n] for k in ks})) for n in hit)
    print(" hits", len(hit), "by basis", dict(basis))
    print(" body in ELF but not judged", len(set(real) - set(hit)))
    for n in sorted(set(real) - set(hit)):
        print("   MISS", n, "lcm functions of that name:", defined[p].get(n, []))
    print(" judged but no body in ELF vector", sorted(set(hit) - set(real)))
    print(" judged, not in the vector table", len(set(judged[p]) - set(vectors)))
    for n in sorted(set(judged[p]) - set(vectors)):
        print("   EXTRA", n, judged[p][n])
    for n in hit:
        for where, ks, det in judged[p][n]:
            if "attribute" in ks:
                print("   ATTR", n, where, det)
```

割り込みの比較の入力は、`python3 vectors.py スタートアップ.s`（`startup_stm32f40xx.s`、`startup_stm32f745xx.s`、`startup_stm32h743xx.s`）と、各構成のELFの `arm-none-eabi-nm` の出力。`python3 isr.py スクリプトのディレクトリ analysis.json 構成名 ベクター.txt nm.txt ...`。
