//! `lcm analyze --summary` (ADR-088): the result without the entity records.

use schemars::JsonSchema;
use serde::Serialize;

use crate::{CacheReport, Diagnostic, DiagnosticSeverity, ProfileSnapshot, UnavailableReason};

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
    /// 診断`missing_header`のヘッダーの名前ごとに、当たった翻訳単位の数。数の多い順、次に名前（ADR-103）。
    pub missing_headers: Vec<MissingHeaderCount>,
    /// `status`を`partial`にしたものの理由ごとの数（`--require-complete`と同じ規則）。理由の順。
    /// 空なら`complete`（ADR-103）。
    pub incomplete: Vec<IncompleteCount>,
    /// 解析が完全でない翻訳単位のある構成ごとの、その数と最初のもの（ADR-115）。構成ID順。
    /// なければ空。
    pub incomplete_translation_units: Vec<IncompleteUnits>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct IncompleteUnits {
    pub build_profile_id: String,
    /// `lcm impact`の`counts`の`incomplete_translation_units`と同じ数。
    pub count: u64,
    /// 解析した単位のうち入力順で最初のもののパス。使えないデータベースのエントリだけなら、
    /// 保存した診断の順で最初のものの`path`。
    pub first: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct MissingHeaderCount {
    /// `#include`に書かれたヘッダーの名前。
    pub header: String,
    pub translation_units: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct IncompleteCount {
    /// 値の`unavailable_reason`。使えないデータベースのエントリと結果のないファイルは診断の`code`、
    /// 値に理由が出ないのに`analysis_status`がcompleteでないファイルは`analysis_status`。
    pub reason: String,
    /// 理由がこれの`not_available`と`unknown`の値の数。値を持たないものは0。
    pub values: u64,
    pub files: u64,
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
    /// その構成・`severity`・`code`の最初の診断（スナップショットの順）。封筒の`diagnostics`の
    /// 要素と同じ形（ADR-106）。
    pub first: Diagnostic,
}
