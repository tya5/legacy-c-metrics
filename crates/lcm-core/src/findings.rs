//! `lcm findings` の出力（ADR-070）。

use schemars::JsonSchema;
use serde::Serialize;

use crate::{
    FindingSeverity, Incompatibility, RuleRef, RuleStandard, Suppression, UnavailableReason,
};

/// 保存済みスナップショットのfindingの一覧と集計。封筒の`result`。
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Findings {
    /// `--base`のときだけ。
    pub base_snapshot_id: Option<i64>,
    /// 構成ID、`standard`、`rule_id`、`severity`ごとの件数（この順）。
    pub counts: Vec<FindingCount>,
    /// `--config`の`[rules] fail_on`（`standard:rule_id`）。書かれた順。`--config`がなければ空。
    pub fail_on: Vec<String>,
    /// すべてのfinding（除外済みも）。パス、構成ID、行、列、規則の`standard`・`rule_id`、
    /// `message`の順。
    pub findings: Vec<FindingRow>,
    /// 互換でない点。`--base`と`--allow-incompatible`のときだけ空でなくなる。
    pub incompatibilities: Vec<Incompatibility>,
    pub snapshot_id: i64,
    /// findingを調べていないファイルの数（構成IDと理由ごと）。0件とは数えない。
    pub unexamined: Vec<Unexamined>,
}

/// finding一つ。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct FindingRow {
    /// 含む関数が名前を持たないとき、そのアームの名前（ADR-025 R3）。ほかはnull。
    pub arm_names: Option<Vec<String>>,
    pub build_profile_id: String,
    /// 位置の列（ADR-004のバイト位置）。
    pub column: u32,
    /// 含む関数のID。関数の外ならnull。
    pub entity_id: Option<String>,
    /// 取り込んだ外部ツールの結果から作ったとき、その結果のあった証跡の入力のID（ADR-076）。
    /// `lcm`・`clang`のfindingではnull。
    pub evidence_input: Option<u32>,
    /// 失敗に数えるか（`suppression`がnullで、規則が`fail_on`にあり、`status`が`existing`でない）。
    pub failing: bool,
    pub line: u32,
    /// マクロの展開から来たとき、最も外側のマクロの名前。
    #[serde(rename = "macro")]
    pub macro_name: Option<String>,
    pub message: String,
    /// 解析したファイルのルート相対パス。
    pub path: String,
    pub rule: RuleRef,
    pub severity: FindingSeverity,
    /// `--base`のときだけ。
    pub status: Option<FindingStatus>,
    /// 除外に当たればその除外。
    pub suppression: Option<Suppression>,
    /// 含む関数の名前。名前のない関数と、関数の外ではnull。
    pub symbol: Option<String>,
}

/// `--base`のときのfindingの分類。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FindingStatus {
    /// baseに同じキーのfindingが、headより少ない。
    New,
    /// baseに同じキーのfindingが、head以上にある。
    Existing,
}

/// 構成・規則・重大度ごとの件数（ADR-024でまとめた後）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct FindingCount {
    pub build_profile_id: String,
    pub failing: u64,
    pub findings: u64,
    pub rule_id: String,
    pub severity: FindingSeverity,
    pub standard: RuleStandard,
    pub suppressed: u64,
}

/// findingを調べていないファイルの数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Unexamined {
    pub build_profile_id: String,
    pub files: u64,
    pub reason: Option<UnavailableReason>,
}
