//! Internal preprocessor evidence; not a public snapshot or a metric.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BuildProfile {
    pub language: Language,
    pub target: String,
    /// `/project` or a virtual subdirectory. Entries and roots below are relative to it.
    pub directory: String,
    pub include_roots: Vec<String>,
    pub macros: Vec<MacroOperation>,
    pub files: Vec<VirtualFile>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    Gnu17,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum MacroOperation {
    Define { name: String, definition: String },
    Undef { name: String },
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VirtualFile {
    pub path: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProfileTrace {
    pub target: String,
    pub status: ProfileStatus,
    /// PP-only outcome, independently of parsing/sema and origin completeness.
    pub pp_status: ProfileStatus,
    pub events: Vec<Event>,
    pub diagnostics: Vec<ProfileDiagnostic>,
    pub ast: AstEvidence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProfileStatus {
    Complete,
    Partial,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Event {
    Include {
        name: String,
        location: Location,
        resolved_path: Option<String>,
    },
    Condition {
        directive: ConditionalDirective,
        location: Location,
        evaluation: Evaluation,
    },
    MacroDefinition {
        name: String,
        location: Location,
    },
    MacroExpansion {
        name: String,
        definition: Location,
        invocation: Option<WrittenRange>,
        /// Immediate caller ranges, innermost first, as reported by SourceManager.
        callers: Vec<Option<WrittenRange>>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConditionalDirective {
    If,
    Ifdef,
    Ifndef,
    Elif,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Evaluation {
    True,
    False,
    NotEvaluated,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Location {
    File { path: String, position: [u32; 2] },
    Builtin,
    CommandLine,
    Unresolved,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WrittenRange {
    pub start: Location,
    pub end: Location,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProfileDiagnostic {
    pub code: ProfileDiagnosticCode,
    pub message: String,
    pub location: Location,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProfileDiagnosticCode {
    MissingHeader,
    PreprocessorError,
}

/// Expanded evidence only; this is not a public metric or a source-function ID.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AstEvidence {
    pub status: ProfileStatus,
    pub functions: Vec<AstFunction>,
    pub diagnostics: Vec<AstDiagnostic>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AstFunction {
    pub name: String,
    pub name_location: Location,
    pub points: Vec<AstPoint>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AstPoint {
    pub kind: PointKind,
    pub origin: Origin,
    pub activation: Activation,
    pub spelling: Location,
    pub expansion: Location,
    /// Outward expansion ancestry; argument frames are not replacement origin.
    pub frames: Vec<ExpansionFrame>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PointKind {
    Base,
    If,
    For,
    While,
    Do,
    Case,
    Default,
    Conditional,
    LogicalAnd,
    LogicalOr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    SourceFile,
    MacroReplacement,
    BuiltinOrGenerated,
    Unresolved,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Activation {
    Unconditional,
    SelectedConditionalArm,
    ConditionUnknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExpansionFrame {
    pub kind: ExpansionFrameKind,
    pub spelling: Location,
    pub caller_spelling: Location,
    pub expansion: Location,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExpansionFrameKind {
    Argument,
    Replacement,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AstDiagnostic {
    pub code: AstDiagnosticCode,
    pub message: String,
    pub location: Location,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AstDiagnosticCode {
    AstError,
    UnresolvedOrigin,
}

#[cfg(test)]
mod observed_effective_counts;
