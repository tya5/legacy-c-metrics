//! `lcm compare` の出力（`docs/diff-analysis.md` §6、ADR-033）。

use schemars::JsonSchema;
use serde::Serialize;

use crate::{Availability, EntityKind, Scope, SourceRange, UnavailableReason};

/// 二つのスナップショットの比較結果。封筒の`result`。
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Compare {
    pub base_snapshot_id: i64,
    pub head_snapshot_id: i64,
    /// 互換でない点。`--allow-incompatible`で実行したときだけ空でなくなる
    /// （なければ`base_snapshot_mismatch`で終了する）。
    pub incompatibilities: Vec<Incompatibility>,
    /// 値または可用性が変わったものと、追加・削除。entityの安定順（パス、entityの種類、ID、
    /// metric、scope、ビルド構成）。
    pub rows: Vec<CompareRow>,
}

/// 二つのスナップショットで違った版（FR-024）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Incompatibility {
    pub kind: IncompatibilityKind,
    /// `formula_version`のとき、その式のmetric。ほかではnull。
    pub metric_id: Option<String>,
    /// `rule_edition`のとき、その規則（`standard/rule_id`。`lcm findings`だけ）。ほかでは出さない
    /// （`lcm compare`・`lcm gate`の出力は変わらない）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    pub base: String,
    pub head: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IncompatibilityKind {
    SnapshotSchemaVersion,
    FormulaVersion,
    /// ADR-070: 両方のスナップショットにfindingのある規則の`edition`が違う。
    RuleEdition,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct CompareRow {
    pub metric_id: String,
    pub scope: Scope,
    /// 値のentityの種類（`file`、`function`、`macro`、`record`、`variable`、`artifact`）。
    pub entity: EntityKind,
    /// entityのあるファイルのルート相対パス。
    pub source: String,
    /// 関数名・マクロ名・変数名・レコードの名前（タグ、なければ`aliases`の最初の名前、ADR-082）。ファイルと名前のない
    /// レコードではnull。
    pub symbol: Option<String>,
    /// 関数ID、マクロID、レコードID、変数ID、ファイルのパス。
    pub entity_id: String,
    pub build_profile_id: Option<String>,
    /// 値が利用不可、またはその側にないときはnull。
    pub base_value: Option<serde_json::Number>,
    pub head_value: Option<serde_json::Number>,
    /// 両側が数値のときhead−base。それ以外はnull。
    pub delta: Option<serde_json::Number>,
    pub delta_type: DeltaType,
    /// その側に値がないとき（`added`の`base_*`、`removed`の`head_*`）はnull。
    pub base_availability: Option<Availability>,
    pub base_unavailable_reason: Option<UnavailableReason>,
    pub head_availability: Option<Availability>,
    pub head_unavailable_reason: Option<UnavailableReason>,
    pub base_formula_version: Option<String>,
    pub head_formula_version: Option<String>,
    /// headの範囲。`removed`ならbaseの範囲。変数では名前の位置（`start`と`end`が同じ）、ファイルではnull。
    pub source_range: Option<SourceRange>,
    /// `base_entity_id`がある行で、開始位置（関数は頭の開始位置、マクロ定義は名前の位置、recordはキーワードの位置）がbaseと
    /// headで違うとき`true`（それ以外は出さない）。本体を編集しただけの関数には付かない（ADR-033の補足）。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub moved: bool,
    /// IDが違うまま同じエンティティとして対応した行の、baseでのID（それ以外は出さない）。同じファイルで
    /// baseとheadにちょうど一つずつあるものを対応させる: 関数は、IDから本体の波括弧の位置を除いた部分、
    /// 次に署名。マクロ定義は名前。recordは種類（struct・union）と、nullでない名前（`symbol`）。`entity_id`と`source_range`はheadのもの。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_entity_id: Option<String>,
    /// `base_entity_id`があるとき、baseでの範囲（それ以外は出さない）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_source_range: Option<SourceRange>,
    /// 同じファイルに同じ名前（recordは同じ種類と名前）の`added`と`removed`の関数・recordがあるとき`true`（それ以外は出さない）。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ambiguous: bool,
    /// `ambiguous`のとき、相手側（addedなら removed、removedならadded）の候補の関数・record ID。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeltaType {
    Modified,
    Added,
    Removed,
    AvailabilityChanged,
}
