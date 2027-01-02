//! スナップショット型（`docs/basic-design.md` §6）。

use std::collections::BTreeSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{CacheReport, Scope};

/// `lcm analyze` の封筒の `result`。
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Snapshot {
    /// `--db`に保存したスナップショットの整数ID（`lcm gate --snapshot`・`--base`などに渡す）。`--db`がなければnull（ADR-045）。
    pub snapshot_id: Option<i64>,
    #[schemars(schema_with = "snapshot_schema_version")]
    pub snapshot_schema_version: u32,
    pub tool: ToolInfo,
    /// `--compile-commands` で与えたビルド構成。与えなければ空（ADR-016）。
    pub profiles: Vec<ProfileSnapshot>,
    /// 使った設定ファイル（`lcm.toml`）。使わなかったときはnull（ADR-023）。
    pub config: Option<ConfigSnapshot>,
    /// 設定の`exclude`で対象から外したファイルの数（ADR-023）。
    pub excluded_file_count: u64,
    /// この実行で翻訳単位のキャッシュ（ADR-056）が再利用した・解析し直した件数。`--no-cache`ならnull。
    /// 出力だけの情報で、`--db`のスナップショットには保存しない。値・可用性・診断はキャッシュの有無で変わらない。
    pub cache: Option<CacheReport>,
    /// ADR-074: 取り込んだ外部証跡の入力。ID順（構成ID、種類、パス、`run`の順）。
    pub evidence_inputs: Vec<EvidenceInput>,
    /// ADR-079: `artifacts`・`--artifact`で与えたリンク後のELF。構成ID・パスの順。
    pub artifacts: Vec<ArtifactSnapshot>,
    pub files: Vec<FileSnapshot>,
}

/// ADR-079: 一つの構成のリンク後のELF。同一性は（パス、構成）。
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ArtifactSnapshot {
    pub build_profile_id: String,
    /// `evidence_inputs`の`path`と同じ。値の`entity_id`。
    pub path: String,
    /// このファイルの`evidence_inputs`の`id`。
    pub evidence_input: u32,
    /// メモリを占める（`SHF_ALLOC`の）セクション。ファイルの順。
    pub sections: Vec<ArtifactSection>,
    /// `TEXT_SIZE`・`DATA_SIZE`・`BSS_SIZE`・`BINARY_SIZE`。
    pub values: Vec<MetricValue>,
}

/// ADR-079: ELFのセクション一つ。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ArtifactSection {
    /// 名前の表がないファイルでは空。
    pub name: String,
    pub size: u64,
    pub class: ArtifactSectionClass,
}

/// ADR-079: セクションの種類とフラグから決める分類（名前は使わない）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactSectionClass {
    /// コードと読み取り専用のデータ。
    Text,
    /// ファイルに内容のある書き込めるデータ。
    Data,
    /// ファイルに内容のないデータ（`SHT_NOBITS`）。
    Bss,
}

/// ADR-074: 取り込んだ外部証跡の入力ファイル一つ。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct EvidenceInput {
    /// 0から、構成ID・パスの順に振った番号。値の`evidence_inputs`がこれを指す。
    pub id: u32,
    pub kind: EvidenceKind,
    pub build_profile_id: String,
    /// `--root`の中ならroot相対のPOSIXパス、外なら書かれたまま（絶対パス）。
    pub path: String,
    /// ファイル内容のSHA-256（`sha256:<hex>`）。
    pub sha256: String,
    /// 証跡がツールを書かないときはnull（推定しない）。`sarif`では`tool.driver.name`。
    pub tool: Option<String>,
    /// `sarif`では`tool.driver.version`。
    pub tool_version: Option<String>,
    /// `sarif`のとき、利用者が付けた規格の名前（取り込んだfindingの`rule.standard`）。
    /// ほかの種類ではnull。
    pub standard: Option<String>,
    /// `sarif`のとき、ファイルの中の`runs`の位置（0から）。ほかの種類ではnull。
    pub run: Option<u32>,
    /// `sarif`のとき、findingにしなかった種類の結果（`kind`が`fail`でない、または`level`が
    /// `none`）の数。ほかの種類ではnull。
    pub other_kinds: Option<u64>,
    /// この入力のうち、解析したどの関数・findingにも対応しなかった数（すべて対応したら0）。
    /// `stack_usage`では対応しなかった行、`sarif`では対応しなかった結果、`coverage`では
    /// 対応しなかった`DA`・`BRDA`の行。
    pub unmatched: u64,
}

/// ADR-074: 外部証跡の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceKind {
    /// GCC・Clangの`-fstack-usage`が書く`.su`。
    StackUsage,
    /// 外部ツールのSARIF 2.1.0のログ。`runs`の一つが入力一つ（ADR-076）。
    Sarif,
    /// LCOVのトレースファイル（`*.info`、ADR-077）。
    Coverage,
    /// リンク後のELFファイル（ADR-079）。
    Artifact,
}

/// 解析に使った設定ファイル。同じ設定で解析したと分かるように記録する（ADR-023）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ConfigSnapshot {
    /// `--root`配下ならroot相対のPOSIXパス、そうでなければ見つけたときのパス（相対のこともある）。
    pub path: String,
    /// ファイル内容のSHA-256（`sha256:<hex>`）。
    pub sha256: String,
}

impl Snapshot {
    pub const SCHEMA_VERSION: u32 = 49;
}

fn snapshot_schema_version(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type": "integer", "const": Snapshot::SCHEMA_VERSION})
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ToolInfo {
    pub lcm_version: String,
    pub engine_abi_version: u32,
    pub clang_version: String,
}

/// ビルド構成。1つの`compile_commands.json`が1つの構成になる（ADR-016）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ProfileSnapshot {
    /// `[A-Za-z0-9._-]+`、実行内で一意。
    pub build_profile_id: String,
    /// 利用者が指定したパス（POSIX区切りに正規化）。
    pub compile_commands: String,
    /// データベースのエントリ数。
    pub entry_count: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct FileSnapshot {
    /// ルートからの相対パス（POSIX区切り）。
    pub path: String,
    /// 入力ファイル内容のSHA-256（`sha256:<hex>`）。
    pub input_hash: String,
    pub analysis_status: AnalysisStatus,
    /// 構成ごとの解析記録。`Snapshot.profiles`と同じ順で、構成が無ければ空（ADR-016）。
    pub profiles: Vec<FileProfile>,
    pub values: Vec<MetricValue>,
    pub functions: Vec<FunctionSnapshot>,
    /// ファイルに書かれた`#define`ディレクティブ。全条件アームを含み、書かれた順（ADR-026）。
    pub macros: Vec<MacroSnapshot>,
    /// ファイルに書かれた本体を持つ`struct`/`union`の定義。全条件アームを含み、入れ子も含む。
    /// キーワードの書かれた順（ADR-054）。
    pub records: Vec<RecordSnapshot>,
    /// `enum`の定義（ADR-107）。書かれた順。どの構成のClangも読まなかったものはない。
    pub enums: Vec<EnumSnapshot>,
    /// ADR-035: 構成で処理された、ファイルに書かれた`#include`・`#include_next`の辺。
    /// 構成ID・位置・解決先の順。
    pub includes: Vec<IncludeRecord>,
    /// ADR-085: ファイルに書かれたファイルスコープの変数の定義。位置・名前の順。
    pub variables: Vec<VariableSnapshot>,
    /// ADR-105: 構成ごとの、ファイルに書かれた変数の宣言（定義でなく、外部リンケージのもの。
    /// ファイルスコープと関数の中）。構成ID・名前・定義の順。
    pub variable_declarations: Vec<VariableDeclaration>,
    /// ADR-055: 構成ごとの、ファイルに書かれたコードが関数を直接呼び出し以外で使う参照
    /// （`address`）。構成ID・名前・参照先の順。直接の呼び出しはADR-046の辺にある。
    pub symbol_references: Vec<SymbolReferenceRecord>,
    /// ADR-085: 構成ごとの、ファイルに書かれたコードがファイルスコープの変数を使う参照。
    /// 構成ID・関数ID（初期化子が先）・名前・参照先・使い方の順。
    pub variable_references: Vec<VariableReferenceRecord>,
    /// ADR-102: 解析したファイルの変数・関数の名前のうち、どの構成でもコンパイラが見なかった所
    /// （通らないアーム、マクロが捨てた引数、構成のデータベースにないファイルなど）に書かれた
    /// もの。名前の一致であり、参照ではない。行・名前の順。構成のない解析では空。
    pub uncompiled: Vec<UncompiledName>,
    /// ADR-069: 規則の検出。構成ID・位置・規則の順。`findings_availability`が利用可能な
    /// 構成のものだけを持つ。
    pub findings: Vec<FindingRecord>,
    /// ADR-069: 構成ごとの、findingを調べたか。ファイル・構成の`FUNCTION_COUNT`のEの可用性と
    /// 理由に従う。調べていない構成のfindingは0件ではない。
    pub findings_availability: Vec<FindingsAvailability>,
    /// ADR-119: 関数の外に書かれた字句を、外側の宣言ごとと指示の行ごとに分けたもの。全条件
    /// アームを含み、書かれた順。関数（`written_sha256`のあるもの）の外のどの字句も、ちょうど
    /// 一つの要素に入る。
    pub outside: Vec<OutsideText>,
}

/// ADR-119: 関数の外に書かれた宣言か指示の行一つ。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct OutsideText {
    /// 最初の字句の行。
    pub start_line: u32,
    /// 最後の字句の行。宣言の途中にある指示の行は、別の要素になる。
    pub end_line: u32,
    /// 字句の並びの指紋（`sha256:<hex>`）。位置、空白、コメントを含まない。
    pub sha256: String,
}

/// ADR-069: 規則の検出（finding）一つ。解析の診断（`diagnostics`）とは別。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FindingRecord {
    pub build_profile_id: String,
    pub rule: RuleRef,
    pub severity: FindingSeverity,
    /// 解析したファイルのルート相対パス。
    pub path: String,
    /// 位置（行、列）。マクロの展開から来たものはその展開の位置（関数のファイルの中）。
    pub position: [u32; 2],
    /// マクロの展開から来たとき、最も外側のマクロの名前（ADR-065と同じ形）。
    #[serde(rename = "macro")]
    pub macro_name: Option<String>,
    /// 含む関数のID。関数の外ならnull。
    pub function_id: Option<String>,
    pub message: String,
    /// 除外に当たればその除外。当たらなければnull。
    pub suppression: Option<Suppression>,
    /// 取り込んだ外部ツールの結果から作ったとき、その結果のあった証跡の入力のID
    /// （`evidence_inputs`の`id`。複数なら最小。ADR-076）。`lcm`・`clang`のfindingではnull。
    pub evidence_input: Option<u32>,
}

/// ADR-069: 規則の出どころ・版・ID。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
pub struct RuleRef {
    pub standard: RuleStandard,
    /// `lcm`は`1`、`clang`はClangの版。
    pub edition: String,
    pub rule_id: String,
}

/// ADR-069: 規則の出どころ（規格の名前）。`lcm`・`clang`と、取り込んだ外部ツールの結果に
/// 利用者が付けた名前（ADR-076）。
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct RuleStandard(String);

impl RuleStandard {
    /// `lcm`の規則。
    pub fn lcm() -> Self {
        Self("lcm".to_owned())
    }

    /// Clangの警告の規則。
    pub fn clang() -> Self {
        Self("clang".to_owned())
    }

    /// 利用者が付けた名前。名前の形は呼ぶ側が確かめる。
    pub fn named(name: &str) -> Self {
        Self(name.to_owned())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// `lcm`か`clang`か（取り込んだ外部ツールの規格ではない）。
    pub fn is_builtin(&self) -> bool {
        matches!(self.0.as_str(), "lcm" | "clang")
    }
}

/// ADR-069: findingの重大度。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum FindingSeverity {
    Error,
    Warning,
    Note,
}

/// ADR-069: findingに当たった除外。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Suppression {
    /// 除外の理由。取り込んだ結果の`suppressions`に当たったときは、その`justification`
    /// （なければnull）。
    pub reason: Option<String>,
    /// `lcm.toml`の`[[rules.exclusions]]`の何番目か（0から）。取り込んだ結果の
    /// `suppressions`に当たったときはnull（ADR-076）。
    pub exclusion: Option<u32>,
}

/// ADR-069: 構成ごとの、ファイルのfindingを調べたか。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct FindingsAvailability {
    pub build_profile_id: String,
    pub availability: Availability,
    pub unavailable_reason: Option<UnavailableReason>,
}

/// ADR-055: ファイルのコードが関数を直接呼び出し以外で使う参照一つ（構成、名前、参照先
/// ごとに1つ）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SymbolReferenceRecord {
    pub build_profile_id: String,
    /// 参照する関数のClangの名前。
    pub name: String,
    pub target_kind: SymbolTargetKind,
    /// `file`なら定義のあるファイルのルート相対パス、`external`・`ambiguous`ならnull。
    pub target: Option<String>,
}

/// ADR-085: ファイルスコープの変数への参照一つ（構成、参照する関数、名前、参照先、使い方
/// ごとに1つ）。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
pub struct VariableReferenceRecord {
    pub build_profile_id: String,
    /// 参照を書いた関数のID。ファイルスコープの変数の初期化子ならnull。
    pub function_id: Option<String>,
    /// 参照する変数の名前。
    pub name: String,
    pub target_kind: SymbolTargetKind,
    /// `file`なら定義のあるファイルのルート相対パス、`external`・`ambiguous`ならnull。
    pub target: Option<String>,
    pub usage: VariableUsage,
    /// 参照が書かれた所。パス、行、マクロ名（nullが先）の順で、空になることはない。
    pub positions: Vec<VariablePosition>,
}

/// ADR-109: 変数への参照が書かれた所一つ（パス、行、マクロ名ごとに1つ）。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
pub struct VariablePosition {
    /// ルート相対パス。関数の本体の中で`#include`したファイルなら、関数のファイルと違う。
    pub path: String,
    /// 変数の名前か`macro`の名前が書かれた行。解析の対象でないファイルに書かれていれば、それを
    /// 読む、解析したファイルの`#include`の行。
    pub line: u32,
    /// 変数の名前がマクロの置換リストか`##`から来るとき、その行に書かれたマクロの名前（行に
    /// 変数の名前はない）。行に変数の名前があるとき（マクロの引数の中を含む）と、`#include`の
    /// 行ではnull。
    #[serde(rename = "macro")]
    pub macro_name: Option<String>,
}

/// ADR-102: コンパイラが見なかった所に書かれた名前一つ（行、含む関数、名前、マクロごとに1つ）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct UncompiledName {
    pub line: u32,
    /// 含む関数のID。関数の外ならnull。
    pub function_id: Option<String>,
    pub name: String,
    /// ADR-114: その行に書かれたマクロの名前で、置換リストをたどると`name`に着くもの。`name`
    /// そのものが書かれていればnull。
    #[serde(rename = "macro")]
    pub macro_name: Option<String>,
}

/// ADR-085: 変数の使い方。`address_const`は、`const`の付いた型へのポインタとしてアドレスを
/// 取ること、`address`は、それ以外の形でアドレスを取ること。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum VariableUsage {
    Read,
    Write,
    ReadWrite,
    AddressConst,
    Address,
}

impl VariableUsage {
    /// 名前で変数に書く使い方か。
    pub fn writes(self) -> bool {
        matches!(self, Self::Write | Self::ReadWrite)
    }
}

/// ADR-055: 参照先の種類。`file`は解析したファイルの定義、`external`は解析したファイルに
/// 定義がない名前、`ambiguous`は構成に外部リンケージの定義が2つ以上ある名前。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum SymbolTargetKind {
    File,
    External,
    Ambiguous,
}

/// ADR-035: includeグラフの辺一つ。同じ位置のディレクティブが翻訳単位で別のファイルに
/// 解決されれば、位置ごとに複数の辺になる。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct IncludeRecord {
    pub build_profile_id: String,
    /// ディレクティブの`#`の[行,列]。
    pub position: [u32; 2],
    /// 解決先のノードID。`file`ならルート相対パス、`external`ならディレクティブに
    /// 書かれた名前を区切りごと（`<stdio.h>`、`"port.h"`）。
    pub target: String,
    pub target_kind: IncludeTargetKind,
}

/// ADR-035: 解決先がルートの中のファイルか、ルートの外か。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum IncludeTargetKind {
    File,
    External,
}

/// 1ファイルの1構成での解析記録（ADR-016）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct FileProfile {
    pub build_profile_id: String,
    /// `not_analyzed`は、このファイルがその構成で解析する翻訳単位でも、その翻訳単位が読んだ
    /// ファイルでもないこと（ADR-016、ADR-024）。
    pub analysis_status: AnalysisStatus,
    /// 圧縮JSON配列としたargvのSHA-256（`sha256:<hex>`）。翻訳単位でなければnull。
    pub command_hash: Option<String>,
    /// Clangが読んだ全ファイルの（パス、SHA-256）から作るSHA-256（`sha256:<hex>`）。翻訳単位でなければnull。
    pub dependency_hash: Option<String>,
    /// ADR-024: この構成でこのファイルを読んだ翻訳単位（ルートからの相対パス、解析順）。
    /// 翻訳単位自身のエントリと、どの翻訳単位も読まなかった構成ではnull。
    pub translation_units: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct FunctionSnapshot {
    /// ファイルの中で一意。source関数は（ルート相対パス、頭の開始[行,列]、署名、閉じる`}`の
    /// 条件分岐の経路、本体の[`{`の[行,列], `}`の[行,列]]）の圧縮JSON配列（ADR-025）。
    pub id: String,
    /// ファイル上の名前。アームごとに頭が違い名前も違う関数ではnull（ADR-025 R3）。
    pub name: Option<String>,
    /// `name`がnullのとき、アームの頭部が付ける異なる名前を読む順に並べたもの（2つ以上）。
    /// `name`があるときはnull（Issue #71）。
    pub arm_names: Option<Vec<String>>,
    /// 対応したE関数のClangの名前が`name`と異なり、関数をコンパイルする全構成で
    /// 同じときのその名前。構成によって異なるとき（警告の診断が付く）と、
    /// `effective_only`レコードではnull（ADR-022）。
    pub effective_name: Option<String>,
    pub origin: FunctionOrigin,
    pub source_range: SourceRange,
    pub values: Vec<MetricValue>,
    /// ADR-046: 構成ごとの、この関数からの呼び出しの辺。構成ID・呼び出し先の種類・
    /// 呼び出し先の順。
    pub calls: Vec<CallRecord>,
    /// ADR-058: 構成ごとの、この関数をコンパイルした翻訳単位。関数をコンパイルした構成だけを、
    /// 構成の順に持つ。
    pub translation_units: Vec<FunctionTranslationUnits>,
    /// ADR-065: 構成ごとの、volatileアクセスとレジスタアクセスの列挙。値が利用可能な構成の
    /// ものだけを、構成ID・位置・種類・`volatile`・`register`・`macro`の順に並べる。
    pub accesses: Vec<AccessRecord>,
    /// ADR-068: 構成ごとの、ISRと判定した根拠。ISRと判定した構成のものだけを、構成ID・
    /// 種類・詳細の順に並べる。
    pub isr_evidence: Vec<IsrEvidence>,
    /// ADR-119: 頭から本体の終わりまでの、書かれた字句の並びの指紋（`sha256:<hex>`）。全条件
    /// アームと、中の指示の行を含む。位置、空白、コメントを含まない。展開前の走査が頭を読めない
    /// 関数（`effective_only`）ではnull。
    pub written_sha256: Option<String>,
    /// ADR-119: 構成ごとの、プリプロセスの後の字句の並びの指紋。構成の順。関数をコンパイルしない
    /// 構成のものはない。
    pub compiled: Vec<CompiledFunction>,
}

/// ADR-119: 一つの構成での、関数のプリプロセスの後の字句の並びの指紋。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct CompiledFunction {
    pub build_profile_id: String,
    /// `sha256:<hex>`。ヘッダーの関数で翻訳単位により違えば、異なる指紋を並べ替えたものの
    /// SHA-256。利用不可（ファイルの翻訳単位がEを出せなかったなど）ならnull。
    pub compiled_sha256: Option<String>,
    /// `compiled_sha256`がnullである理由。nullでなければnull。
    pub unavailable_reason: Option<UnavailableReason>,
}

/// ADR-068: 関数をISRと判定した根拠の1つ。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
pub struct IsrEvidence {
    pub build_profile_id: String,
    pub kind: IsrEvidenceKind,
    /// `attribute`では属性の名前と引数（`interrupt("IRQ")`、`signal`など）、`name`では
    /// 名前が合った`isr_names`のパターン。
    pub detail: String,
}

/// ADR-068: ISRの根拠の種類。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum IsrEvidenceKind {
    /// その構成のターゲットでClangが割り込みハンドラの属性として受け付けたもの。
    Attribute,
    /// 関数のClangの名前が`[embedded]`の`isr_names`のパターンに合ったもの。
    Name,
}

/// ADR-065: 1つの構成で、位置・種類・2つの真偽・レジスタの規則とパターン（ADR-071）・
/// `macro`が同じアクセスをまとめたもの。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
pub struct AccessRecord {
    pub build_profile_id: String,
    /// 対象の式の開始位置のexpansion locationの[行, 列]（関数のファイルの中。関数本体の
    /// 中の`#include`から来たアクセスは、その`#include`ディレクティブの位置）。
    pub position: [u32; 2],
    pub kind: AccessKind,
    /// 対象の型がvolatile修飾されている。
    pub volatile: bool,
    /// 対象がレジスタ（固定アドレスにあるか、ADR-071の登録に当たる）。
    pub register: bool,
    /// ADR-071: レジスタとした規則。レジスタでなければnull。
    pub register_rule: Option<RegisterRule>,
    /// ADR-071: `type`・`variable`の規則で合ったパターン（名前順で最初のもの）。
    /// `address`とレジスタでないものはnull。
    pub register_pattern: Option<String>,
    /// 対象の式がマクロの展開から来たとき、最も外側のマクロの名前。
    #[serde(rename = "macro")]
    pub macro_name: Option<String>,
    /// まとめたアクセスの数。
    pub count: i64,
}

/// ADR-071: アクセスをレジスタアクセスとした規則（優先の順）。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum RegisterRule {
    /// たどった先が整数の定数式（ADR-065の固定アドレス）。
    Address,
    /// たどる途中のオブジェクトの型の名前が`register_types`のパターンに合う。
    Type,
    /// たどった先の変数の名前が`register_variables`のパターンに合う。
    Variable,
}

/// ADR-065: アクセスの種類。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum AccessKind {
    /// glvalueから値を読む変換。
    Read,
    /// 単純代入`=`の左辺。
    Write,
    /// 複合代入の左辺、`++`・`--`の対象。
    ReadWrite,
}

/// ADR-058: 1つの構成で関数をコンパイルした翻訳単位（その関数のEが`not_applicable`
/// でなかった翻訳単位）と、翻訳単位によって値が違う関数の翻訳単位ごとの値。
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct FunctionTranslationUnits {
    pub build_profile_id: String,
    /// 翻訳単位の主ファイルのルート相対パス（POSIX区切り）、昇順。
    pub translation_units: Vec<String>,
    /// 関数の値がこの構成で`unknown/translation_unit_dependent`のときだけ、
    /// `translation_units`の順に、その翻訳単位で求めた関数のE・Dの値一式。ほかではnull
    /// （どの翻訳単位から見ても関数の値と同じ）。
    pub translation_unit_values: Option<Vec<TranslationUnitValues>>,
}

/// ADR-058: 1つの翻訳単位から見た関数の値。
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct TranslationUnitValues {
    pub translation_unit: String,
    pub values: Vec<MetricValue>,
}

/// ADR-046: 呼び出しグラフの辺一つ。同じ呼び出し元から同じ呼び出し先への呼び出しは、
/// 構成ごとに1つの辺にまとめて数を持つ。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct CallRecord {
    pub build_profile_id: String,
    pub target_kind: CallTargetKind,
    /// 呼び出し先のノードID。`function`なら関数のID、`external`・`ambiguous`なら関数の
    /// 名前、`indirect`ならnull。
    pub target: Option<String>,
    /// 呼び出しの数（呼び出し箇所の数）。
    pub count: i64,
}

/// ADR-046: 呼び出し先の種類。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum CallTargetKind {
    /// 解析した関数のレコード。
    Function,
    /// 解析した関数に定義がない、名前だけの外部ノード。
    External,
    /// 同じ構成に外部リンケージの定義が2つ以上ある名前。
    Ambiguous,
    /// 関数ポインタを通した呼び出し（呼び出し先なし）。
    Indirect,
}

/// マクロ定義（`#define`ディレクティブ一つ、ADR-026）。構成をまたいで同じ位置の定義は同じ
/// エンティティ。
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct MacroSnapshot {
    /// （ルート相対パス、マクロ名トークンの[行,列]）の圧縮JSON配列。
    pub id: String,
    pub name: String,
    pub kind: MacroKind,
    /// `#`からディレクティブの最後のトークンまで（行継続を含む）。
    pub source_range: SourceRange,
    pub values: Vec<MetricValue>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MacroKind {
    ObjectLike,
    FunctionLike,
}

/// struct/unionの定義（本体を持つもの一つ、ADR-054）。構成をまたいで同じ位置の定義は同じ
/// エンティティ。
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct RecordSnapshot {
    /// （ルート相対パス、`struct`/`union`キーワードの[行,列]）の圧縮JSON配列。
    pub id: String,
    /// タグ。匿名ならnull。
    pub name: Option<String>,
    /// ADR-082: 定義と同じ`typedef`の宣言で付けた、名前だけの宣言子の名前。読む順で、同じ名前は
    /// 一度。なければ空の配列、展開前に決められなければnull。
    pub aliases: Option<Vec<String>>,
    pub kind: RecordKind,
    /// キーワードから本体の`}`まで。
    pub source_range: SourceRange,
    pub values: Vec<MetricValue>,
    /// 構成ごとの配置の証跡（ADR-080）。構成の順。
    pub clang_record_layout: Vec<ClangRecordLayout>,
}

impl RecordSnapshot {
    /// recordを対応させ、指定する名前: タグ、なければ最初の別名（ADR-082）。
    pub fn known_as(&self) -> Option<&str> {
        self.name
            .as_deref()
            .or_else(|| self.aliases.as_ref()?.first().map(String::as_str))
    }
}

/// ADR-080: 一つの構成のターゲットについてClangが計算した、struct/unionの配置。証跡であって
/// 指標ではない。商用コンパイラやGCCの配置との一致は主張しない。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ClangRecordLayout {
    pub build_profile_id: String,
    pub availability: Availability,
    pub unavailable_reason: Option<UnavailableReason>,
    /// 利用不可なら、`alignment_bytes`・`members`とともにnull。
    pub size_bytes: Option<i64>,
    pub alignment_bytes: Option<i64>,
    /// ADR-107: ターゲットのバイトの順。利用不可ならnull。
    pub byte_order: Option<ByteOrder>,
    /// 宣言の順。名前のないビットフィールドを含む。
    pub members: Option<Vec<LayoutMember>>,
    /// ADR-112: この構成のClangが読んだ、定義を宣言指定子に含む`typedef`の宣言の、名前だけの
    /// 宣言子（ポインタ・配列・関数の宣言子と、別の宣言で付けた別名は含まない）の名前。マクロの
    /// 展開後に読み、読む順で、同じ名前は一度。なければ空の配列、利用不可ならnull。
    pub typedef_names: Option<Vec<String>>,
}

/// ADR-107: ターゲットのバイトの順。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ByteOrder {
    Little,
    Big,
}

/// ADR-080: member一つの位置と、ADR-107の型。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LayoutMember {
    pub bit_field: bool,
    /// 匿名の入れ子と名前のないビットフィールドはnull。
    pub name: Option<String>,
    /// memberを持つrecordの先頭からのビット位置。
    pub offset_bits: i64,
    /// ビットフィールドは宣言した幅、ほかは型の大きさ。可変長の末尾配列は0。
    pub size_bits: i64,
    #[serde(rename = "type")]
    pub member_type: MemberType,
}

/// ADR-107: memberの型。typedefと修飾子（`_Atomic`を含む）を除き、配列は要素まで外したもの。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct MemberType {
    pub kind: TypeKind,
    /// 配列の要素（配列でなければその型）の大きさ。`_Atomic`の型は、`_Atomic`の付いた型の
    /// 大きさ。ビットフィールドは宣言した型の大きさ。
    pub element_bits: i64,
    /// 配列の長さを外側から並べたもの。配列でなければ空。長さのない配列はnull。
    pub dimensions: Vec<Option<i64>>,
    /// 要素の、Clangの正準型の綴り。表示用で、名前のない定義の場所は出さない。
    pub spelling: String,
    /// `enum`・`struct`・`union`の定義のID。定義がエンティティでなければ（解析したファイルの
    /// 外、マクロの置換リストの中、`exclude`で除いたファイル）null。ほかの`kind`もnull。
    pub target: Option<String>,
}

/// ADR-107: memberの型の種類。`char`はターゲットの符号に従う。`_BitInt`・`_Complex`・
/// ベクターなどは`other`。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum TypeKind {
    SignedInteger,
    UnsignedInteger,
    Boolean,
    Floating,
    Pointer,
    Enum,
    Struct,
    Union,
    Other,
}

/// ADR-107: ファイルに書かれた`enum`の定義で、どれかの構成のClangが読んだもの。証跡であって
/// 指標ではない。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct EnumSnapshot {
    /// （ルート相対パス、`enum`キーワードの[行,列]）の圧縮JSON配列。
    pub id: String,
    /// タグ、なければ定義と同じ宣言の最初のtypedefの名前、それもなければnull。構成や翻訳単位で
    /// 違えば、最初の構成の最初の翻訳単位のもの。
    pub name: Option<String>,
    /// 構成ごとの値。構成の順。
    pub profiles: Vec<EnumProfile>,
}

/// ADR-107: 一つの構成の`enum`。利用不可なら`size_bits`・`signed`・`constants`はnull。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct EnumProfile {
    pub build_profile_id: String,
    pub availability: Availability,
    pub unavailable_reason: Option<UnavailableReason>,
    pub size_bits: Option<i64>,
    /// Clangが選んだ整数型の符号。
    pub signed: Option<bool>,
    /// 宣言の順。
    pub constants: Option<Vec<EnumConstant>>,
}

/// ADR-107: `enum`の定数一つ。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnumConstant {
    pub name: String,
    /// 10進の文字列。
    pub value: String,
}

/// ファイルスコープの変数の定義（仮定義を含む。ADR-085）。同じファイルの同じ名前の定義は、
/// 構成をまたいで同じエンティティ。
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct VariableSnapshot {
    /// （ルート相対パス、名前）の圧縮JSON配列。
    pub id: String,
    pub name: String,
    /// 名前の[行,列]。初期化子のある定義、なければ最初の仮定義のもの。構成で違えば、定義が
    /// ある最初の構成のもの。
    pub position: [u32; 2],
    /// 定義がある構成ごとの性質。構成の順。
    pub profiles: Vec<VariableProfile>,
    pub values: Vec<MetricValue>,
}

/// ADR-105: ファイルに書かれた宣言が宣言する変数一つ（構成、名前、定義ごとに1つ）。定義は
/// `variable_references`の参照先と同じ規則で、翻訳単位ごとに決まる。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
pub struct VariableDeclaration {
    pub build_profile_id: String,
    pub name: String,
    pub target_kind: SymbolTargetKind,
    /// `file`なら定義のあるファイルのルート相対パス、`external`・`ambiguous`ならnull。
    pub target: Option<String>,
}

/// ADR-085: 一つの構成での、変数の定義の性質。ヘッダーの変数で、読む翻訳単位によって違う
/// ものはnull（警告`translation_unit_dependent`が付く）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct VariableProfile {
    pub build_profile_id: String,
    pub internal_linkage: Option<bool>,
    /// 型（配列は要素の型）に`const`が付いているか。
    #[serde(rename = "const")]
    pub is_const: Option<bool>,
    /// 型（配列は要素の型）に`volatile`が付いているか。
    #[serde(rename = "volatile")]
    pub is_volatile: Option<bool>,
    /// 属性`used`・`retain`・`weak`のどれかがある。名前の参照がなくても使われ得る。
    pub kept: Option<bool>,
    /// ADR-095: 名前がマクロの展開から来る（引数として渡した名前、`##`で作った名前）とき、
    /// いちばん外側の展開のマクロ名。ヘッダーの変数で翻訳単位によって違えば、バイト順で最初の
    /// もの。nullはどの翻訳単位でもマクロが作らないことを表す。
    #[serde(rename = "macro")]
    pub macro_name: Option<String>,
    /// 内部リンケージの定義がヘッダーにあり、2つ以上の翻訳単位が読む（翻訳単位ごとに別の
    /// 実体になる）。`internal_linkage`がnullならnull。
    pub copied: Option<bool>,
    /// ADR-119: 定義の宣言の、プリプロセスの後の字句の並びの指紋（`sha256:<hex>`）。同じ宣言に
    /// 並ぶほかの変数の字句も含む。ヘッダーの変数で翻訳単位により違えば、異なる指紋を並べ替えた
    /// もののSHA-256で、読む翻訳単位のどれかがEを出せなければnull（利用不可）。
    pub compiled_sha256: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RecordKind {
    Struct,
    Union,
}

/// 関数レコードの由来（ADR-016）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FunctionOrigin {
    /// 入力ソースの関数定義。S値と、構成ごとのE/D値を持つ。
    Source,
    /// ある構成の展開でだけ現れた関数（マクロ生成等）。その構成のE値だけを持つ。
    EffectiveOnly,
}

/// 1始まりの物理行・バイト位置（列）。両端を含む（ADR-004）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SourceRange {
    pub start: [u32; 2],
    pub end: [u32; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisStatus {
    Complete,
    Partial,
    NotAnalyzed,
}

/// 値レコード。スコープに依存しない一つの型とする（`docs/basic-design.md` §6）。
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct MetricValue {
    pub metric_id: String,
    pub scope: Scope,
    pub entity_kind: EntityKind,
    pub entity_id: String,
    /// E/Dおよびprofile依存のM/P値では必須、S値ではnull。
    pub build_profile_id: Option<String>,
    /// `availability=available` の場合だけ数値を持つ。
    pub value: Option<serde_json::Number>,
    /// ratioの値だけが持つ。再計算に使う内部カウント（`docs/metric-catalog.md` §11）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub numerator: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub denominator: Option<i64>,
    pub formula_version: String,
    pub availability: Availability,
    pub unavailable_reason: Option<UnavailableReason>,
    /// ADR-074: 外部証跡の行から作った推定値（証跡の行を使わない値では出さない）。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub estimated: bool,
    /// ADR-077: 実行して測った値（カバレッジ）。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub measured: bool,
    /// ADR-074: 値の元になった入力（スナップショットの`evidence_inputs`）のID。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub evidence_inputs: Vec<u32>,
}

/// 値の対象。関数・マクロ等は、それを計測するmetricの実装時に追加する。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EntityKind {
    File,
    Function,
    /// ADR-026: マクロ定義。
    Macro,
    /// ADR-054: struct/unionの定義。
    Record,
    /// ADR-085: ファイルスコープの変数の定義。
    Variable,
    /// ADR-079: リンク後のELFファイル。
    Artifact,
}

/// FR-035。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Availability {
    Available,
    NotAvailable,
    Unknown,
    NotApplicable,
}

/// ADR-006「可用性理由のenum」。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnavailableReason {
    MissingBuildProfile,
    MissingHeader,
    MissingSysroot,
    UnsupportedCompilerFlag,
    UnsupportedLanguageExtension,
    AmbiguousSourceRange,
    UnprovenSourceStructure,
    UnresolvedEffectiveStructure,
    UnmatchedFunction,
    FrontendError,
    AnalysisLimitExceeded,
    MissingExternalEvidence,
    ToolNotInstalled,
    NotApplicable,
    // ADR-024: ヘッダーの値が、それを読んだ翻訳単位によって違う。
    TranslationUnitDependent,
    // ADR-083: 1つの翻訳単位が同じ関数定義を2回以上読み、読み込みによって値が違う。
    InclusionDependent,
    // ADR-089: 翻訳単位の解析で`lcm`自身の誤りが起きた。
    InternalError,
    // ADR-046: 呼び出し先の名前に、同じ構成で外部リンケージの定義が2つ以上ある。
    AmbiguousCallTarget,
    // ADR-046: 呼び出しを見落とし得る翻訳単位がある。
    IncompleteCallGraph,
    // ADR-085: 変数の名前への参照に、同じ構成で外部リンケージの定義が2つ以上あって参照先が
    // 決まらないものがある（`VARIABLE_*`）。
    AmbiguousDefinition,
    // ADR-085: 変数への参照を見落とし得る翻訳単位がある（`VARIABLE_*`）。
    IncompleteSymbolReferences,
    // 依存の辺を見落とし得るものがある。ADR-057: モジュールのファイルに、利用不可の理由が
    // `missing_build_profile`以外のものがある（`lcm report`の行に出る）。ADR-062: 構成の
    // recordに、`TYPE_FAN_OUT`の利用不可の理由が`missing_build_profile`・`not_applicable`
    // 以外のものがある（`TYPE_FAN_IN`・`TYPE_CYCLE_COUNT`の値に出る）。
    IncompleteDependencyGraph,
    // ADR-067: `lcm.toml`の`[embedded]`に`blocking_apis`がない（`BLOCKING_CALL_COUNT`）。
    MissingApiList,
    // ADR-074: その構成に外部証跡の指定がない、または指定したが関数に対応する行がない。
    MissingEvidence,
    // ADR-074: 関数のスタック使用量に上限がない（`.su`の種類が`dynamic`）。
    UnboundedDynamicStack,
    // ADR-075: 関数からたどり着く関数が再帰の強連結成分に入り、経路の長さに上限がない
    // （`CALL_CHAIN_DEPTH`）。
    RecursiveCallPath,
    // ADR-075: 関数からたどり着く関数が関数ポインタを通して呼び、その先の経路を推定しない
    // （`CALL_CHAIN_DEPTH`）。
    IndirectCallPath,
    // ADR-078: 関数からたどり着く関数が解析していない関数（ライブラリ）を呼び、そのフレームの
    // 大きさが分からない（`STACK_PATH_ESTIMATE`）。
    ExternalCallPath,
    // ADR-078: 関数からたどり着く関数の`STACK_ALLOCATION_ESTIMATE`が、`dynamic`でも行が
    // ないのでもない理由で利用不可（`STACK_PATH_ESTIMATE`）。
    IncompleteStackEvidence,
    // ADR-115: 構成の翻訳単位が全部そろわないと決まらないマクロとincludeの値を、ほかの
    // 翻訳単位の解析が完全でなく見落とし得るので決められない。そのファイル自身の単位が
    // 失敗したときは、その理由を持つ。
    IncompleteTranslationUnit,
}

/// ADR-091: the diagnostic of a database entry whose file cannot be analyzed.
pub const SOURCE_PATH_INVALID: &str = "source_path_invalid";

/// ADR-091, ADR-097: the units without a file in the snapshot, among the
/// `diagnostics` that are of no file: a database entry whose file cannot be
/// analyzed, and a file on which the engine gave not even S/P. Each comes with
/// its build profile, and is a translation unit whose analysis is not
/// complete; every judgement of that is this one.
pub fn unusable_entries(diagnostics: &[Diagnostic]) -> impl Iterator<Item = (&str, &Diagnostic)> {
    diagnostics
        .iter()
        .filter_map(|diagnostic| Some((diagnostic.build_profile_id.as_deref()?, diagnostic)))
}

/// The build profiles with an entry of [`unusable_entries`].
pub fn profiles_with_unusable_entries(diagnostics: &[Diagnostic]) -> BTreeSet<&str> {
    unusable_entries(diagnostics)
        .map(|(profile, _)| profile)
        .collect()
}

/// 封筒の`diagnostics`の1件（ADR-007）。解析したファイルかスナップショット全体
/// （ADR-091の使えないエントリ、ADR-097の値を作れないファイル）に属し、一緒に保存される（ADR-017 版3）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Diagnostic {
    pub severity: DiagnosticSeverity,
    /// 診断コード（snake_case）。入力ソースの警告とビルド構成の診断で語彙が違う。
    pub code: String,
    pub message: String,
    /// 解析したファイル（ルートからの相対パス）。ビルド構成の診断も同じ。
    /// 使えないエントリ（`source_path_invalid`）ではデータベースの`file`の文字列。
    pub path: String,
    pub build_profile_id: Option<String>,
    /// 解析したファイル自身の中を指さない診断ではnull。
    pub source_range: Option<SourceRange>,
    /// Clangが報告した位置（読んだヘッダーを含む）。入力ソースの警告ではnull。
    pub location: Option<DiagnosticLocation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticSeverity {
    Error,
    Warning,
}

/// `path`はルート配下ならルートからの相対パス（POSIX区切り）、そうでなければ絶対パス。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DiagnosticLocation {
    pub path: String,
    pub line: u32,
    pub column: u32,
}
