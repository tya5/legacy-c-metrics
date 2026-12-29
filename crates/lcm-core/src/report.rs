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

/// 集計単位（ADR-021、ADR-031、ADR-040）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GroupLevel {
    Function,
    File,
    Directory,
    Repository,
    // ADR-031: 行は定義一つ。
    Macro,
    // ADR-054: 行は定義一つ。
    Record,
    // ADR-085: 行は定義一つ。
    Variable,
    /// ADR-040: `lcm.toml`の`[[modules]]`で分けたファイルの集まり。
    Module,
    /// ADR-058: 構成ごとの翻訳単位一つ（`path`は主ファイル）。その翻訳単位がコンパイルした
    /// 関数の、その翻訳単位から見た値。
    TranslationUnit,
}

/// 1つのグループ・metric・scope・ビルド構成の集計値。
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ReportRow {
    pub group: Group,
    pub metric_id: String,
    /// 統計名 -> 値。比率の指標（ADR-040）は`ratio`だけ（`entity_count`のほか）。値が確定できないとき（`availability`が`available`でないとき）は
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
    /// 関数ではその関数のあるファイル、翻訳単位では主ファイル。repositoryではnull。
    pub path: Option<String>,
    /// モジュールグループのモジュールID（`[[modules]]`の`id`、ADR-040）。ほかのグループでは出さない。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub module: Option<String>,
    /// 関数グループの関数（スナップショットの関数IDと名前）。
    pub function: Option<GroupFunction>,
    /// マクログループの定義（スナップショットのマクロIDと名前）。ほかのグループでは出さない。
    #[serde(rename = "macro", skip_serializing_if = "Option::is_none")]
    pub macro_definition: Option<GroupMacro>,
    /// レコードグループの定義（スナップショットのレコードID、タグ、別名）。ほかのグループでは出さない。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub record: Option<GroupRecord>,
    /// 変数グループの定義（スナップショットの変数IDと名前）。ほかのグループでは出さない。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variable: Option<GroupVariable>,
    pub scope: Scope,
    /// E/D由来など構成ごとの値の行ではそのID。構成に依らない値ではnull。
    pub build_profile_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct GroupFunction {
    pub id: String,
    /// null: the function's heads name it differently (ADR-025 R3).
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct GroupMacro {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct GroupVariable {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct GroupRecord {
    pub id: String,
    /// null: 匿名のrecord。
    pub name: Option<String>,
    /// スナップショットの`aliases`（ADR-082）。null: 展開前に決められない。
    pub aliases: Option<Vec<String>>,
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
    /// 比率の指標（ADR-040）で、対象集合の分子の和。ほかの指標では出さない。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub numerator_sum: Option<i64>,
    /// 比率の指標で、対象集合の分母の和。ほかの指標では出さない。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub denominator_sum: Option<i64>,
    /// モジュールの循環の指標（ADR-057）で、値が確定した行に付く。同じ強連結成分のモジュールのID
    /// （このモジュールを含む）を昇順に並べたもの。循環がなければ空。ほかの指標では出さない。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cycle_modules: Option<Vec<String>>,
    /// モジュールの循環の指標で、値が確定した行に付く。このモジュールから出る辺を行き先のモジュールID
    /// の昇順に並べたもの。ほかの指標では出さない。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edges: Option<Vec<ModuleEdge>>,
}

/// ADR-057: モジュールから別のモジュールへの辺。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ModuleEdge {
    /// 行き先のモジュールID。
    pub module: String,
    /// 辺を引いた依存の種類。この順に並べ、重複しない。
    pub kinds: Vec<DependencyKind>,
}

/// ADR-057: モジュールの辺を引く依存の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DependencyKind {
    /// ファイルの`#include`（ADR-035）。
    Include,
    /// 関数の呼び出し（ADR-046）。
    Call,
    /// 関数を直接呼び出し以外で使う参照（ADR-055）。
    Address,
    /// 変数の参照（ADR-055）。
    Data,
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
