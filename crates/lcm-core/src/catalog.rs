use std::sync::OnceLock;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::EntityKind;

const CATALOG_JSON: &str = include_str!("../data/catalog.json");

/// 計測スコープ（`docs/metric-catalog.md` §1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Scope {
    S,
    P,
    M,
    E,
    D,
    I,
    C,
    Emb,
    Ext,
}

/// 値の単位。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Lines,
    Count,
    Points,
    Ratio,
    Depth,
    Score,
    #[serde(rename = "index_0_100")]
    Index0To100,
    Bytes,
    Boolean,
}

/// 実装フェーズ（`docs/metric-catalog.md` §2）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum Phase {
    P1,
    P2,
    P3,
    P4,
}

/// 集約分類（`docs/metric-catalog.md` §11）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AggregationClass {
    UniqueSourceAdditive,
    FunctionDistribution,
    TypeDistribution,
    // ADR-085: 対象の変数の定義の値からsum/min/max/mean。
    VariableDistribution,
    // ADR-031: 対象のマクロ定義の値からsum/min/max/mean。
    MacroDistribution,
    DefinedMaxMean,
    ProfileStatistic,
    Ratio,
    GraphDerived,
    DistinctSet,
    Extrema,
    BooleanEvidence,
    ArtifactSize,
    // ADR-079: グループの値が定まらない。`lcm report`は集計しない。
    NoGroupAggregate,
}

/// 実装状態（FR-011）。スナップショットへは `Implemented` だけを出力する。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CatalogStatus {
    Implemented,
    Planned,
}

/// lcmへ渡す入力（ADR-087）。宣言の順が配列の順。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisInput {
    /// `--compile-commands`・`[[profiles]]`の`compile_commands`。
    CompileCommands,
    /// `--stack-usage`・`stack_usage`（コンパイラの`.su`）。
    StackUsage,
    /// `--coverage`・`coverage`（LCOV）。
    Coverage,
    /// `--artifact`・`artifacts`（リンク後のELF）。
    Artifacts,
    /// `[[modules]]`。
    Modules,
    /// `[embedded]`の`isr_names`。
    IsrNames,
    /// `[embedded]`の`heap_apis`。
    HeapApis,
    /// `[embedded]`の`blocking_apis`。
    BlockingApis,
    /// `[embedded]`の`register_types`。
    RegisterTypes,
    /// `[embedded]`の`register_variables`。
    RegisterVariables,
}

/// 指標の値に要る入力と、値を変えるか増やす入力（ADR-087）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MetricInputs {
    /// ないと、その指標の値がどのentityでも利用できない入力。
    pub required: Vec<AnalysisInput>,
    /// なくても値は出るが、あると値が変わるか増える入力。
    pub optional: Vec<AnalysisInput>,
}

/// カタログの1メトリクス。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MetricSpec {
    pub id: String,
    pub name: String,
    pub scopes: Vec<Scope>,
    pub unit: Unit,
    pub phase: Phase,
    pub definition: String,
    pub formula_version: String,
    pub aggregation_class: AggregationClass,
    pub catalog_status: CatalogStatus,
    /// 値を持つentityの種類。`file`、`function`、`macro`の順。実装済みの指標だけが持つ
    /// （予定の指標のentityは未決）。スナップショットのこの指標の値の`entity_kind`は、
    /// これに含まれるものだけである。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity_kinds: Option<Vec<EntityKind>>,
    /// その指標の値を出すためにlcmへ渡す入力（ADR-087）。実装済みの指標だけが持つ。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inputs: Option<MetricInputs>,
}

impl MetricSpec {
    /// Whether the values of this metric in `scope` are of a build profile (their
    /// rows have a `build_profile_id`) (ADR-113). `E`, `D`, `I`, `EMB` and `EXT`
    /// are of a build configuration by what they measure; `M` is when the metric
    /// needs the compile commands; `S`, `P` and `C` are of the source.
    pub fn scope_has_profile_values(&self, scope: Scope) -> bool {
        match scope {
            Scope::S | Scope::P | Scope::C => false,
            Scope::E | Scope::D | Scope::I | Scope::Emb | Scope::Ext => true,
            Scope::M => self
                .inputs
                .as_ref()
                .is_some_and(|inputs| inputs.required.contains(&AnalysisInput::CompileCommands)),
        }
    }

    /// スナップショットがこの指標の値を持つか。実装済みで`entity_kinds`が空でない指標。
    /// 空の指標（`CIRCULAR_DEPENDENCY_COUNT`、ADR-057）の値は`lcm report`が保存済みの表から
    /// モジュールのグループに付けて出し、スナップショットには入らない。
    pub fn has_snapshot_values(&self) -> bool {
        self.catalog_status == CatalogStatus::Implemented
            && self
                .entity_kinds
                .as_ref()
                .is_some_and(|kinds| !kinds.is_empty())
    }
}

/// `lcm catalog` の出力、およびデータファイルと同形のカタログ全体。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    pub catalog_version: u32,
    pub metrics: Vec<MetricSpec>,
}

/// 組み込みカタログ。初回参照時に一度だけ解析する。
///
/// 埋め込みデータの不正はテストで検出する不変条件違反であり、実行時の代替経路は持たない。
pub fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        serde_json::from_str(CATALOG_JSON).expect("embedded catalog.json must be valid")
    })
}
