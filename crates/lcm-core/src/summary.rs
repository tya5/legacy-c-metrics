//! `lcm analyze --summary` (ADR-088): the result without the entity records.

use schemars::JsonSchema;
use serde::Serialize;

use crate::{CacheReport, DiagnosticSeverity, ProfileSnapshot, UnavailableReason};

/// `lcm analyze --summary` の封筒の `result`。数は保存したスナップショットから求める。
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct AnalyzeSummary {
    /// `--db`に保存したスナップショットの整数ID（`--summary`は`--db`が必須）。
    pub snapshot_id: Option<i64>,
    pub profiles: Vec<ProfileSnapshot>,
    /// この実行で翻訳単位のキャッシュ（ADR-056）が再利用した・解析し直した件数。`--no-cache`ならnull。
    pub cache: Option<CacheReport>,
    /// 解析したファイルの数。
    pub files: u64,
    /// ファイル・関数・マクロ定義・record・成果物（ADR-079）の値の数（可用性ごと）。
    pub values: ValueCounts,
    /// `not_available`と`unknown`の値の内訳。構成ID（構成のない値はnull）、理由の順。
    pub unavailable: Vec<UnavailableCount>,
    /// 診断の件数。構成ID、`severity`、`code`の順。
    pub diagnostics: Vec<DiagnosticCount>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ValueCounts {
    pub available: u64,
    pub not_applicable: u64,
    pub not_available: u64,
    pub unknown: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct UnavailableCount {
    pub build_profile_id: Option<String>,
    pub unavailable_reason: UnavailableReason,
    pub values: u64,
    /// そのような値を持つファイルの数。
    pub files: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct DiagnosticCount {
    pub build_profile_id: Option<String>,
    pub severity: DiagnosticSeverity,
    pub code: String,
    pub count: u64,
}
