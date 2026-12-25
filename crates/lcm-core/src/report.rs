//! `lcm report` の出力（`docs/aggregation.md` §9、ADR-021）。

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::Serialize;

use crate::{Availability, Scope, UnavailableReason};

/// 保存済みスナップショットの集計結果。封筒の`result`。
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Report {
    /// 集計したスナップショットのID。
    pub snapshot_id: i64,
    pub group_by: GroupLevel,
    pub rows: Vec<ReportRow>,
}

/// 集計単位（ADR-021。`module`はG2）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GroupLevel {
    Function,
    File,
    Directory,
    Repository,
}

/// 1つのグループ・metric・scope・ビルド構成の集計値。
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ReportRow {
    pub group: Group,
    pub metric_id: String,
    /// 統計名 -> 値。値が確定できないとき（`availability`が`available`でないとき）は
    /// すべてnull。`entity_count`は集計した値の件数。
    pub stats: BTreeMap<String, Option<serde_json::Number>>,
    pub availability: Availability,
    pub unavailable_reason: Option<UnavailableReason>,
    pub evidence: Evidence,
    /// `--worst-profile`で、ビルド構成ごとの値を持つ指標に付く（統計ごとに1件）。
    pub worst_profile: Option<Vec<WorstProfile>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Group {
    pub entity: GroupLevel,
    /// ファイル・ディレクトリのルート相対パス（POSIX）。ルートのディレクトリは`.`。
    /// 関数ではその関数のあるファイル。repositoryではnull。
    pub path: Option<String>,
    /// 関数グループの関数（スナップショットの関数IDと名前）。
    pub function: Option<GroupFunction>,
    pub scope: Scope,
    /// E/D由来など構成ごとの値の行ではそのID。構成に依らない値ではnull。
    pub build_profile_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct GroupFunction {
    pub id: String,
    pub name: String,
}

/// 対象集合の内訳。対象集合は、`not_applicable`の値と、profileのデータベースに
/// エントリのないファイルの`missing_build_profile`を除いたもの（ADR-021）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Evidence {
    pub measured_count: u64,
    pub unknown_count: u64,
    pub not_available_count: u64,
    /// 対象集合から外した値の件数。
    pub excluded_count: u64,
}

/// 統計ごとに、構成をまたいで値が最大のビルド構成（ADR-021）。
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct WorstProfile {
    pub metric_id: String,
    pub stat: String,
    /// 構成のどれかでその統計がunavailableなら、nullで`availability`にその状態を示す。
    pub value: Option<serde_json::Number>,
    pub availability: Availability,
    pub unavailable_reason: Option<UnavailableReason>,
    pub build_profile_id: Option<String>,
}
