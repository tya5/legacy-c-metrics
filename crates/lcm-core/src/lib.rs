//! legacy-c-metrics のコア型。メトリクスカタログとスナップショット。

mod cache;
mod catalog;
mod compare;
mod findings;
mod gate;
mod impact;
mod layout;
mod report;
mod snapshot;
mod summary;
mod variables;

pub use cache::{CacheCommandResult, CacheReport, MissCounts, StageReport};
pub use catalog::{
    AggregationClass, AnalysisInput, Catalog, CatalogStatus, MetricInputs, MetricSpec, Phase,
    Scope, Unit, catalog,
};
pub use compare::{Compare, CompareRow, DeltaType, Incompatibility, IncompatibilityKind};
pub use findings::{FindingCount, FindingRow, FindingStatus, Findings, Unexamined};
pub use gate::{AppliedException, Gate, GateRule, Violation, ViolationStatus};
pub use impact::{
    Impact, ImpactCaller, ImpactChange, ImpactChanged, ImpactCounts, ImpactEntity,
    ImpactFunctionRef, ImpactHow, ImpactLimit, ImpactLimitReason, ImpactPosition, ImpactRelation,
    ImpactRow, ImpactSide, ImpactUncompiled, ImpactUnfollowed, ImpactUnfollowedKind,
};
pub use layout::{
    ArrayLevel, Layout, LayoutChange, LayoutDifference, LayoutSide, LayoutStatus, LayoutType,
    LayoutValue,
};
pub use report::{
    DependencyKind, Evidence, Group, GroupFunction, GroupLevel, GroupMacro, GroupRecord,
    GroupVariable, ModuleEdge, Report, ReportRow, WorstProfile,
};
pub use snapshot::{
    AccessKind, AccessRecord, AnalysisStatus, ArtifactSection, ArtifactSectionClass,
    ArtifactSnapshot, Availability, ByteOrder, CallRecord, CallTargetKind, ClangRecordLayout,
    CompiledFunction, ConfigSnapshot, Diagnostic, DiagnosticLocation, DiagnosticSeverity,
    EntityKind, EnumConstant, EnumProfile, EnumSnapshot, EvidenceInput, EvidenceKind, FileProfile,
    FileSnapshot, FindingRecord, FindingSeverity, FindingsAvailability, FunctionOrigin,
    FunctionSnapshot, FunctionTranslationUnits, IncludeRecord, IncludeTargetKind, IsrEvidence,
    IsrEvidenceKind, LayoutMember, MacroKind, MacroSnapshot, MemberType, MetricValue, OutsideText,
    ProfileSnapshot, RecordKind, RecordSnapshot, RegisterRule, RuleRef, RuleStandard,
    SOURCE_PATH_INVALID, Snapshot, SourceRange, Suppression, SymbolReferenceRecord,
    SymbolTargetKind, ToolInfo, TranslationUnitValues, TypeKind, UnavailableReason, UncompiledName,
    VariableDeclaration, VariablePosition, VariableProfile, VariableReferenceRecord,
    VariableSnapshot, VariableUsage, profiles_with_unusable_entries, unusable_entries,
};
pub use summary::{
    AnalyzeSummary, DiagnosticCount, IncompleteCount, IncompleteUnits, MissingHeaderCount,
    UnavailableCount, ValueCounts,
};
pub use variables::{
    IsrLimit, IsrLimitReason, RemovedVariable, VariableCount, VariableGroup, VariableGroupKind,
    VariableGroupMember, VariableKind, VariableReason, VariableRow, VariableStatus, Variables,
};
