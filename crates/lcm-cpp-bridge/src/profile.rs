//! Build-profile analysis of one translation unit (ADR-016).

use std::path::PathBuf;

use lcm_core::{ByteOrder, EnumConstant, SourceRange, TypeKind, VariableUsage};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// One `compile_commands.json` entry of one build profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileRequest {
    /// The translation unit's main file (absolute).
    pub path: PathBuf,
    /// The entry's compile directory (absolute); relative paths in
    /// `arguments` resolve against it.
    pub directory: PathBuf,
    /// The full compile command, `argv[0]` included. It is never executed.
    pub arguments: Vec<String>,
    /// `--system-include` directories (absolute), searched after the
    /// command's own include directories.
    pub system_include: Vec<PathBuf>,
    /// The analysis root (absolute): the files the unit reads below it, other
    /// than its main file, are its headers (ADR-024).
    pub root: PathBuf,
    /// ADR-071: `[embedded] register_types` patterns, sorted and distinct.
    pub register_types: Vec<String>,
    /// ADR-071: `[embedded] register_variables` patterns, sorted and distinct.
    pub register_variables: Vec<String>,
}

/// Engine result for a profile request: S/P exactly as for source-only
/// analysis, plus this profile's E.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileAnalysis {
    pub source: crate::SourceOnlyResult,
    pub profile: ProfileResult,
}

impl ProfileResult {
    /// ADR-089: whether an error of lcm's own withheld E.
    pub fn internal_error(&self) -> bool {
        self.diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == ProfileDiagnosticCode::InternalError)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProfileResult {
    /// `partial` when any error diagnostic withheld E for this translation unit.
    pub status: ProfileStatus,
    /// ADR-093: every file the unit reads is among those it recorded; `false`
    /// only with an error.
    pub reads_complete: bool,
    pub diagnostics: Vec<ProfileDiagnostic>,
    /// Every file Clang read, sorted by path (input of `dependency_hash`).
    pub dependencies: Vec<ProfileDependency>,
    /// The files read below the root other than the main file, sorted by
    /// path (ADR-024).
    pub headers: Vec<HeaderEffects>,
    /// One entry per source function of the result, in the same order.
    pub functions: Vec<SourceEffect>,
    /// E functions with no source function counterpart.
    pub effective_only: Vec<EffectiveOnlyFunction>,
    /// M_UNRESOLVED_EXPANSION_COUNT: macro expansions in the main file whose
    /// expansion range Clang cannot map back to a file location. `None` when
    /// an error withheld E.
    pub unresolved_expansion_count: Option<i64>,
    /// ADR-027: the conditional arms of the file (in source order) the unit
    /// selected in some inclusion; `None` when an error withheld E.
    pub selected_arms: Option<Vec<u32>>,
    /// ADR-102: the runs `[begin, end)` of the file's `written_identifiers`
    /// (a header's: those of its own S/P) this unit never gave the parser, in
    /// order; `None` when an error withheld E.
    pub unseen_identifiers: Option<Vec<[u32; 2]>>,
    /// ADR-027: the identifiers written in the file's `#if`/`#elif`
    /// expressions that Clang evaluated as 0 (the `-Wundef` set); `None` when
    /// an error withheld E.
    pub undefined_macros: Option<Vec<String>>,
    /// ADR-026: the main file's macro definitions (the result's `macros`) as
    /// this unit used them; `None` when an error withheld E.
    pub macros: Option<MacroUses>,
    /// ADR-035: the `#include`/`#include_next` directives of the main file
    /// the unit processed; `None` when an error withheld E.
    pub includes: Option<Vec<Include>>,
    /// ADR-051, ADR-085: the file-scope variable definitions written in the
    /// file, sorted by position, then name; each name once. `None` when an
    /// error withheld E.
    pub variable_definitions: Option<Vec<VariableDefinition>>,
    /// ADR-105: the variables with external linkage that a declaration written
    /// in the file declares without defining them, sorted and distinct; `None`
    /// when an error withheld E.
    pub variable_declarations: Option<Vec<VariableDeclaration>>,
    /// ADR-055: the file's references to functions, sorted and distinct;
    /// `None` when an error withheld E.
    pub symbol_references: Option<Vec<SymbolReference>>,
    /// ADR-085: how the initializers of the file-scope variables written in
    /// the file use file-scope variables, sorted and distinct; `None` when an
    /// error withheld E.
    pub initializer_references: Option<Vec<VariableReference>>,
    /// ADR-059: the struct/union definitions Clang read whose keyword is
    /// spelled in the file, sorted and distinct; `None` when an error withheld
    /// E.
    pub records: Option<Vec<RecordEffect>>,
    /// ADR-107: the `enum` definitions Clang read whose keyword is written in
    /// the file, sorted by position and distinct; `None` when an error withheld
    /// E.
    pub enums: Option<Vec<EnumEffect>>,
    /// ADR-064: the integer declarations written in the file; `None` when an
    /// error withheld E.
    pub type_declarations: Option<TypeDeclarations>,
    /// ADR-069: the Clang warnings of the rules' set reported in the file,
    /// sorted and distinct; `None` when an error withheld E.
    pub findings: Option<Vec<RuleFinding>>,
    /// ADR-056: what the result depends on besides the compile command.
    pub read_record: ReadRecord,
}

/// ADR-056: every file-system question the engine asked for the
/// translation unit (the driver's included, the embedded builtin headers
/// not), and the other inputs its result can depend on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadRecord {
    /// The questions and their answers, sorted and distinct. A path below the
    /// root is relative to it, any other absolute; native separators.
    pub probes: Vec<Probe>,
    /// Every variable of Clang's driver that can change preprocessing (set or
    /// not), sorted by name.
    pub environment: Vec<EnvironmentValue>,
    /// Why the result can depend on inputs no answer covers, sorted; empty
    /// when the result can be cached.
    pub uncacheable: Vec<Uncacheable>,
}

/// ADR-056: one path the engine asked about and the answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Probe {
    pub path: String,
    pub answer: ProbeAnswer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProbeAnswer {
    /// A file; `sha256:<hex>` of its bytes (of the main file: the bytes the
    /// engine parsed).
    File {
        sha256: String,
    },
    /// No such path.
    Missing,
    Directory,
    /// Asked for its real path: the resolved path, relative to the root
    /// below it, otherwise absolute.
    RealPath {
        path: String,
    },
    /// Asked to list the directory: `sha256:<hex>` of its entries' names,
    /// sorted bytewise, each followed by a NUL byte.
    Listing {
        sha256: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentValue {
    pub name: String,
    /// `None`: the variable is not set.
    pub value: Option<String>,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Uncacheable {
    /// `__DATE__` was expanded.
    Date,
    /// `__TIME__` was expanded.
    Time,
    /// `__TIMESTAMP__` was expanded (the modification time of the file it is
    /// written in).
    Timestamp,
}

/// ADR-024: the E of the functions written in one header the unit read, as
/// for the main file. Positions are in the header.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HeaderEffects {
    /// Absolute real path (symlinks resolved), native separators.
    pub path: String,
    /// `sha256:<hex>` of the bytes Clang read.
    pub sha256: String,
    /// One entry per source function of the header's S index (computed from
    /// these bytes), in the same order.
    pub functions: Vec<SourceEffect>,
    pub effective_only: Vec<EffectiveOnlyFunction>,
    /// M_UNRESOLVED_EXPANSION_COUNT of the expansions while the header was
    /// lexed; `None` when an error withheld E.
    pub unresolved_expansion_count: Option<i64>,
    /// ADR-027: the conditional arms of the file (in source order) the unit
    /// selected in some inclusion; `None` when an error withheld E.
    pub selected_arms: Option<Vec<u32>>,
    /// ADR-102: the runs `[begin, end)` of the file's `written_identifiers`
    /// (a header's: those of its own S/P) this unit never gave the parser, in
    /// order; `None` when an error withheld E.
    pub unseen_identifiers: Option<Vec<[u32; 2]>>,
    /// ADR-027: the identifiers written in the file's `#if`/`#elif`
    /// expressions that Clang evaluated as 0 (the `-Wundef` set); `None` when
    /// an error withheld E.
    pub undefined_macros: Option<Vec<String>>,
    /// ADR-026: the header's macro definitions (its S index's, in order) as
    /// this unit used them; `None` when an error withheld E.
    pub macros: Option<MacroUses>,
    /// ADR-035: the `#include`/`#include_next` directives of the header the
    /// unit processed; `None` when an error withheld E.
    pub includes: Option<Vec<Include>>,
    /// ADR-051, ADR-085: the file-scope variable definitions written in the
    /// file, sorted by position, then name; each name once. `None` when an
    /// error withheld E.
    pub variable_definitions: Option<Vec<VariableDefinition>>,
    /// ADR-105: the variables with external linkage that a declaration written
    /// in the file declares without defining them, sorted and distinct; `None`
    /// when an error withheld E.
    pub variable_declarations: Option<Vec<VariableDeclaration>>,
    /// ADR-055: the file's references to functions, sorted and distinct;
    /// `None` when an error withheld E.
    pub symbol_references: Option<Vec<SymbolReference>>,
    /// ADR-085: how the initializers of the file-scope variables written in
    /// the file use file-scope variables, sorted and distinct; `None` when an
    /// error withheld E.
    pub initializer_references: Option<Vec<VariableReference>>,
    /// ADR-059: the struct/union definitions Clang read whose keyword is
    /// spelled in the file, sorted and distinct; `None` when an error withheld
    /// E.
    pub records: Option<Vec<RecordEffect>>,
    /// ADR-107: the `enum` definitions Clang read whose keyword is written in
    /// the file, sorted by position and distinct; `None` when an error withheld
    /// E.
    pub enums: Option<Vec<EnumEffect>>,
    /// ADR-064: the integer declarations written in the file; `None` when an
    /// error withheld E.
    pub type_declarations: Option<TypeDeclarations>,
    /// ADR-069: the Clang warnings of the rules' set reported in the file,
    /// sorted and distinct; `None` when an error withheld E.
    pub findings: Option<Vec<RuleFinding>>,
}

/// ADR-069: one Clang warning of the rules' set, in the analysed file that
/// holds its expansion location.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RuleFinding {
    /// The function of this file whose definition contains it; `None` outside
    /// a function.
    pub function: Option<CalleeRecord>,
    /// The outermost macro written in the file that produced it.
    #[serde(rename = "macro")]
    pub macro_name: Option<String>,
    pub message: String,
    /// The warning option, as `-Wformat-security`.
    pub option: String,
    /// `[line, column]` of the expansion location.
    pub position: [u32; 2],
}

/// ADR-059: the E shape of a struct/union definition: where its keyword is
/// spelled (`[line, column]`) and the values of its members.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RecordEffect {
    pub array_dimension_max: i64,
    /// ADR-064: the bit-field `FieldDecl`s, unnamed ones included.
    pub bit_field_count: i64,
    pub layout: RecordLayout,
    pub member_count: i64,
    pub nesting_depth: i64,
    pub pointer_indirection_max: i64,
    pub position: [u32; 2],
    /// ADR-062: its members whose types reach a definition through arrays
    /// and pointers, sorted. A member without a visible definition, or with
    /// one outside the analysed files, is left out.
    pub targets: Vec<MemberTarget>,
}

/// ADR-080: a definition's layout as Clang computes it for the profile's
/// target; `members` are its `FieldDecl`s in declaration order.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RecordLayout {
    pub alignment_bytes: i64,
    pub byte_order: ByteOrder,
    pub members: Vec<MemberLayout>,
    pub size_bytes: i64,
    /// ADR-112: the declarators that only name the definition in the `typedef`
    /// declaration whose specifiers define it, in reading order, once each.
    pub typedef_names: Vec<String>,
}

/// [`lcm_core::LayoutMember`] as the engine gives it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemberLayout {
    pub bit_field: bool,
    pub name: Option<String>,
    pub offset_bits: i64,
    pub size_bits: i64,
    #[serde(rename = "type")]
    pub member_type: MemberTypeEffect,
}

/// [`lcm_core::MemberType`] as the engine gives it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemberTypeEffect {
    pub dimensions: Vec<Option<i64>>,
    pub element_bits: i64,
    pub kind: TypeKind,
    pub spelling: String,
    /// The definition of an enum, a struct or a union that is an entity, as in
    /// [`MemberTarget`].
    pub target: Option<[u32; 3]>,
}

/// ADR-107: an `enum` definition: where its keyword is written
/// (`[line, column]`), and what Clang makes of it for the profile's target.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnumEffect {
    /// In declaration order.
    pub constants: Vec<EnumConstant>,
    /// Its tag, else the first typedef name of its declaration.
    pub name: Option<String>,
    pub position: [u32; 2],
    pub signed: bool,
    pub size_bits: i64,
}

/// ADR-062: a member and the definition its type reaches, each as (the
/// analysed file of this unit, 0: the main file, `i + 1`: `headers[i]`;
/// line; column). The member is where its name is spelled (an anonymous
/// member: its nested record's keyword; a name from a macro of a file that is
/// not analysed: where the macro is expanded); the definition is its keyword.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(deny_unknown_fields)]
pub struct MemberTarget {
    pub member: [u32; 3],
    pub target: [u32; 3],
}

/// ADR-064: the declarations of an integer type written in a file (variables,
/// parameters of function declarations, members; an array by its element type,
/// no `_Bool`, enum or pointer), and how many of them have a fixed-width name
/// (`int8_t` to `uint64_t`) in the typedef chain of the written type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TypeDeclarations {
    pub fixed_width: i64,
    pub integers: i64,
}

/// ADR-055: one distinct reference of the code written in a file (its
/// functions' bodies, its file-scope initializers) to a function.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SymbolReference {
    /// The analysed file of this unit (0: the main file, `i + 1`:
    /// `headers[i]`) that holds the function's definition; `None`: the profile
    /// decides by name.
    pub definition: Option<u32>,
    pub external_linkage: bool,
    /// The function's Clang name.
    pub name: String,
    #[serde(rename = "use")]
    pub usage: SymbolUse,
}

/// ADR-055: how a reference uses its function: the callee of a direct call, or
/// a value.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum SymbolUse {
    Call,
    Address,
}

/// ADR-085: one distinct way some code uses a file-scope variable.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VariableReference {
    /// As for [`SymbolReference::definition`], a tentative definition included.
    pub definition: Option<u32>,
    pub external_linkage: bool,
    pub name: String,
    pub positions: Vec<VariablePosition>,
    pub usage: VariableUsage,
}

/// ADR-109: where a name of a variable is to be read.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VariablePosition {
    /// `[file, line]` of the name (or of `macro`), then of the `#include`
    /// directives that lead there, as far as the file of the code or the unit's
    /// own file (`0`), which is the last; one in a file that is not analyzed is
    /// left out. `file` is numbered as [`SymbolReference::definition`].
    pub at: Vec<[u32; 2]>,
    /// The macro written at the first place whose expansion gives the name;
    /// null where the name itself or an `#include` directive is written.
    #[serde(rename = "macro")]
    pub macro_name: Option<String>,
}

/// ADR-105: one variable a file declares.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VariableDeclaration {
    /// As for [`VariableReference::definition`].
    pub definition: Option<u32>,
    pub name: String,
}

/// ADR-051, ADR-085: a file-scope variable definition: its name, the
/// `[line, column]` where the name is written, whether its type (an array's
/// element type) is `const` and `volatile`, and whether an attribute `used`,
/// `retain` or `weak` keeps it for users that do not name it. ADR-095: the
/// outermost macro whose expansion the name comes from (an argument or made
/// with `##` too); null for a name no macro makes. ADR-119: the fingerprints of
/// the defining declaration's tokens after preprocessing, one per distinct
/// reading, sorted.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VariableDefinition {
    pub compiled: Vec<String>,
    #[serde(rename = "const")]
    pub is_const: bool,
    pub internal_linkage: bool,
    pub kept: bool,
    #[serde(rename = "macro")]
    pub macro_name: Option<String>,
    pub name: String,
    pub position: [u32; 2],
    #[serde(rename = "volatile")]
    pub is_volatile: bool,
}

/// ADR-035: one processed `#include`/`#include_next` directive: the
/// `[line, column]` of its `#` and the file Clang resolved. Sorted by
/// position, then target; distinct.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Include {
    pub position: [u32; 2],
    pub target: IncludeTarget,
}

/// ADR-035: the file a directive resolved to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum IncludeTarget {
    /// A file below the root the unit read: 0 for the main file, `i + 1` for
    /// `headers[i]`.
    File(u32),
    /// A file outside the root, as the name written in the directive with
    /// its delimiters (`<stdio.h>`, `"port.h"`).
    External(String),
}

/// ADR-026: one file's macro definitions in one translation unit. A
/// definition is its index in the file's `macros`. A reference is
/// `[definition, file, byte offset]`, where the invocation's name token is
/// written; `file` is 0 for the main file and `i + 1` for `headers[i]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MacroUses {
    /// The definitions in an arm the unit skipped in every inclusion.
    pub skipped: Vec<u32>,
    /// The distinct invocations Clang expanded with each definition, `#if`
    /// expressions included.
    pub references: Vec<[u32; 3]>,
    /// Those whose expansion range does not map back to one file.
    pub unresolved_expansions: Vec<[u32; 3]>,
    /// ADR-029: the expansions at source call positions (written outside
    /// every replacement list and every `#if`/`#elif` expression), as
    /// `(definition, file, byte offset, produced, written, depth,
    /// side_effect)`: the final tokens the call produced, the tokens written
    /// for it, its nesting depth, and whether an argument for a parameter
    /// the definition expands twice or more is written with an assignment,
    /// `++`, `--` or a call (ADR-032). Distinct; a position appears more than
    /// once only when its expansions differ.
    pub expansions: Vec<(u32, u32, u32, u64, u32, u32, bool)>,
    /// ADR-032: the definitions that replaced a different active definition
    /// of their name (the `-Wmacro-redefined` cases), ascending.
    pub redefined: Vec<u32>,
    /// ADR-032: the definitions found by `defined`, `#ifdef`, `#ifndef`,
    /// `#elifdef` or `#elifndef`, and those of the file's include guard,
    /// ascending.
    pub tested: Vec<u32>,
}

/// ADR-026: a function's points attributed to one macro definition, which is
/// the `definition`th of the file `file` (as in [`MacroUses`]).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(deny_unknown_fields)]
pub struct MacroPoints {
    pub file: u32,
    pub definition: u32,
    /// `macro_replacement` points spelled in its replacement list.
    pub resolved: i64,
    /// `unresolved` points whose innermost expansion is one of its expansions.
    pub unresolved: i64,
    /// ADR-030: statements whose first token is spelled in its replacement list.
    pub statements: i64,
    /// ADR-030: operator expressions whose operator token is spelled in its
    /// replacement list.
    pub expressions: i64,
    /// ADR-043: return, break, continue and goto statements whose keyword is
    /// spelled in its replacement list.
    pub continuations: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProfileStatus {
    Complete,
    Partial,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProfileDiagnostic {
    pub code: ProfileDiagnosticCode,
    pub severity: Severity,
    pub message: String,
    /// Absolute path of the file the diagnostic points into, if any.
    pub path: Option<String>,
    /// One-based physical line, present with `path`.
    pub line: Option<u32>,
    /// One-based byte column, present with `path`.
    pub column: Option<u32>,
}

/// Errors withhold E for the whole translation unit (`missing_header`,
/// `unsupported_compiler_flag`, `frontend_error`); `unresolved_origin` is a
/// warning for a point counted in `E_UNRESOLVED` (ADR-002);
/// `inclusion_dependent` a warning for a function the unit reads several times
/// with different values (ADR-083); `internal_error` an error of lcm's own in
/// the unit, which withholds E as the other errors do (ADR-089);
/// `ignored_attribute` a warning for each attribute that made an interrupt
/// judgement unknown (ADR-092).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProfileDiagnosticCode {
    MissingHeader,
    UnsupportedCompilerFlag,
    FrontendError,
    UnresolvedOrigin,
    InclusionDependent,
    InternalError,
    IgnoredAttribute,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProfileDependency {
    /// Absolute, lexically normalized path with native separators.
    pub path: String,
    /// `sha256:<hex>` of the bytes Clang read.
    pub sha256: String,
}

/// E of one source function in this profile, from every time the unit read it
/// (ADR-083).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SourceEffect {
    /// What Clang says of the corresponding E functions, each distinct one in
    /// reading order: usually one; empty when no E function corresponds.
    pub definitions: Vec<ClangDefinition>,
    /// ADR-046: what the corresponding E function calls; `None` when no E
    /// function corresponds.
    pub calls: Option<FunctionCalls>,
    pub effective: EffectiveMeasurement,
    /// ADR-026: its points per macro definition, by definition: each distinct
    /// list of the readings that have an E.
    pub macro_points: Vec<Vec<MacroPoints>>,
    /// ADR-085: how the corresponding E functions use file-scope variables,
    /// sorted and distinct; empty when no E function corresponds.
    pub variable_references: Vec<VariableReference>,
    /// ADR-119: the fingerprints of the corresponding E functions' tokens
    /// after preprocessing, sorted and distinct; empty when none corresponds.
    pub compiled: Vec<String>,
}

/// What Clang says of one E definition of a function, whatever its E.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClangDefinition {
    /// ADR-022: its name.
    pub name: String,
    /// ADR-051: it has no external linkage (`static`).
    pub internal_linkage: bool,
    pub interrupt: Interrupt,
}

/// ADR-068: what Clang says about a function definition being an interrupt
/// handler in the unit, whatever its E.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Interrupt {
    /// The interrupt handler attributes Clang accepted for the profile's
    /// target, as name and arguments (`interrupt("IRQ")`, `signal`), sorted
    /// and distinct.
    pub attributes: Vec<String>,
    /// Clang warned that an attribute written in a declaration of the
    /// function (a definition's up to its body) is unknown or ignored for the
    /// target (`-Wunknown-attributes`, `-Wignored-attributes`).
    pub ignored_attribute: bool,
}

/// ADR-046: the evaluated calls of one compiled function, over every time the
/// unit read it (ADR-083).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FunctionCalls {
    /// Calls that name a function, merged per callee.
    pub direct: Vec<DirectCalls>,
    /// Calls through a function pointer.
    pub indirect: i64,
    /// ADR-069: where the direct calls are written, in the function's file,
    /// sorted, each place once per callee and macro; Clang's `__builtin_` functions are among them
    /// (unlike `direct`).
    pub sites: Vec<CallSite>,
}

/// ADR-069: the place of the direct calls of one callee.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CallSite {
    /// How many calls these are, over every time the unit read the function.
    pub count: i64,
    /// How many they are the time they are the most (ADR-083).
    pub inclusion_max: u32,
    /// The outermost macro written in the file that produced the call.
    #[serde(rename = "macro")]
    pub macro_name: Option<String>,
    /// The callee's Clang name.
    pub name: String,
    /// `[line, column]` of the beginning of the call's expansion.
    pub position: [u32; 2],
}

/// ADR-046: the calls of one function to one callee.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DirectCalls {
    /// The callee's Clang name.
    pub name: String,
    pub external_linkage: bool,
    /// For a callee defined in this unit's analysed files: its function
    /// record (a call binds to the definition in its own unit); otherwise
    /// `None`.
    pub record: Option<CalleeRecord>,
    pub count: i64,
}

/// ADR-046: a function record of this unit's result.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(deny_unknown_fields)]
pub struct CalleeRecord {
    /// 0 for the main file, `i + 1` for `headers[i]`.
    pub file: u32,
    /// Whether `index` is into `effective_only` rather than `functions`.
    pub effective_only: bool,
    pub index: u32,
}

/// ADR-002 E counts of one function, or why it has none in this profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum EffectiveMeasurement {
    /// `total = source + macro_body + builtin_or_generated + unresolved`;
    /// `conditional_active` is a separate count, not part of `total`.
    Available {
        total: i64,
        source: i64,
        macro_body: i64,
        builtin_or_generated: i64,
        unresolved: i64,
        conditional_active: i64,
        /// MACRO_TRACE_COVERAGE: `macro_body` over `macro_body` plus the
        /// unresolved points located in a macro expansion; `None` when that
        /// denominator is 0 (ADR-002).
        macro_trace_coverage: Option<Ratio>,
        /// ADR-030 STATEMENT_COUNT.
        statements: i64,
        /// ADR-039 COGNITIVE_COMPLEXITY.
        cognitive_complexity: i64,
        /// ADR-041 NESTING_DEPTH of the expanded AST.
        nesting: i64,
        /// ADR-044 STATE_MUTATION_COUNT.
        mutations: i64,
        /// ADR-044 POINTER_DEREFERENCE_COUNT.
        dereferences: i64,
        /// ADR-044 GLOBAL_ACCESS_COUNT.
        global_accesses: i64,
        /// ADR-043 CONTINUATION_COUNT.
        continuation_count: i64,
        /// ADR-049 LOCAL_VARIABLE_COUNT.
        local_variable_count: i64,
        /// ADR-061 EXIT_POINT_COUNT.
        exit_point_count: i64,
        /// ADR-064 BITWISE_EXPRESSION_COUNT.
        bitwise_expression_count: i64,
        /// ADR-065 VOLATILE_ACCESS_COUNT.
        volatile_access_count: i64,
        /// ADR-065 REGISTER_ACCESS_COUNT.
        register_access_count: i64,
        /// ADR-065: the volatile and register accesses, sorted by position,
        /// kind, the two flags and the macro.
        accesses: Vec<Access>,
    },
    Unavailable {
        reason: EffectiveUnavailableReason,
    },
}

/// ADR-065: the accesses of one function at one position with the same kind,
/// flags and macro.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Access {
    /// The number of such accesses (one macro expansion can make several).
    pub count: i64,
    pub kind: AccessKind,
    /// The name of the outermost macro expansion the target comes from.
    #[serde(rename = "macro")]
    pub macro_name: Option<String>,
    /// `[line, column]` in the function's file where the target starts (its
    /// expansion location; from an `#include` in the body, that directive).
    pub position: [u32; 2],
    /// The target is a register: at a fixed address, or registered
    /// (ADR-071).
    pub register: bool,
    /// ADR-071: for the `type` and `variable` rules, the first matching
    /// pattern in name order.
    pub register_pattern: Option<String>,
    /// ADR-071: why the target is a register; `None` when it is not.
    pub register_rule: Option<RegisterRule>,
    /// The target's type is volatile-qualified.
    pub volatile: bool,
}

/// ADR-071: why an access is a register access, in order of precedence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RegisterRule {
    /// Its walk reaches an integer constant expression (ADR-065).
    Address,
    /// An object on its walk has a type a `register_types` pattern names.
    Type,
    /// Its walk ends at a variable a `register_variables` pattern names.
    Variable,
}

/// ADR-065: what an access does with its target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AccessKind {
    /// An lvalue-to-rvalue conversion.
    Read,
    /// The left operand of `=`.
    Write,
    /// The left operand of a compound assignment, the operand of `++`/`--`.
    ReadWrite,
}

/// A ratio kept as its counts, so groups recompute it (metric catalog).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Ratio {
    pub numerator: i64,
    pub denominator: i64,
}

/// ADR-006 reasons that apply to E of one function in one profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EffectiveUnavailableReason {
    /// The source function lies in an arm this profile's preprocessing skipped.
    NotApplicable,
    /// Not skipped, but no E function corresponds to it.
    UnmatchedFunction,
    /// The E function's evaluation range is not exact (ADR-004).
    UnresolvedEffectiveStructure,
    MissingHeader,
    UnsupportedCompilerFlag,
    FrontendError,
    /// ADR-083: the unit read the function several times, with different values.
    InclusionDependent,
    /// ADR-089: an error of lcm's own in the unit.
    InternalError,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EffectiveOnlyFunction {
    /// As for [`SourceEffect::definitions`]; at least one.
    pub definitions: Vec<ClangDefinition>,
    /// Range of the definition in its file (its macro invocation if
    /// generated).
    pub source_range: SourceRange,
    /// Where the body braces are written in the file; `None` when either
    /// comes from a macro expansion (ADR-022).
    pub braces: Option<WrittenBraces>,
    /// ADR-046: what it calls.
    pub calls: FunctionCalls,
    pub effective: EffectiveMeasurement,
    /// ADR-026: as for [`SourceEffect::macro_points`].
    pub macro_points: Vec<Vec<MacroPoints>>,
    /// ADR-085: as for [`SourceEffect::variable_references`].
    pub variable_references: Vec<VariableReference>,
    /// ADR-119: as for [`SourceEffect::compiled`]; at least one.
    pub compiled: Vec<String>,
}

/// ADR-022: the written positions (line, byte column) of the body braces,
/// which identify a definition across build profiles.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(deny_unknown_fields)]
pub struct WrittenBraces {
    pub open: [u32; 2],
    pub close: [u32; 2],
}
