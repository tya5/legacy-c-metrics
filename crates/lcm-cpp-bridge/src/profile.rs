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
    pub events: Vec<Event>,
    pub diagnostics: Vec<ProfileDiagnostic>,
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
