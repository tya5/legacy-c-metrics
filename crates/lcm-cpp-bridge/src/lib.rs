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

mod internal_replay;
mod profile;
pub use profile::*;

const REQUEST_VERSION: u32 = 2;
const SOURCE_SNAPSHOT_REQUEST_VERSION: u32 = 3;
const RESULT_VERSION: u32 = 6;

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
enum EngineRequest<'a> {
    /// Real file read from disk.
    SourceOnly {
        #[schemars(schema_with = "request_version_schema")]
        request_version: u32,
        path: String,
    },
    /// Relative virtual file in the profile's explicit snapshot.
    ProfileTrace {
        #[schemars(schema_with = "request_version_schema")]
        request_version: u32,
        path: String,
        profile: BuildProfile,
    },
    /// Frozen bytes for independent S/P; never reads a path or creates a profile.
    SourceSnapshot {
        /// The ABI requires the JSON integer spelling `3`.
        #[schemars(schema_with = "source_snapshot_request_version_schema")]
        request_version: u32,
        /// Decoded strict UTF-8 without NUL, at most 32 MiB in bytes; empty is valid.
        #[schemars(regex(pattern = r"^[^\u0000]*$"))]
        content: &'a str,
    },
}

fn request_version_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type": "integer", "const": REQUEST_VERSION})
}

fn source_snapshot_request_version_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type": "integer", "const": SOURCE_SNAPSHOT_REQUEST_VERSION})
}

/// Result of a source-only `lcm_analyze_file` (`schemas/engine-result.schema.json`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SourceOnlyResult {
    #[schemars(schema_with = "result_version_schema")]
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

fn result_version_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type": "integer", "const": RESULT_VERSION})
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EngineFunction {
    pub name: String,
    pub signature: String,
    pub condition_path: Vec<[u32; 2]>,
    pub source_range: SourceRange,
    pub s_complexity: Measurement,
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
    SourceComplexityUnprovenSyntax,
    SourceComplexityVaryingRole,
    SourceComplexityStateLimit,
    SourceComplexityFrameLimit,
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
        Self::analyze_request(
            EngineRequest::SourceOnly {
                request_version: REQUEST_VERSION,
                path: path.to_owned(),
            },
            Self::call_abi,
        )
    }

    /// Internal profile observation; not exposed by the CLI.
    pub fn observe_profile(
        &self,
        path: &str,
        profile: BuildProfile,
    ) -> Result<SourceOnlyResult, BridgeError> {
        Self::analyze_request(
            EngineRequest::ProfileTrace {
                request_version: REQUEST_VERSION,
                path: path.to_owned(),
                profile,
            },
            Self::call_abi,
        )
    }

    /// Internal fixed-byte S/P entry point. An older engine's version error is
    /// returned directly; no retry through the real-path API is possible.
    pub fn analyze_source_snapshot(&self, content: &str) -> Result<SourceOnlyResult, BridgeError> {
        Self::analyze_request(Self::source_snapshot_request(content), Self::call_abi)
    }

    fn source_snapshot_request(content: &str) -> EngineRequest<'_> {
        EngineRequest::SourceSnapshot {
            request_version: SOURCE_SNAPSHOT_REQUEST_VERSION,
            content,
        }
    }

    fn analyze_request(
        request: EngineRequest<'_>,
        call: impl FnOnce(&str) -> Result<String, BridgeError>,
    ) -> Result<SourceOnlyResult, BridgeError> {
        let with_profile = matches!(request, EngineRequest::ProfileTrace { .. });
        let json = serde_json::to_string(&request).expect("request serializes");
        let text = call(&json)?;
        let parsed: SourceOnlyResult = serde_json::from_str(&text)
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

    fn call_abi(json: &str) -> Result<String, BridgeError> {
        Self::copy_abi_result(json, |raw| raw.to_string_lossy().into_owned())
    }

    fn call_abi_bytes(json: &str) -> Result<Vec<u8>, BridgeError> {
        Self::copy_abi_result(json, |raw| raw.to_bytes().to_vec())
    }

    fn copy_abi_result<T>(json: &str, copy: impl FnOnce(&CStr) -> T) -> Result<T, BridgeError> {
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
            let copied = copy(unsafe { CStr::from_ptr(result_json) });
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

    /// ADR-010 / #14: valid serialized requests and malformed wire objects
    /// exercise the same top-level mode contract in the ABI and checked schema.
    #[test]
    fn request_modes_reject_fields_from_other_modes() {
        use serde_json::{Value, json};

        let schema: Value =
            serde_json::from_str(include_str!("../../../schemas/engine-request.schema.json"))
                .unwrap();
        let variants = schema["oneOf"].as_array().unwrap();
        assert_eq!(variants.len(), 3);
        // Lock the draft-2020-12 object keywords that enforce the mode shape.
        // C++ additionally validates profile semantics and accesses the source.
        for (mode, version, text_field, keys) in [
            (
                "source_only",
                REQUEST_VERSION,
                "path",
                &["mode", "path", "request_version"][..],
            ),
            (
                "profile_trace",
                REQUEST_VERSION,
                "path",
                &["mode", "path", "profile", "request_version"][..],
            ),
            (
                "source_snapshot",
                SOURCE_SNAPSHOT_REQUEST_VERSION,
                "content",
                &["mode", "content", "request_version"][..],
            ),
        ] {
            let variant = variants
                .iter()
                .find(|v| v["properties"]["mode"]["const"] == mode)
                .unwrap();
            let properties = variant["properties"].as_object().unwrap();
            let required = variant["required"].as_array().unwrap();
            assert_eq!(variant["type"], "object");
            assert_eq!(variant["additionalProperties"], false);
            assert_eq!(properties.len(), keys.len());
            assert_eq!(required.len(), keys.len());
            for key in keys {
                assert!(properties.contains_key(*key));
                assert!(required.iter().any(|item| item == *key));
            }
            assert_eq!(properties["request_version"]["const"], version);
            assert_eq!(properties[text_field]["type"], "string");
        }

        Engine::load().unwrap();
        let source = serde_json::to_value(EngineRequest::SourceOnly {
            request_version: REQUEST_VERSION,
            path: concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../tests/fixtures/c/profile/main.c"
            )
            .into(),
        })
        .unwrap();
        let profile = serde_json::to_value(EngineRequest::ProfileTrace {
            request_version: REQUEST_VERSION,
            path: "main.c".into(),
            profile: BuildProfile {
                language: Language::Gnu17,
                target: "x86_64-unknown-linux-gnu".into(),
                directory: "/project".into(),
                include_roots: vec![],
                macros: vec![],
                files: vec![VirtualFile {
                    path: "main.c".into(),
                    content: "int n;\n".into(),
                }],
            },
        })
        .unwrap();
        for valid in [&source, &profile] {
            assert!(Engine::call_abi(&valid.to_string()).is_ok());
        }
        // In particular, don't silently treat profile:{} as absent for source_only.
        for (valid, key, value) in [
            (&source, "profile", json!({})),
            (&source, "unrelated", json!(true)),
            (&profile, "unrelated", json!(true)),
            (&profile, "request_version", json!(1)),
        ] {
            let mut request = valid.clone();
            request[key] = value;
            assert!(
                matches!(
                    Engine::call_abi(&request.to_string()),
                    Err(BridgeError::Engine { code: 1, .. })
                ),
                "{key}"
            );
        }
        let mut missing_profile = profile;
        missing_profile.as_object_mut().unwrap().remove("profile");
        assert!(matches!(
            Engine::call_abi(&missing_profile.to_string()),
            Err(BridgeError::Engine { code: 1, .. })
        ));
    }

    #[test]
    fn source_snapshot_version_error_is_propagated_without_real_path_fallback() {
        use serde_json::{Value, json};

        let error = Engine::analyze_request(Engine::source_snapshot_request("x\r\n"), |wire| {
            assert_eq!(
                serde_json::from_str::<Value>(wire).unwrap(),
                json!({"request_version":3,"mode":"source_snapshot","content":"x\r\n"})
            );
            // Simulate the existing v2 engine's request version check. The
            // adapter has exactly one ABI call and no path to fall back to.
            Err(BridgeError::Engine {
                code: 1,
                message: "unsupported request_version".into(),
            })
        })
        .unwrap_err();
        assert!(matches!(error, BridgeError::Engine { code: 1, message }
            if message == "unsupported request_version"));
    }

    #[test]
    fn source_snapshot_abi_rejects_invalid_shapes_and_encodings() {
        fn rejected(raw: &[u8]) -> String {
            let request = CString::new(raw).unwrap();
            // Seed the out pointer so a failure must actually clear it.
            let mut result = std::ptr::dangling_mut::<c_char>();
            // SAFETY: The bytes are NUL-terminated and result points to an
            // initialized writable pointer. The ABI does not dereference the
            // starting value; it clears it before validation.
            let status = unsafe { lcm_analyze_file(request.as_ptr(), &mut result) };
            if status.code == 0 && !result.is_null() {
                // SAFETY: Success hands ownership of the engine allocation to us.
                unsafe { lcm_free_string(result) };
                panic!("unexpected success for {raw:?}");
            }
            assert_eq!(status.code, 1, "expected invalid request for {raw:?}");
            assert!(result.is_null());
            // SAFETY: The status message has static lifetime and is NUL-terminated.
            unsafe { CStr::from_ptr(status.message) }
                .to_str()
                .unwrap()
                .to_owned()
        }

        for bad in [
            r#"{"request_version":3,"mode":"source_snapshot","content":"","path":"main.c"}"#,
            r#"{"request_version":3,"mode":"source_snapshot","content":"","profile":{}}"#,
            r#"{"request_version":3,"mode":"source_snapshot","content":"","other":false}"#,
            r#"{"request_version":3,"mode":"source_snapshot","path":"main.c"}"#,
            r#"{"request_version":3,"mode":"source_snapshot"}"#,
            r#"{"request_version":3,"content":""}"#,
            r#"{"mode":"source_snapshot","content":""}"#,
            r#"{"request_version":3,"mode":"source_snapshot","content":null}"#,
            r#"{"request_version":3,"mode":"source_snapshot","content":9}"#,
            r#"{"request_version":3,"mode":true,"content":""}"#,
            r#"{"request_version":"3","mode":"source_snapshot","content":""}"#,
            r#"{"request_version":3.0,"mode":"source_snapshot","content":""}"#,
            r#"{"request_version":+3,"mode":"source_snapshot","content":""}"#,
            r#"{"request_version":03,"mode":"source_snapshot","content":""}"#,
            r#"{"request_version":3,"mode":"source_only","path":"main.c"}"#,
            r#"{"request_version":3,"mode":"profile_trace","path":"main.c","profile":{}}"#,
            r#"{"request_version":2,"mode":"source_snapshot","content":""}"#,
            r#"{"request_version":3,"mode":"source_snapshot","content":"a","c\u006fntent":"b"}"#,
            r#"{"request_version":3,"mode":"source_snapshot","content":"before\u0000after"}"#,
            r#"{"request_version":3,"mode":"source_snapshot","content":"\ud800"}"#,
            r#"{"request_version":3,"mode":"source_snapshot","content":"\udc00"}"#,
            r#"{"request_version":3,"mode":"source_snapshot","content":"\ud800\u0041"}"#,
        ] {
            rejected(bad.as_bytes());
        }
        for bytes in [&b"\xC0\x80"[..], &b"\xED\xA0\x80"[..], &b"\xF0\x9F"[..]] {
            let mut invalid =
                br#"{"request_version":3,"mode":"source_snapshot","content":""#.to_vec();
            invalid.extend_from_slice(bytes);
            invalid.extend_from_slice(b"\"}");
            assert_eq!(rejected(&invalid), "request is not valid JSON");
        }

        // A valid surrogate pair, a literal U+FFFD, and the characters '\u'
        // escaped as text are distinct from malformed UTF-16 escapes.
        let escaped = Engine::call_abi(
            r#"{"request_version":3,"mode":"source_snapshot","content":"/* \ud83d\udca1 \ufffd \\ud800 */"}"#,
        )
        .unwrap();
        let literal = Engine::load()
            .unwrap()
            .analyze_source_snapshot("/* 💡 � \\ud800 */")
            .unwrap();
        assert_eq!(
            serde_json::from_str::<SourceOnlyResult>(&escaped).unwrap(),
            literal
        );
    }

    #[test]
    fn source_snapshot_limit_is_in_decoded_bytes() {
        const MAX: usize = 32 * 1024 * 1024;
        let mut content = String::with_capacity(MAX + 1);
        content.push_str("/*");
        for _ in 0..(MAX - 4) / 2 {
            content.push('é');
        }
        content.push_str("*/");
        assert_eq!(content.len(), MAX);
        let engine = Engine::load().unwrap();
        let boundary = engine.analyze_source_snapshot(&content).unwrap();
        assert!(boundary.profile.is_none());
        content.push(' ');
        assert!(matches!(engine.analyze_source_snapshot(&content),
            Err(BridgeError::Engine {code: 1, message}) if message == "source snapshot exceeds 32 MiB"));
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
        check::<EngineRequest<'_>>(
            "engine-request.schema.json",
            SchemaSettings::default().for_serialize(),
        );
        check::<SourceOnlyResult>("engine-result.schema.json", SchemaSettings::default());
    }
}
