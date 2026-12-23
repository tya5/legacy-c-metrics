//! スナップショット型（`docs/basic-design.md` §6）。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::Scope;

/// `lcm analyze` の封筒の `result`。
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Snapshot {
    #[schemars(schema_with = "snapshot_schema_version")]
    pub snapshot_schema_version: u32,
    pub tool: ToolInfo,
    /// `--compile-commands` で与えたビルド構成。与えなければ空（ADR-016）。
    pub profiles: Vec<ProfileSnapshot>,
    pub files: Vec<FileSnapshot>,
}

impl Snapshot {
    pub const SCHEMA_VERSION: u32 = 4;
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
    pub values: Vec<MetricValue>,
    pub functions: Vec<FunctionSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct FunctionSnapshot {
    pub id: String,
    pub name: String,
    pub source_range: SourceRange,
    pub values: Vec<MetricValue>,
}

/// 1始まりの物理行・バイト位置（列）。両端を含む（ADR-004）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SourceRange {
    pub start: [u32; 2],
    pub end: [u32; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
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
}

/// 値の対象。関数・マクロ等は、それを計測するmetricの実装時に追加する。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EntityKind {
    File,
    Function,
}

/// FR-035。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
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
    AnalysisLimitExceeded,
    MissingExternalEvidence,
    ToolNotInstalled,
    NotApplicable,
}
