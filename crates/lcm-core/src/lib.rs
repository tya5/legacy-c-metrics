//! legacy-c-metrics のコア型。メトリクスカタログとスナップショット。

mod catalog;
mod report;
mod snapshot;

pub use catalog::{
    AggregationClass, Catalog, CatalogStatus, MetricSpec, Phase, Scope, Unit, catalog,
};
pub use report::{
    Evidence, Group, GroupFunction, GroupLevel, GroupMacro, Report, ReportRow, WorstProfile,
};
pub use snapshot::{
    AnalysisStatus, Availability, ConfigSnapshot, Diagnostic, DiagnosticLocation,
    DiagnosticSeverity, EntityKind, FileProfile, FileSnapshot, FunctionOrigin, FunctionSnapshot,
    MacroKind, MacroSnapshot, MetricValue, ProfileSnapshot, Snapshot, SourceRange, ToolInfo,
    UnavailableReason,
};
