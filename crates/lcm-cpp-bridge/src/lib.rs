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

mod profile;
pub use profile::*;

const REQUEST_VERSION: u32 = 2;
const RESULT_VERSION: u32 = 4;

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
struct EngineRequest {
    request_version: u32,
    #[serde(flatten)]
    mode: Mode,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
enum Mode {
    /// Real file read from disk.
    SourceOnly { path: String },
    /// Relative virtual file in the profile's explicit snapshot.
    ProfileTrace { path: String, profile: BuildProfile },
}

/// Result of a source-only `lcm_analyze_file` (`schemas/engine-result.schema.json`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SourceOnlyResult {
    pub result_version: u32,
    pub clang_version: String,
    /// `sha256:<hex>` of the file content.
    pub input_hash: String,
    pub values: Vec<EngineValue>,
    pub functions: Vec<EngineFunction>,
    pub diagnostics: Vec<EngineDiagnostic>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub profile: Option<ProfileTrace>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EngineFunction {
    pub name: String,
    pub signature: String,
    pub condition_path: Vec<[u32; 2]>,
    pub source_range: SourceRange,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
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
    UnsupportedSourceFunctionDeclarator,
    SourceStructureStateLimit,
    MalformedPpConditional,
    UnsupportedPpConditional,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EngineValue {
    pub metric_id: String,
    pub scope: Scope,
    pub measurement: Measurement,
}

/// The engine result cannot encode an unknown measurement with a numeric value.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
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
        let path = path
            .to_str()
            .ok_or_else(|| BridgeError::PathNotUtf8(path.display().to_string()))?;
        self.analyze(Mode::SourceOnly {
            path: path.to_owned(),
        })
    }

    /// Internal profile observation; not exposed by the CLI.
    pub fn observe_profile(
        &self,
        path: &str,
        profile: BuildProfile,
    ) -> Result<SourceOnlyResult, BridgeError> {
        self.analyze(Mode::ProfileTrace {
            path: path.to_owned(),
            profile,
        })
    }

    fn analyze(&self, mode: Mode) -> Result<SourceOnlyResult, BridgeError> {
        let with_profile = matches!(mode, Mode::ProfileTrace { .. });
        let request = EngineRequest {
            request_version: REQUEST_VERSION,
            mode,
        };
        let request = CString::new(serde_json::to_string(&request).expect("request serializes"))
            .map_err(|err| BridgeError::InvalidResult(err.to_string()))?;

        let mut result_json: *mut c_char = std::ptr::null_mut();
        // SAFETY: `request` is a NUL-terminated string and `result_json` a valid out pointer.
        let status = unsafe { lcm_analyze_file(request.as_ptr(), &mut result_json) };
        // The engine owns the result string; copy it and give it back.
        let result = if result_json.is_null() {
            None
        } else {
            // SAFETY: a non-null result is a NUL-terminated string owned by the engine.
            let text = unsafe { CStr::from_ptr(result_json) }
                .to_string_lossy()
                .into_owned();
            // SAFETY: `result_json` came from `lcm_analyze_file` and is freed exactly once.
            unsafe { lcm_free_string(result_json) };
            Some(text)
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
        let result = result.ok_or_else(|| {
            BridgeError::InvalidResult("engine reported success without a result".to_string())
        })?;
        let parsed: SourceOnlyResult = serde_json::from_str(&result)
            .map_err(|err| BridgeError::InvalidResult(err.to_string()))?;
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
        Ok(parsed)
    }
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
