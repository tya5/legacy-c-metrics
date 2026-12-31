//! `lcm gate` の出力（ADR-036）。

use schemars::JsonSchema;
use serde::Serialize;

use crate::{EntityKind, Incompatibility, Scope, SourceRange};

/// 保存済みスナップショットを設定の規則で検査した結果。封筒の`result`。
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Gate {
    /// `--base`のときだけ。
    pub base_snapshot_id: Option<i64>,
    /// 除外の期限の判定に使った日付（UTC、`YYYY-MM-DD`）。
    pub evaluated_on: String,
    /// 互換でない点。`--base`と`--allow-incompatible`のときだけ空でなくなる。
    pub incompatibilities: Vec<Incompatibility>,
    /// 設定の`[[gate.rules]]`の順。
    pub rules: Vec<GateRule>,
    pub snapshot_id: i64,
    /// 違反（除外済み、`existing`を含む）。entityの安定順（パス、entityの種類、ID、metric、
    /// scope、ビルド構成）。
    pub violations: Vec<Violation>,
}

/// 規則一つの集計。
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct GateRule {
    pub metric_id: String,
    pub entity: EntityKind,
    /// 省略した規則はnull（全構成と、構成のない値）。
    pub profile: Option<String>,
    pub max: serde_json::Number,
    /// 検査した値（`available`）の数。
    pub checked: u64,
    /// 検査できなかった値（`not_available`・`unknown`）の数。違反にも合格にも数えない。
    pub unchecked: u64,
    /// `max`を超えた値の数（除外済みを含む）。
    pub violations: u64,
    /// 終了30に数える違反の数（除外済みと、`--base`のときの`existing`を除く）。
    pub failing: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Violation {
    pub metric_id: String,
    pub scope: Scope,
    pub entity: EntityKind,
    /// entityのあるファイルのルート相対パス。
    pub source: String,
    /// 関数名・マクロ名・レコードの名前（タグ、なければ`aliases`の最初の名前、ADR-082）。ファイルではnull。
    pub symbol: Option<String>,
    /// 名前がnullの関数（アームごとに頭部の名前が違う）のアームの名前。ほかはnull（Issue #71）。
    pub arm_names: Option<Vec<String>>,
    pub entity_id: String,
    pub build_profile_id: Option<String>,
    pub value: serde_json::Number,
    pub max: serde_json::Number,
    /// `--base`で対応した値が`available`のとき、baseの値。
    pub base_value: Option<serde_json::Number>,
    /// `--base`のときだけ。
    pub status: Option<ViolationStatus>,
    /// 適用した除外。なければnull。
    pub exception: Option<AppliedException>,
    /// 展開前の元ソースでのentityの範囲。ファイルではnull。
    pub source_range: Option<SourceRange>,
}

/// `--base`のときの違反の分類。`new`と`worsened`だけを失敗に数える。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ViolationStatus {
    /// baseに対応する値がないか、baseでは違反でない。
    New,
    /// baseでも違反で、値が増えた。
    Worsened,
    /// baseでも違反で、値が増えていない。
    Existing,
}

/// 適用した除外（`[[gate.exceptions]]`、`lcm layout`では`[[persistent.exceptions]]`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AppliedException {
    pub reason: String,
    /// この日（UTC）まで適用する。
    pub expires: String,
}
