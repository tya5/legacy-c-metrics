//! スナップショット型（`docs/basic-design.md` §6）。`functions` は関数単位metricの実装時に追加する。

use schemars::JsonSchema;
use serde::Serialize;

use crate::Scope;

/// `lcm analyze` の封筒の `result`。
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Snapshot {
    pub snapshot_schema_version: u32,
    pub tool: ToolInfo,
    pub files: Vec<FileSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ToolInfo {
    pub lcm_version: String,
    pub engine_abi_version: u32,
    pub clang_version: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct FileSnapshot {
    /// ルートからの相対パス（POSIX区切り）。
    pub path: String,
    /// 入力ファイル内容のSHA-256（`sha256:<hex>`）。
    pub input_hash: String,
    pub analysis_status: AnalysisStatus,
    pub values: Vec<MetricValue>,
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
    pub formula_version: String,
    pub availability: Availability,
    pub unavailable_reason: Option<UnavailableReason>,
}

/// 値の対象。関数・マクロ等は、それを計測するmetricの実装時に追加する。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EntityKind {
    File,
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnavailableReason {
    MissingBuildProfile,
    MissingHeader,
    MissingSysroot,
    UnsupportedCompilerFlag,
    UnsupportedLanguageExtension,
    AmbiguousSourceRange,
    MissingExternalEvidence,
    ToolNotInstalled,
    NotApplicable,
}
