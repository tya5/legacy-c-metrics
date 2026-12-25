# 依存ライセンス監査（草案）

**状態: 草案。§6-1・§6-3・§6-5はプロダクトオーナーが決めた（2026-12-26、ADR-037: ワンバイナリ、LLVMは静的、SPDX 2.3で配布物に入るものだけ、Windowsは静的CRT）。残り（§6-4、§6-6）は承認待ち。** 作成 2026-12-26、Issue #6、ADR-005 / ADR-013 / ADR-014 の「SBOMとライセンス/再配布条件の監査承認まで、LLVM同梱バイナリを配布しない」の判断材料。承認されるまで、製品バイナリ・アーカイブ・Release資産は作らない・公開しない。この文書は決定ではなく、決定は承認後に`docs/decisions.md`（ADR）へ移す。

対象は、Linux x86_64、Windows x86_64、macOS x86_64、macOS arm64（ADR-005の1.0ホスト）で、`lcm`（CLI）と`lcm_engine`（C++エンジン、ADR-010/012）を配布するときに、利用者の手元へ渡る（または渡りうる）第三者のコード。リポジトリ自身はMIT（ADR-014）。

## 1. 結論

**配布を止めるライセンスは見つからなかった。** コピーレフト（GPL/LGPL/AGPL）のコードが`lcm`・`lcm_engine`に静的に入る経路はない。ただし、配布方式の選び方で、LGPLなどの条件が付く依存を同梱することになる経路がある（§6）。重要な点は次の5つ。

1. **Rustの依存はすべて寛容ライセンス**で、製品バイナリに入る49クレートのうち、条件が付くのは表示（著作権表示とライセンス文の同梱）だけ。二重ライセンス（`MIT OR Apache-2.0`、`Unlicense OR MIT`）はMITを選ぶことで、Apache-2.0の条件（§5のNOTICE等）を負わずに済む。選んだ側を`THIRD_PARTY_LICENSES`に書く（§4）。SQLite（`rusqlite`の`bundled`、3.53.2）はパブリックドメインで、`libsqlite3-sys`のMITとは別に、その旨を書く。
2. **LLVM/Clang 18.1.8は`Apache-2.0 WITH LLVM-exception`。** 例外は、利用者のソースをコンパイルした結果、LLVMの一部が目的コードに入る場合にApache-2.0 §4(a)(b)(d)を免除する。LLVMのライブラリそのもの（`libLLVM`）を同梱する場合、または静的リンクにこの例外が及ぶか解釈が分かれる場合に備えて、LLVMの`LICENSE.TXT`を同梱する前提で考える。LLVM 18.1.8の配布物にはNOTICEファイルがない（確認したHomebrew・conda-forgeのどちらも`LICENSE.TXT`のみ）。
3. **LLVMの実際のリンク構成が、コメントや設計文書の記述と違う。** `cpp/CMakeLists.txt`のコメントは「LLVM/Clangのライブラリは静的にリンクし、LLVMのインストールへの実行時依存を持たない」だが、実際は、`clang*`とLLVMSupport等は`lcm_engine`に静的に入り、それ以外のLLVMの部品は`libLLVM`（共有ライブラリ）から動的に解決される（macOS Homebrewで`otool -L`と`nm`により確認。Linux/macOS（conda-forge）は同じ設定`LLVM_LINK_LLVM_DYLIB=yes`から推定、Windowsは静的）。したがって配布物には`libLLVM`と、その依存（libxml2、libiconv（LGPL-2.1）、zlib、zstd、C++ランタイム）を一緒に入れる必要がある方式になりうる（§3、§6-1）。
4. **LGPL-2.1の`libiconv`が、LLVMの共有ライブラリ経由で入りうる。** conda-forgeの`libllvm18`はlibxml2に依存し、libxml2は`libiconv`（LGPL-2.1-only）に依存する。動的リンクのまま別ファイルとして同梱し、ライセンス文・入手方法を示せば満たせるが、MITの配布物にLGPLの条件が増える。LLVMを`LLVM_ENABLE_LIBXML2=OFF`で自前ビルドして静的にリンクすれば、この連鎖は無くなる。ただしADR-012は「入手はconda-forge」、作業規則は「LLVMを再ビルドしない」で、この選択はプロダクトオーナーの判断が要る（§6-1）。
5. **エンジンが、ビルド時のClang組み込みヘッダーの場所を絶対パスで埋め込んでいる。** `LCM_CLANG_RESOURCE_DIR`（`cpp/src/profile/compile_invocation.cpp:135`、ADR-016）。配布物では`lib/clang/18/include`（`stddef.h`など約200ファイル）を同梱し、実行ファイルからの相対位置で見つける変更が要る。このヘッダー群にもライセンス表示があり（大半は`Apache-2.0 WITH LLVM-exception`、一部はMIT系、Qualcomm等の著作権表示のみのファイルが2つ）、同梱物として`THIRD_PARTY_LICENSES`に載せる。この変更は別Issueにする（この文書の範囲外）。

## 2. 方法と再現手順

- Rustの依存: `scripts/license-audit.py`（標準ライブラリだけのPython。`cargo metadata --locked`と`cargo tree --locked`の出力を使う。cargo-deny等は入れていない）。クレートのライセンスは各クレートの`Cargo.toml`の`license`フィールドで、ライセンスファイルは各クレートのソースにあるものを列挙している。結果は§3.1の表。
  ```sh
  cargo fetch --locked                       # レジストリのソースを手元に置く（初回のみ）
  python3 scripts/license-audit.py > rust-dependencies.md
  ```
  ホストごとに`cargo tree -p lcm-cli -e normal --target <triple>`で、`lcm`にリンクされるもの（`binary`）、proc-macroとビルドスクリプトだけのもの（`build`）、テストだけのもの（`dev`）、4ホストでコンパイルされないもの（`other`）に分ける。対象triple: `x86_64-pc-windows-msvc`、`x86_64-unknown-linux-gnu`、`x86_64-apple-darwin`、`aarch64-apple-darwin`。
- C++側: 開発機（macOS arm64、Homebrew `llvm@18` 18.1.8）は、`otool -L`と`nm`でビルドした`liblcm_engine.dylib`を直接調べた。CIの3つのビルド（conda-forgeの`llvmdev`/`clangdev` 18.1.8）は、CIの出力にリンク情報がないため、conda-forgeの公開パッケージ（`llvmdev` 18.1.8 build 13のLinux・Windows・macOS x86_64・macOS arm64版）の`LLVMConfig.cmake`/`LLVMExports.cmake`、パッケージの依存宣言（anaconda.orgのAPI）、`info/licenses`を読んで確認した。実際にLinux・Windowsでビルドした成果物（`ldd`・`dumpbin /dependents`）は見ていない。これは§7に書く。

## 3. 依存の一覧

### 3.1 Rustのクレート（Cargo.lock、生成物）

生成物の再掲（`scripts/license-audit.py`の出力。クレートを更新したら再生成して差し替える）。ワークスペース自身の5クレート（`lcm-aggregate`、`lcm-core`、`lcm-cli`、`lcm-cpp-bridge`、`lcm-storage`）は本リポジトリのMITで、この表に含めない。

<!-- BEGIN GENERATED rust-dependencies -->
80 crates besides the 5 workspace members (`cargo metadata --locked`).

#### Linked into the `lcm` binary (49)

| crate | version | license | license files in the source | hosts |
|---|---|---|---|---|
| anstream | 1.0.1 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| anstyle | 1.0.15 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| anstyle-parse | 1.0.1 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| anstyle-query | 1.1.6 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| anstyle-wincon | 3.0.12 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | x86_64-windows |
| bitflags | 2.13.2 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| block-buffer | 0.10.4 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| cfg-if | 1.0.5 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| clap | 4.6.10 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| clap_builder | 4.6.10 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| clap_lex | 1.1.2 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| colorchoice | 1.0.6 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| cpufeatures | 0.2.17 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| crypto-common | 0.1.7 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| digest | 0.10.7 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| dyn-clone | 1.0.20 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| fallible-iterator | 0.3.0 | MIT/Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| fallible-streaming-iterator | 0.1.9 | MIT/Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| foldhash | 0.2.0 | Zlib | LICENSE | all 4 |
| generic-array | 0.14.7 | MIT | LICENSE | all 4 |
| hashbrown | 0.17.2 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| hashlink | 0.12.3 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| is_terminal_polyfill | 1.70.2 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| itoa | 1.0.19 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| libc | 0.2.192 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | aarch64-darwin |
| libsqlite3-sys | 0.38.2 | MIT | LICENSE | all 4 |
| memchr | 2.8.4 | Unlicense OR MIT | COPYING, LICENSE-MIT, UNLICENSE | all 4 |
| once_cell_polyfill | 1.70.2 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | x86_64-windows |
| ref-cast | 1.0.27 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| rusqlite | 0.40.2 | MIT | LICENSE | all 4 |
| schemars | 1.2.3 | MIT | LICENSE | all 4 |
| serde | 1.0.230 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| serde_core | 1.0.230 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| serde_json | 1.0.157 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| serde_spanned | 1.1.3 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| sha2 | 0.10.9 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| smallvec | 1.16.7 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| strsim | 0.11.1 | MIT | LICENSE | all 4 |
| thiserror | 2.0.21 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| toml | 0.9.12+spec-1.1.0 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| toml_datetime | 0.7.5+spec-1.1.0 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| toml_parser | 1.1.7+spec-1.1.0 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| typenum | 1.20.1 | MIT OR Apache-2.0 | LICENSE, LICENSE-APACHE, LICENSE-MIT | all 4 |
| utf8parse | 0.2.2 | Apache-2.0 OR MIT | LICENSE-APACHE, LICENSE-MIT | all 4 |
| windows-link | 0.101.0 | MIT OR Apache-2.0 | license-apache-2.0, license-mit | x86_64-windows |
| windows-sys | 0.101.0 | MIT OR Apache-2.0 | license-apache-2.0, license-mit | x86_64-windows |
| winnow | 0.7.15 | MIT | LICENSE-MIT | all 4 |
| winnow | 1.0.5 | MIT | LICENSE-MIT | all 4 |
| zmij | 1.0.23 | MIT | LICENSE-MIT | all 4 |

#### Build time only (proc-macros, build scripts) (18)

| crate | version | license | license files in the source | hosts |
|---|---|---|---|---|
| cc | 1.15.0 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| clap_derive | 4.6.9 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| cmake | 0.1.58 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| find-msvc-tools | 0.1.18 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| heck | 0.5.0 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| pkg-config | 0.3.34 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| proc-macro2 | 1.0.107 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| quote | 1.0.47 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| ref-cast-impl | 1.0.27 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| schemars_derive | 1.2.3 | MIT | LICENSE | all 4 |
| serde_derive | 1.0.230 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| serde_derive_internals | 0.30.0 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| shlex | 2.0.1 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| syn | 3.0.10 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| thiserror-impl | 2.0.21 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| unicode-ident | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | LICENSE-APACHE, LICENSE-MIT, LICENSE-UNICODE | all 4 |
| vcpkg | 0.2.15 | MIT/Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |
| version_check | 0.9.5 | MIT/Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | all 4 |

#### Tests only (0)

None.

#### In Cargo.lock only (not compiled for the four hosts) (13)

| crate | version | license | license files in the source | hosts |
|---|---|---|---|---|
| bumpalo | 3.20.4 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | none of the 4 |
| equivalent | 1.0.3 | Apache-2.0 OR MIT | LICENSE-APACHE, LICENSE-MIT | none of the 4 |
| hashbrown | 0.16.1 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | none of the 4 |
| indexmap | 2.15.0 | Apache-2.0 OR MIT | LICENSE-APACHE, LICENSE-MIT | none of the 4 |
| js-sys | 0.3.107 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | none of the 4 |
| rsqlite-vfs | 0.1.1 | MIT | **none** | none of the 4 |
| rustversion | 1.0.23 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | none of the 4 |
| sqlite-wasm-rs | 0.5.5 | MIT | LICENSE | none of the 4 |
| toml_writer | 1.2.0+spec-1.1.0 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | none of the 4 |
| wasm-bindgen | 0.2.130 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | none of the 4 |
| wasm-bindgen-macro | 0.2.130 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | none of the 4 |
| wasm-bindgen-macro-support | 0.2.130 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | none of the 4 |
| wasm-bindgen-shared | 0.2.130 | MIT OR Apache-2.0 | LICENSE-APACHE, LICENSE-MIT | none of the 4 |

#### Count by license expression

- binary: Apache-2.0 OR MIT × 1; MIT × 8; MIT OR Apache-2.0 × 36; MIT/Apache-2.0 × 2; Unlicense OR MIT × 1; Zlib × 1
- build: (MIT OR Apache-2.0) AND Unicode-3.0 × 1; MIT × 1; MIT OR Apache-2.0 × 14; MIT/Apache-2.0 × 2
- dev: 
- other: Apache-2.0 OR MIT × 2; MIT × 2; MIT OR Apache-2.0 × 9

Sources: registry+https://github.com/rust-lang/crates.io-index
<!-- END GENERATED rust-dependencies -->

補足:

- `binary`の表の`hosts`が`all 4`でないものは、そのホストだけで入る（`windows-*`と`anstyle-wincon`はWindowsだけ、`libc`はaarch64のmacOSだけ）。
- `libsqlite3-sys`（`rusqlite`の`bundled`）はSQLite 3.53.2のソース（`sqlite3.c`）を同梱し、コンパイルして`lcm`に入れる。SQLiteはパブリックドメイン（`sqlite3.c`の冒頭に祝福の文があり、著作権の主張はない）。表の「MIT」はラッパー（rusqlite developers）のライセンスで、SQLite本体の扱いは別。
- `foldhash`（Zlibライセンス）は`hashbrown`経由で入る。バイナリ配布に条件はないが、表示は載せる。
- `unicode-ident`（`(MIT OR Apache-2.0) AND Unicode-3.0`）は`proc-macro2`の依存で、ビルド時のproc-macroでしか使われない。`lcm`には入らない。
- `Apache-2.0`のNOTICEファイルを持つクレートは、`lcm`に入る49クレートにない（ライセンスファイルの列挙に`NOTICE*`が出ない）。
- `other`のうち`rsqlite-vfs`は、ライセンスファイルがソースにない（ライセンスは`MIT`と宣言）。4ホストではコンパイルされないので、配布には関係しない。

### 3.2 C++側（`lcm_engine`が実際にリンクするもの）

`cpp/CMakeLists.txt`が`lcm_engine`にリンクするのは、`clangFrontend`、`clangDriver`、`clangParse`、`clangSema`、`clangAST`、`clangLex`、`clangBasic`、各ターゲットのInfoライブラリ（`LLVM<target>Info`、全ターゲット分）、`LLVMSupport`。JSONはLLVM Supportの`llvm::json`で、そのほかのC++依存はない（ADR-012）。`cpp/`、`tests/cpp`、`schemas`、`crates/*/src`に第三者のソースは含まれない（`copyright`・`license`の語を含むファイルがない）。

| ホスト（入手経路） | 静的に入る | 動的にリンクされる（実行時に必要） | 根拠 |
|---|---|---|---|
| macOS arm64（開発機、Homebrew `llvm@18` 18.1.8） | `clang*`（`.a`）、`LLVMSupport`、`LLVM*Info` | `libLLVM.dylib`（Homebrewの絶対パス）、`libzstd.1.dylib`（Homebrewの絶対パス）、`libz.1.dylib`、`libncurses.5.4.dylib`、`libc++.1.dylib`、`libSystem`（以上はmacOS同梱）。`libLLVM.dylib`自身は`libffi`、`libedit`、`libxml2`（macOS同梱）にも依存 | `otool -L liblcm_engine.dylib`と`nm`で観測（`llvm::sys::path::filename`などが`T`として`lcm_engine`の中に定義されている） |
| macOS arm64 / x86_64（CI、conda-forge） | 同上 | `libLLVM.dylib`（`libllvm18`）とその依存の`libxml2`（`libiconv`、`liblzma`、`icu`（x86_64）経由）、`libzlib`、`zstd`、`libcxx` | `LLVMConfig.cmake`の`LLVM_LINK_LLVM_DYLIB=yes`、`LLVMSupport`の`INTERFACE_LINK_LIBRARIES`（`ZLIB::ZLIB`、`zstd::libzstd_shared`）、`libllvm18`の依存宣言。リンク結果は未観測（推定） |
| Linux x86_64（CI、conda-forge） | 同上 | `libLLVM.so`（`libllvm18`）とその依存の`libxml2`（`libiconv`、`liblzma`）、`libzlib`、`zstd`、`libstdc++`、`libgcc`、glibc（`libm`、`libdl`、`librt`、`libpthread`） | 同上（推定） |
| Windows x86_64（CI、conda-forge、MSVC） | `clang*`、`LLVM*`（静的の`.lib`、`libLLVM`の共有ライブラリを使わない設定）、`LLVMSupport` | `zlib`、`zstd`（`zstd::libzstd_shared`、共有）、MSVCランタイム（`vc14_runtime`）、UCRT、`shell32`・`ole32`などのWindows同梱DLL（遅延ロード） | `LLVMConfig.cmake`に`LLVM_LINK_LLVM_DYLIB`がない、`LLVMSupport.lib`が静的、`INTERFACE_LINK_LIBRARIES`（推定） |

macOS（Homebrew）の観測では、LLVMSupportは`lcm_engine`の中にあり、同時に`libLLVM.dylib`にも依存している。つまり、同じLLVMの部品が二重に入る構成で、動的ライブラリの方式（`LLVM_LINK_LLVM_DYLIB`）と静的ライブラリを混ぜている。ライセンス上はどちらもApache-2.0 WITH LLVM-exceptionで問題ないが、配布前に構成を決める必要がある（§6-1）。

`libxml2`は`lcm`の機能に使われない（LLVMのWindowsマニフェストなどの部品が使う）が、`libLLVM`の依存として必要になる。`libncurses`/`libedit`/`terminfo`は、Homebrewの設定（`LLVM_ENABLE_TERMINFO=TRUE`）だけで、conda-forgeは`OFF`。

C++側の各コンポーネントのライセンス（SPDX式）:

| コンポーネント | 版 | ライセンス | 備考 |
|---|---|---|---|
| LLVM / Clang | 18.1.8 | `Apache-2.0 WITH LLVM-exception` | 旧LLVMライセンス（UIUC/NCSA）は`LICENSE.TXT`に併記される歴史的な記載 |
| LLVM Supportに含まれる第三者のコード | 18.1.8 | xxhash: `BSD-2-Clause`、MD5: パブリックドメイン、ConvertUTF: Unicode, Inc.の許諾（Unicode License）、SHA-1/SHA-256: パブリックドメイン由来、BLAKE3: LLVMの`BLAKE3.h`はLLVMのライセンス表示、同梱の上流コードは`CC0-1.0 OR Apache-2.0`のはず（未確認） | ヘッダーの記載で確認（`xxhash.h`、`MD5.h`、`ConvertUTF.h`、`SHA1.h`、`SHA256.h`）。ソースツリー全体の網羅的な監査はしていない |
| Clangの組み込みヘッダー（`lib/clang/18/include`） | 18.1.8 | 大半は`Apache-2.0 WITH LLVM-exception`、一部はMIT系（`arm_neon.h`、`avx512*`、`keylockerintrin.h`など、各ファイルに許諾文がある）、`hexagon_types.h`・`velintrin_gen.h`は許諾文のない著作権表示（Qualcomm等）のみ | 配布物に同梱する（§1-5） |
| zlib | 1.2.12（macOS同梱）／1.3.2（conda） | `Zlib` | |
| zstd | 1.5.7（Homebrew）／1.6.0（conda） | `BSD-3-Clause`（`BSD-3-Clause OR GPL-2.0-only`の二重ライセンスで、BSDを選ぶ） | |
| libxml2 | 2.14.6（conda） | `MIT` | |
| libiconv | 1.18（conda） | `LGPL-2.1-only`（共有ライブラリとして） | libxml2経由 |
| liblzma（xz） | 5.8.5（conda） | `0BSD` | libxml2経由 |
| ICU | 79.1（conda、macOS x86_64のみ） | `MIT`（ICUライセンス） | libxml2経由 |
| libc++ | 22.1.8（conda、macOS）／macOS同梱 | `Apache-2.0 WITH LLVM-exception` | |
| libstdc++・libgcc | 15.3.0（conda、Linux） | `GPL-3.0-only WITH GCC-exception-3.1`（GCCランタイムライブラリ例外） | 通常のコンパイルで生成した目的コードのリンクは例外の対象 |
| glibc | システム | `LGPL-2.1-or-later` | 動的リンク、同梱しない（利用者のシステムのもの） |
| MSVCランタイム（`vc14_runtime`）・UCRT | conda | Microsoftのライセンス（`LicenseRef-MicrosoftVisualCpp2015-2022Runtime`、`LicenseRef-MicrosoftWindowsSDK10`） | 再配布はMicrosoftの再配布可能コードの条件に従う。利用者に「Visual C++ 再頒布可能パッケージ」を入れてもらう方法もある |

## 4. 配布物に同梱するもの（案）

配布物（アーカイブ／インストーラー）のルートに、次を置く。

1. `LICENSE`（本リポジトリのMIT）。
2. `THIRD_PARTY_LICENSES`（テキスト1ファイル）。次の項目を、依存ごとの名称・版・SPDX式・著作権表示・ライセンス全文で含める。
   - Rustクレート（`binary`の49クレート。ホストごとの差を含む）。MIT/Apache-2.0の二重ライセンスはMITを選んだと明記し、MITのライセンス文（各クレートの著作権表示つき）を載せる。Zlib（foldhash）、Unlicense OR MIT（memchr: MITを選ぶ）、MIT（その他）。
   - SQLite 3.53.2（パブリックドメイン。その旨の記載）。
   - LLVM/Clang 18.1.8の`LICENSE.TXT`の全文（Apache-2.0＋LLVM-exception）。LLVM Supportの第三者コード（上の表）の許諾文。
   - Clang組み込みヘッダーの各ファイルの許諾（ヘッダーを同梱するなら、ディレクトリに`LICENSE.TXT`を併置する）。
   - 動的に同梱するライブラリがあれば、そのライセンス文（zlib、zstd、libxml2、libiconv（LGPL-2.1の全文と、ソースの入手先）、liblzma、ICU、libc++、libstdc++・libgcc（GPL-3.0＋GCCランタイム例外の全文））。
   - Windowsで同梱するランタイム（MSVC）があれば、Microsoftの再配布条件への言及。
3. SBOM（§6-3の形式）。ファイル名は`lcm-<version>-<host>.sbom.*`のように、配布物ごとに1つ。`THIRD_PARTY_LICENSES`と同じ入力から生成する。
4. 動的に同梱するライブラリ（§6-1の方式Bなら`libLLVM`とその依存）。配布物の中の相対位置で見つかるようにする（現状の`build.rs`は`@loader_path`／`$ORIGIN`のrpathで`lcm_engine`を見つける。ADR-012）。
5. Clangの組み込みヘッダー（`lib/clang/18/include`）。エンジンが相対位置で見つけるようにする（§1-5、別Issue）。
6. LGPLの`libiconv`を同梱するなら、LGPL-2.1の全文と、対応するソースの入手先（conda-forgeのソースパッケージ、または公式の配布）。

## 5. 再配布の条件とMITとの衝突

| ライセンス | 配布するときの義務 | MITの本リポジトリとの関係 |
|---|---|---|
| MIT | 著作権表示とライセンス文を、複製または重要な部分に含める。バイナリでも同梱が実務上必要 | 同じ。衝突なし |
| Apache-2.0 | §4(a) ライセンス文の同梱、(b) 変更したファイルの表示、(c) 著作権・特許・商標・帰属の表示の保持、(d) NOTICEファイルがあればその内容の同梱。特許の許諾と、特許訴訟を起こした場合の終了条項がある | MITのソースにApache-2.0のコードを含めて配布できる（Apache-2.0はGPL-2.0とは非互換だが、GPL-3.0とは互換。MITの配布物には影響しない）。衝突なし |
| `Apache-2.0 WITH LLVM-exception`（LLVM/Clang） | Apache-2.0と同じ。ただし、利用者のソースをコンパイルした結果としてLLVMの一部が目的コードに入る場合は、§4(a)(b)(d)を免除（例外）。GPLv2のソフトウェアとリンクして特許条項などが衝突する場合に、その条項を放棄できる、という二つ目の例外もある | 衝突なし。LLVMの共有ライブラリそのものを同梱する場合は例外の適用範囲に解釈の余地があるので、`LICENSE.TXT`を同梱して安全側に倒す |
| Zlib（foldhash、zlib） | 作者を偽らない。変更版はそれと分かるように表示。ソース配布ではこの告知を保つ。バイナリ配布には義務がない | 衝突なし |
| BSD-2-Clause / BSD-3-Clause（xxhash、zstd） | バイナリ配布では、ライセンス文と著作権表示を文書または付属資料に含める。BSD-3は著作者名を宣伝に使わない | 衝突なし |
| Unlicense OR MIT（memchr） | MITを選ぶ | 衝突なし |
| パブリックドメイン（SQLite、MD5） | なし | 衝突なし |
| `Unicode-3.0`／Unicode License（ConvertUTF） | 著作権表示と許諾文を含める | 衝突なし |
| 0BSD（liblzma） | なし | 衝突なし |
| `LGPL-2.1-only`（libiconv。LLVMの共有ライブラリを同梱する場合のみ） | 共有ライブラリとして分けて同梱し、ライセンス文とソースの入手方法を示す。利用者が別版のライブラリに差し替えられるようにする（静的リンクにしない） | MITの本体とは別のファイルなので衝突しないが、配布物にLGPLの義務が加わる。避けるなら方式A（§6-1）か、libxml2無しのLLVM |
| `GPL-3.0-only WITH GCC-exception-3.1`（libstdc++、libgcc。Linuxの動的リンク） | GCCランタイムライブラリ例外により、通常のコンパイルで生成した目的コードのリンクには、GPLの条件が及ばない。同梱するならライセンス文を含める | 衝突なし。ただし配布物にlibstdc++を入れるか、利用者のシステムのものを使うかを決める必要がある |
| `LGPL-2.1-or-later`（glibc） | 動的リンクのみ。同梱しない | 衝突なし |
| Microsoftの再配布可能コード（`vc14_runtime`、UCRT） | Microsoftの再配布条件（アプリケーションと一緒に配布する、ライセンス条件の継承など）に従う。または利用者に再頒布可能パッケージを入れてもらう | 衝突ではないが、条件の確認が要る（§6-5） |

MITと衝突して配布できないライセンス（GPL/AGPLの静的リンク、非商用限定、広告条項など）は、`lcm`・`lcm_engine`に静的に入るものには見つからなかった。二重ライセンスのGPL側（zstdの`GPL-2.0-only`）は選ばない。

## 6. 未決定の点（選択肢と推奨）

### 6-1. LLVM/Clangのリンク方式と、配布するライブラリ

- **A. すべて静的にリンクする**（`libLLVM`を使わない）。`lcm_engine`が自己完結し、同梱する第三者ライブラリはzlib/zstd程度になり、LGPLの`libiconv`も入らない。LLVMを`LLVM_LINK_LLVM_DYLIB=OFF`・`LLVM_ENABLE_LIBXML2=OFF`で自前ビルドする必要がある（conda-forgeのmacOS/Linux版は`libLLVM`の動的ライブラリ前提）。ADR-012（入手はconda-forge）と作業規則（LLVMを再ビルドしない）の変更になる。Windowsは今も静的。
- **B. `libLLVM`を動的に同梱する**（今のconda-forgeの構成のまま）。ビルドの変更はないが、配布物に`libLLVM`、`libxml2`、`libiconv`（LGPL-2.1）、`zlib`、`zstd`、`liblzma`、libc++／libstdc++を入れる。LGPLの義務（§5）、ライブラリの数、サイズ、二重に入っているLLVMの部品（Homebrewの観測）の整理が要る。
- **C. LLVMを同梱せず、利用者の環境のLLVM 18.1.8を使う。** 配布物のライセンス義務は最小だが、ADR-005の「各ホストでネイティブCLIとClang解析エンジンを配布」と、`lcm_engine`が`libLLVM`の位置に依存する点が合わない。非推奨。
- **推奨: Windowsは今のまま（静的）。macOS/LinuxはまずBで進め、LGPL（`libiconv`）の条件を許容できるかをオーナーに確認する。許容できないなら、Aに切り替える（LLVMの自前ビルドの承認が要る）。** 理由: 今のCIとADR-012を変えずに、承認だけで配布の準備ができる。LGPLの義務は動的リンクで満たせ、配布物の重さが増えるのが主な代償。

### 6-2. Clangの組み込みヘッダーの同梱と、エンジンの変更

エンジンはビルド時の絶対パスを使う（§1-5）。配布物に同梱し、相対位置で見つける変更が必要。推奨: 別Issueにして、同梱する前提で進める（ライセンス上は同梱して問題なく、`lib/clang/18/include`の全ファイルを`THIRD_PARTY_LICENSES`の対象にする）。

### 6-3. SBOMの形式と生成

- **SPDX 2.3（JSON）:** ISO/IEC 5962。ライセンス式がSPDXなので素直に表せ、Homebrewの`llvm@18`のSBOM（`sbom.spdx.json`）と同じ形式。法務・コンプライアンスの道具の対応が広い。
- **CycloneDX 1.5（JSON）:** セキュリティ（脆弱性管理）の道具の対応が広く、Cargoの`cargo-cyclonedx`もこの形式。コンポーネントの粒度が細かく書ける。
- **生成:** 新しい道具を入れない前提では、`scripts/license-audit.py`と同じ入力（`cargo metadata`）から標準ライブラリだけで生成する。C++側（LLVM、zlib、zstd等）は、ホストごとの固定の一覧をリポジトリに置く（版は`conda list`／パッケージのメタデータで更新）。`cargo-cyclonedx`などの導入には、別途承認が要る。
- **推奨: SPDX 2.3 JSONを配布物ごとに1つ。** 理由: ライセンス監査が目的で、SPDX式（`Apache-2.0 WITH LLVM-exception`など）をそのまま使える。脆弱性管理の用途が出たら、同じデータからCycloneDXも生成できる。

### 6-4. 二重ライセンスの選択の記録

`MIT OR Apache-2.0`のクレートは、MITを選ぶ（Apache-2.0のNOTICE等の義務を避ける）。zstdは`BSD-3-Clause`、memchrは`MIT`。この選択を`THIRD_PARTY_LICENSES`に書く。推奨: そのまま承認する。

### 6-5. Windowsのランタイム

conda-forgeのLLVMは動的CRT（`/MD`）でビルドされ、`vc14_runtime`に依存する。選択肢は、(i) 利用者にVisual C++再頒布可能パッケージを入れてもらう、(ii) Microsoftの再配布可能コードの条件に従って同梱する、(iii) 静的CRT（`/MT`）にする（LLVMの再ビルドが要る）。推奨: (i)。ただし対象ユーザー（CIや開発機でVisual Studioが入っているか）に依る。

### 6-6. この文書の更新

依存を足す・更新するたびに、`scripts/license-audit.py`の出力を§3.1に反映し、C++側の表の版を確認する。ADR-014の「新しい依存はMITのソースと一緒に配布できるライセンスであること」は、この表の`license`列で確認できる。推奨: 承認後、依存を更新するPRで再生成を必須にする。CIへの組み込み（ライセンスの許可リストの検査）は、この文書の範囲外。

## 7. 監査の限界（観測していないこと）

- Linux・Windowsの実際のビルド成果物は調べていない（`ldd`・`dumpbin /dependents`は未実行。CIのログにリンク情報は出ない）。§3.2のconda-forgeの行は、公開パッケージの設定と依存宣言からの推定。配布を決めたら、CIで成果物の動的依存を出力して照合する（CIの変更は別作業）。
- LLVM/Clangのソースツリー全体の第三者コードの網羅的な監査はしていない。LLVMが自身の`LICENSE.TXT`と各ファイルの表示で示している範囲を使った。
- 各クレートのライセンスは`Cargo.toml`の`license`を信頼した（ライセンスファイルの有無は表の列で確認。ファイルがないのは4ホストでコンパイルされない`rsqlite-vfs`だけ）。クレートの個々のソースファイルの許諾は見ていない。
- これは法的助言ではない。承認の判断（特にLGPL、Microsoftの再配布条件、LLVM例外の解釈）は、必要なら法務に確認する。
