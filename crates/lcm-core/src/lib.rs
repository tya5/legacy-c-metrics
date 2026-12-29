//! legacy-c-metrics のコア型。メトリクスカタログとスナップショット。

mod cache;
mod catalog;
mod compare;
mod findings;
mod gate;
mod report;
mod snapshot;
mod summary;

pub use cache::{CacheCommandResult, CacheReport, MissCounts, StageReport};
pub use catalog::{
    AggregationClass, AnalysisInput, Catalog, CatalogStatus, MetricInputs, MetricSpec, Phase,
    Scope, Unit, catalog,
};
pub use compare::{Compare, CompareRow, DeltaType, Incompatibility, IncompatibilityKind};
pub use findings::{FindingCount, FindingRow, FindingStatus, Findings, Unexamined};
pub use gate::{AppliedException, Gate, GateRule, Violation, ViolationStatus};
pub use report::{
    DependencyKind, Evidence, Group, GroupFunction, GroupLevel, GroupMacro, GroupRecord,
    ModuleEdge, Report, ReportRow, WorstProfile,
};
pub use snapshot::{
    AccessKind, AccessRecord, AnalysisStatus, ArtifactSection, ArtifactSectionClass,
    ArtifactSnapshot, Availability, CallRecord, CallTargetKind, ClangRecordLayout, ConfigSnapshot,
    Diagnostic, DiagnosticLocation, DiagnosticSeverity, EntityKind, EvidenceInput, EvidenceKind,
    FileProfile, FileSnapshot, FindingRecord, FindingSeverity, FindingsAvailability,
    FunctionOrigin, FunctionSnapshot, FunctionTranslationUnits, IncludeRecord, IncludeTargetKind,
    IsrEvidence, IsrEvidenceKind, LayoutMember, MacroKind, MacroSnapshot, MetricValue,
    ProfileSnapshot, RecordKind, RecordSnapshot, RegisterRule, RuleRef, RuleStandard, Snapshot,
    SourceRange, Suppression, SymbolKind, SymbolReferenceRecord, SymbolTargetKind, SymbolUsage,
    ToolInfo, TranslationUnitValues, UnavailableReason,
};
pub use summary::{AnalyzeSummary, DiagnosticCount, UnavailableCount, ValueCounts};
