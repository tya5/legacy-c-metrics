//! C ABI bridge to the C++ analysis engine `lcm_engine` (ADR-010, ADR-012).

use std::ffi::{CStr, CString, c_char};
use std::path::Path;

use lcm_core::{Scope, SourceRange, UnavailableReason};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// `LCM_ABI_VERSION` of the header this bridge was built against.
pub const ABI_VERSION: u32 = match u32::from_str_radix(env!("LCM_ABI_VERSION"), 10) {
    Ok(version) => version,
    Err(_) => panic!("LCM_ABI_VERSION is not a number"),
};

mod contract;
mod profile;
pub use contract::CLANG_RULES;
pub use profile::*;

const SOURCE_ONLY_REQUEST_VERSION: u32 = 2;
const PROFILE_REQUEST_VERSION: u32 = 7;
/// The engine's status code (`lcm_status.code`) for a source file it cannot read.
pub const UNREADABLE_FILE: i32 = 2;
/// `result_version` of the engine results this bridge reads.
pub const RESULT_VERSION: u32 = 64;

#[repr(C)]
struct LcmStatus {
    code: i32,
    message: *const c_char,
}

unsafe extern "C" {
    fn lcm_abi_version() -> u32;
    fn lcm_analyze_file(request_json: *const c_char, result_json: *mut *mut c_char) -> LcmStatus;
    fn lcm_free_string(value: *mut c_char);
}

#[derive(Debug, thiserror::Error)]
pub enum BridgeError {
    #[error("engine ABI version {engine} does not match the bridge ABI version {bridge}")]
    AbiMismatch { engine: u32, bridge: u32 },
    #[error("engine failed with code {code}: {message}")]
    Engine { code: i32, message: String },
    #[error("path is not valid UTF-8: {0}")]
    PathNotUtf8(String),
    #[error("engine returned an invalid result: {0}")]
    InvalidResult(String),
}

/// Request of `lcm_analyze_file` (`schemas/engine-request.schema.json`).
#[derive(Debug, Serialize, JsonSchema)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
enum EngineRequest {
    /// Real file read from disk.
    SourceOnly {
        #[schemars(schema_with = "source_only_request_version_schema")]
        request_version: u32,
        path: String,
    },
    /// One translation unit of one build profile (ADR-016). The main file is
    /// `path`; the compile command's own input argument is not reread.
    Profile {
        #[schemars(schema_with = "profile_request_version_schema")]
        request_version: u32,
        /// Absolute.
        path: String,
        /// Absolute compile directory.
        directory: String,
        /// Full compile command, `argv[0]` included; never executed. Non-empty.
        arguments: Vec<String>,
        /// Absolute directories searched as `-isystem` after the command's own.
        system_include: Vec<String>,
        /// Absolute; the files the unit reads below it are its headers (ADR-024).
        root: String,
        /// ADR-071: `[embedded] register_types`, sorted and distinct.
        register_types: Vec<String>,
        /// ADR-071: `[embedded] register_variables`, sorted and distinct.
        register_variables: Vec<String>,
    },
}

fn source_only_request_version_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type": "integer", "const": SOURCE_ONLY_REQUEST_VERSION})
}

fn profile_request_version_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type": "integer", "const": PROFILE_REQUEST_VERSION})
}

/// Result of `lcm_analyze_file` (`schemas/engine-result.schema.json`). S/P are
/// the same for both request modes; `profile` is present only for a profile
/// request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SourceOnlyResult {
    #[schemars(schema_with = "result_version_schema")]
    pub result_version: u32,
    pub clang_version: String,
    /// `sha256:<hex>` of the file content.
    pub input_hash: String,
    pub values: Vec<EngineValue>,
    /// Logical preprocessing directives (numerator of PP_DIRECTIVE_DENSITY).
    pub directive_count: i64,
    /// ADR-047: the SLOC lines inside a conditional arm of the file, the
    /// include guard's group excepted (numerator of PP_CONDITIONAL_RATIO).
    pub conditional_sloc: i64,
    /// The number of functions, or unknown for the first boundary loss of the
    /// file (state limit, ambiguous range, unsupported declarator): a function
    /// there has no record, so the file's function aggregates are unknown for
    /// that reason (ADR-019).
    pub function_count: Measurement,
    pub functions: Vec<EngineFunction>,
    /// ADR-026: every `#define` with a name, in source order (all arms).
    pub macros: Vec<EngineMacro>,
    /// ADR-054: the number of struct/union definitions in `records`, or unknown
    /// when a body's braces pair differently in different arms (the definitions
    /// with a determined range are still in `records`).
    pub record_count: Measurement,
    /// ADR-054: every struct/union definition with a body, nested ones
    /// included (all arms), in source order.
    pub records: Vec<EngineRecord>,
    pub diagnostics: Vec<EngineDiagnostic>,
    /// ADR-102: the identifiers of the file that can name a variable or a
    /// function, in source order (all arms).
    pub written_identifiers: Vec<WrittenIdentifier>,
    /// ADR-114: the `#define`s with such identifiers in their replacement list,
    /// in source order (all arms).
    pub macro_bodies: Vec<MacroBody>,
    /// ADR-119: the written tokens outside functions, one element per outer
    /// declaration and one per directive line, in written order.
    pub outside: Vec<OutsideElement>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub profile: Option<ProfileResult>,
}

fn result_version_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type": "integer", "const": RESULT_VERSION})
}

/// ADR-102: an identifier outside directives or in a `#define`'s replacement
/// list, except C's keywords, names after `.` or `->`, the macro's own
/// parameters and the names in the functions' heads: its name, its line and the
/// function (as an index into `functions`) whose range holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WrittenIdentifier(pub String, pub u32, pub Option<u32>);

/// ADR-114: one `#define`: the macro's name and the run `[begin, end)` of
/// `written_identifiers` in its replacement list, never empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MacroBody(pub String, pub u32, pub u32);

/// ADR-119: the lines and the fingerprint (`sha256:<hex>`) of the written
/// tokens of one outer declaration or one directive outside functions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OutsideElement {
    pub start_line: u32,
    pub end_line: u32,
    pub sha256: String,
}

/// ADR-026: one `#define` directive of the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EngineMacro {
    pub name: String,
    /// The name token's position (its ID with the file's path).
    pub name_position: [u32; 2],
    /// `#` to the directive's last token, continued lines included.
    pub source_range: SourceRange,
    pub function_like: bool,
    /// M_PARAMETER_COUNT of a function-like macro (unknown when its
    /// parameter list is not closed); `None` for an object-like macro.
    pub parameter_count: Option<Measurement>,
    /// ADR-032 M_MULTIPLE_EVALUATION_COUNT: the parameters written at two or
    /// more positions of the replacement list that are not operands of `#`
    /// or `##`; known, unknown and `None` as `parameter_count`.
    pub multiple_evaluation: Option<Measurement>,
}

/// ADR-054: one `struct`/`union` definition with a body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EngineRecord {
    /// The tag; `None` when anonymous.
    pub name: Option<String>,
    /// ADR-082: the `typedef` names of its own declaration, in reading order;
    /// `None` when they cannot be told before expansion.
    pub aliases: Option<Vec<String>>,
    pub kind: EngineRecordKind,
    /// The `struct`/`union` keyword's position (its ID with the file's path).
    pub position: [u32; 2],
    /// The keyword to the body's `}`.
    pub source_range: SourceRange,
    /// TYPE_MEMBER_COUNT, TYPE_POINTER_INDIRECTION_MAX and
    /// TYPE_ARRAY_DIMENSION_MAX: all known, or all unknown for one reason when
    /// the members' declarators cannot be told.
    pub member_count: Measurement,
    pub pointer_indirection_max: Measurement,
    pub array_dimension_max: Measurement,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EngineRecordKind {
    Struct,
    Union,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EngineFunction {
    /// ADR-025 R3: `None` when the heads that meet at the body's `{` name the
    /// function differently.
    pub name: Option<String>,
    /// The distinct names those heads give, in reading order: two or more when
    /// `name` is `None`, otherwise `None` (Issue #71).
    pub arm_names: Option<Vec<String>>,
    pub signature: String,
    pub condition_path: Vec<[u32; 2]>,
    pub source_range: SourceRange,
    /// Where the body's braces are written; part of the function's ID (ADR-025).
    pub braces: WrittenBraces,
    /// PARAMETER_COUNT is proven by the declarator, not by the body scan; it is
    /// unknown when the heads give different lists (ADR-025 R3).
    pub parameter_count: Measurement,
    /// The body scan yields all six measurements, or all unknown for one reason.
    pub s_complexity: Measurement,
    pub s_branch_count: Measurement,
    pub s_loop_count: Measurement,
    pub s_condition_count: Measurement,
    pub nesting_depth: Measurement,
    pub return_count: Measurement,
    pub statement_count: Measurement,
    /// ADR-039: the same reason as `s_complexity`, or unknown when one token's
    /// points vary between the arms that read it.
    pub cognitive_complexity: Measurement,
    /// ADR-043: the same reason as `s_complexity`.
    pub continuation_count: Measurement,
    /// ADR-052: the operators and operands of the function's range, as
    /// written, and how many of them are distinct; HALSTEAD_VOLUME is
    /// `halstead_length * log2(halstead_vocabulary)` where S_COMPLEXITY is
    /// known.
    pub halstead_length: i64,
    pub halstead_vocabulary: i64,
    /// ADR-052: the SLOC lines among the lines of the function's range.
    pub range_sloc: i64,
    /// The conditional directives physically inside the function's range
    /// (ADR-004); the same scan as the file's P metrics.
    pub pp_branch_count: Measurement,
    pub pp_elif_count: Measurement,
    pub pp_depth: Measurement,
    pub p_complexity: Measurement,
    /// ADR-027: the file's conditional arms that start in the function's
    /// range, as `[begin, end)` in source order.
    pub conditional_arms: [u32; 2],
    /// ADR-119: the fingerprint of the range's written tokens, every arm and
    /// the directives included.
    pub written_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EngineDiagnostic {
    pub code: DiagnosticCode,
    pub message: String,
    pub source_range: SourceRange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticCode {
    AmbiguousSourceRange,
    FunctionNameVaries,
    UnsupportedSourceFunctionDeclarator,
    SourceStructureStateLimit,
    SourceComplexityUnprovenSyntax,
    SourceComplexityVaryingRole,
    SourceComplexityStateLimit,
    SourceComplexityFrameLimit,
    SourceCognitiveVaryingPoints,
    MalformedPpConditional,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EngineValue {
    pub metric_id: String,
    pub scope: Scope,
    pub measurement: Measurement,
}

/// The engine result cannot encode an unknown measurement with a numeric value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum Measurement {
    Available { value: i64 },
    Unknown { reason: UnavailableReason },
}

/// A loaded engine whose ABI version has been verified.
#[derive(Debug)]
pub struct Engine(());

impl Engine {
    /// Verifies the engine ABI version; no analysis runs on a mismatch.
    pub fn load() -> Result<Self, BridgeError> {
        // SAFETY: `lcm_abi_version` takes no arguments and has no preconditions.
        verify_abi(unsafe { lcm_abi_version() })?;
        Ok(Engine(()))
    }

    /// Analyzes one source file without a build profile.
    pub fn analyze_source_only(&self, path: &Path) -> Result<SourceOnlyResult, BridgeError> {
        parse_source_only(&self.call(&source_only_request(path)?)?)
    }

    /// Analyzes one translation unit under one build profile (ADR-016).
    pub fn analyze_profile(
        &self,
        request: &ProfileRequest,
    ) -> Result<ProfileAnalysis, BridgeError> {
        receive_profile(&self.call(&profile_request(request)?)?)
    }

    /// The engine's result of one request as it came, for the functions that
    /// read it (ADR-056: the cache keeps these bytes).
    pub fn call(&self, json: &str) -> Result<String, BridgeError> {
        let request =
            CString::new(json).map_err(|err| BridgeError::InvalidResult(err.to_string()))?;
        let mut result_json: *mut c_char = std::ptr::null_mut();
        // SAFETY: `request` is a NUL-terminated string and `result_json` a valid out pointer.
        let status = unsafe { lcm_analyze_file(request.as_ptr(), &mut result_json) };
        // The engine owns the result string; copy it and give it back.
        let result = if result_json.is_null() {
            None
        } else {
            // SAFETY: a non-null result is a NUL-terminated string owned by the engine.
            let copied = unsafe { CStr::from_ptr(result_json) }
                .to_string_lossy()
                .into_owned();
            // SAFETY: `result_json` came from `lcm_analyze_file` and is freed exactly once.
            unsafe { lcm_free_string(result_json) };
            Some(copied)
        };

        if status.code != 0 {
            // SAFETY: the status message has static lifetime and is NUL-terminated.
            let message = unsafe { CStr::from_ptr(status.message) }
                .to_string_lossy()
                .into_owned();
            return Err(BridgeError::Engine {
                code: status.code,
                message,
            });
        }
        result.ok_or_else(|| {
            BridgeError::InvalidResult("engine reported success without a result".to_string())
        })
    }
}

/// The request of a source-only analysis of the file.
pub fn source_only_request(path: &Path) -> Result<String, BridgeError> {
    Ok(serde_json::to_string(&EngineRequest::SourceOnly {
        request_version: SOURCE_ONLY_REQUEST_VERSION,
        path: utf8(path)?,
    })
    .expect("request serializes"))
}

/// The request of one translation unit under one build profile (ADR-016).
pub fn profile_request(request: &ProfileRequest) -> Result<String, BridgeError> {
    Ok(serde_json::to_string(&EngineRequest::Profile {
        request_version: PROFILE_REQUEST_VERSION,
        path: utf8(&request.path)?,
        directory: utf8(&request.directory)?,
        arguments: request.arguments.clone(),
        system_include: request
            .system_include
            .iter()
            .map(|dir| utf8(dir))
            .collect::<Result<_, _>>()?,
        root: utf8(&request.root)?,
        register_types: request.register_types.clone(),
        register_variables: request.register_variables.clone(),
    })
    .expect("request serializes"))
}

/// A source-only result as the engine wrote it: the text of a result this
/// bridge reads, or an error saying why not.
pub fn parse_source_only(text: &str) -> Result<SourceOnlyResult, BridgeError> {
    parse_result(text, false)
}

/// A profile result as the engine wrote it: the text of a result this bridge
/// reads, or an error saying why not.
pub fn parse_profile(text: &str) -> Result<ProfileAnalysis, BridgeError> {
    let analysis = read_profile(text)?;
    contract::check_unit(&analysis).map_err(BridgeError::InvalidResult)?;
    Ok(analysis)
}

/// ADR-089: a profile result the engine just gave. One that breaks its
/// contract is an error of lcm's own in the unit, whose E is then withheld as
/// the engine withholds it. It is an error only where the headers the unit
/// read are not known, or the file's S/P does not hold: nothing of it can be
/// used, as when the engine gave no result (ADR-097, [`lost_unit`]).
pub fn receive_profile(text: &str) -> Result<ProfileAnalysis, BridgeError> {
    let analysis = read_profile(text)?;
    Ok(match contract::check_unit(&analysis) {
        Ok(()) => analysis,
        Err(broken) => contract::withhold(analysis, broken),
    })
}

/// ADR-097: the result of a unit whose engine call gave none, for the reason
/// `message`: the E of the file's `functions` functions withheld for an error of
/// lcm's own, and no header, as the unit may have read any.
pub fn lost_unit(functions: usize, message: String) -> ProfileResult {
    contract::lost(functions, message)
}

fn read_profile(text: &str) -> Result<ProfileAnalysis, BridgeError> {
    let mut source = parse_result(text, true)?;
    let profile = source.profile.take().expect("checked by parse_result");
    contract::check_headers(&profile).map_err(BridgeError::InvalidResult)?;
    Ok(ProfileAnalysis { source, profile })
}

fn parse_result(text: &str, with_profile: bool) -> Result<SourceOnlyResult, BridgeError> {
    let parsed: SourceOnlyResult =
        serde_json::from_str(text).map_err(|err| BridgeError::InvalidResult(err.to_string()))?;
    if parsed.result_version != RESULT_VERSION {
        return Err(BridgeError::InvalidResult(format!(
            "unsupported result_version {}",
            parsed.result_version
        )));
    }
    if with_profile != parsed.profile.is_some() {
        return Err(BridgeError::InvalidResult(
            "profile record does not match request mode".into(),
        ));
    }
    contract::check_source(&parsed).map_err(BridgeError::InvalidResult)?;
    Ok(parsed)
}

/// What an engine result depends on besides the input (ADR-056): this tool's
/// version, the ABI and a hash of the engine's sources. A result cached under
/// another engine is never reused.
pub fn engine_version() -> String {
    format!(
        "lcm {} abi{} src{}",
        env!("CARGO_PKG_VERSION"),
        ABI_VERSION,
        env!("LCM_ENGINE_SOURCE_HASH")
    )
}

fn utf8(path: &Path) -> Result<String, BridgeError> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| BridgeError::PathNotUtf8(path.display().to_string()))
}

fn verify_abi(engine: u32) -> Result<(), BridgeError> {
    if engine == ABI_VERSION {
        Ok(())
    } else {
        Err(BridgeError::AbiMismatch {
            engine,
            bridge: ABI_VERSION,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use schemars::SchemaGenerator;
    use schemars::generate::SchemaSettings;

    use super::*;

    /// 契約: ADR-010。ABI版が一致しないエンジンは解析せずエラーにする。
    #[test]
    fn abi_version_mismatch_is_rejected() {
        assert!(matches!(
            verify_abi(ABI_VERSION + 1),
            Err(BridgeError::AbiMismatch { .. })
        ));
    }

    /// 契約: ADR-010。例外・I/O失敗はABI境界を越えず、非0のstatusと静的メッセージになる。
    #[test]
    fn unreadable_file_is_a_status_error() {
        let engine = Engine::load().unwrap();
        let missing = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("no-such-file.c");
        assert!(matches!(
            engine.analyze_source_only(&missing),
            Err(BridgeError::Engine { code, .. }) if code != 0
        ));
    }

    /// ADR-010 / ADR-016: each request mode has exactly its own fields, in
    /// the checked schema and in the ABI.
    #[test]
    fn request_modes_reject_fields_from_other_modes() {
        use serde_json::{Value, json};

        let schema: Value =
            serde_json::from_str(include_str!("../../../schemas/engine-request.schema.json"))
                .unwrap();
        let variants = schema["oneOf"].as_array().unwrap();
        assert_eq!(variants.len(), 2);
        for (mode, version, keys) in [
            (
                "source_only",
                SOURCE_ONLY_REQUEST_VERSION,
                &["mode", "path", "request_version"][..],
            ),
            (
                "profile",
                PROFILE_REQUEST_VERSION,
                &[
                    "mode",
                    "path",
                    "request_version",
                    "directory",
                    "arguments",
                    "system_include",
                    "root",
                    "register_types",
                    "register_variables",
                ][..],
            ),
        ] {
            let variant = variants
                .iter()
                .find(|v| v["properties"]["mode"]["const"] == mode)
                .unwrap();
            let properties = variant["properties"].as_object().unwrap();
            let required = variant["required"].as_array().unwrap();
            assert_eq!(variant["additionalProperties"], false);
            assert_eq!(properties.len(), keys.len());
            assert_eq!(required.len(), keys.len());
            for key in keys {
                assert!(required.iter().any(|item| item == *key));
            }
            assert_eq!(properties["request_version"]["const"], version);
        }

        let engine = Engine::load().unwrap();
        let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .unwrap()
            .join("tests/fixtures/c/profiles");
        let main = fixtures.join("update.c");
        let source = serde_json::to_value(EngineRequest::SourceOnly {
            request_version: SOURCE_ONLY_REQUEST_VERSION,
            path: utf8(&main).unwrap(),
        })
        .unwrap();
        let profile = serde_json::to_value(EngineRequest::Profile {
            request_version: PROFILE_REQUEST_VERSION,
            path: utf8(&main).unwrap(),
            directory: utf8(&fixtures).unwrap(),
            arguments: vec!["clang".into(), "-c".into(), "update.c".into()],
            system_include: vec![],
            root: utf8(&fixtures).unwrap(),
            register_types: vec![],
            register_variables: vec![],
        })
        .unwrap();
        for valid in [&source, &profile] {
            assert!(engine.call(&valid.to_string()).is_ok());
        }
        for (valid, key, value) in [
            (&source, "directory", json!(utf8(&fixtures).unwrap())),
            (&source, "request_version", json!(PROFILE_REQUEST_VERSION)),
            (&profile, "unrelated", json!(true)),
            (
                &profile,
                "request_version",
                json!(SOURCE_ONLY_REQUEST_VERSION),
            ),
            (&profile, "arguments", json!([])),
            (&profile, "directory", json!("relative")),
            (&profile, "system_include", json!(["relative"])),
            (&profile, "root", json!("relative")),
            (&profile, "register_types", json!(["GPIO-*"])),
        ] {
            let mut request = valid.clone();
            request[key] = value;
            assert!(
                matches!(
                    engine.call(&request.to_string()),
                    Err(BridgeError::Engine { code: 1, .. })
                ),
                "{key}"
            );
        }
        let mut missing = profile;
        missing.as_object_mut().unwrap().remove("system_include");
        assert!(matches!(
            engine.call(&missing.to_string()),
            Err(BridgeError::Engine { code: 1, .. })
        ));
    }

    /// 契約: 互換（docs/testing.md §5）。エンジンのrequest/resultスキーマは型と一致する。
    #[test]
    fn engine_schema_files_match_types() {
        fn check<T: JsonSchema>(file: &str, settings: SchemaSettings) {
            let schema = SchemaGenerator::new(settings).into_root_schema_for::<T>();
            let generated = format!("{}\n", serde_json::to_string_pretty(&schema).unwrap());
            let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../schemas")
                .join(file);
            if std::env::var_os("LCM_UPDATE_SCHEMA").is_some() {
                fs::write(&path, &generated).unwrap();
            }
            assert_eq!(
                fs::read_to_string(&path).unwrap(),
                generated,
                "schemas/{file} is stale; rerun with LCM_UPDATE_SCHEMA=1"
            );
        }
        check::<EngineRequest>(
            "engine-request.schema.json",
            SchemaSettings::default().for_serialize(),
        );
        check::<SourceOnlyResult>("engine-result.schema.json", SchemaSettings::default());
    }
}
