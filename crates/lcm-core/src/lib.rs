//! legacy-c-metrics のコア型。メトリクスカタログとスナップショット。

mod catalog;
mod compare;
mod gate;
mod report;
mod snapshot;

pub use catalog::{
    AggregationClass, Catalog, CatalogStatus, MetricSpec, Phase, Scope, Unit, catalog,
};
pub use compare::{
    CacheStatus, Compare, CompareRow, DeltaType, Incompatibility, IncompatibilityKind,
};
pub use gate::{AppliedException, Gate, GateRule, Violation, ViolationStatus};
pub use report::{
    Evidence, Group, GroupFunction, GroupLevel, GroupMacro, Report, ReportRow, WorstProfile,
};
pub use snapshot::{
    AnalysisStatus, Availability, CallRecord, CallTargetKind, ConfigSnapshot, Diagnostic,
    DiagnosticLocation, DiagnosticSeverity, EntityKind, FileProfile, FileSnapshot, FunctionOrigin,
    FunctionSnapshot, IncludeRecord, IncludeTargetKind, MacroKind, MacroSnapshot, MetricValue,
    ProfileSnapshot, Snapshot, SourceRange, SymbolKind, SymbolReferenceRecord, SymbolTargetKind,
    SymbolUsage, ToolInfo, UnavailableReason,
};
