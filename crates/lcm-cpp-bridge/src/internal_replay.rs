//! Private ABI transfer for #43. No public schema, CLI consumer or eligibility.
// The only consumer today is the crate's ABI contract tests. Keep this module
// compiled in ordinary builds, but do not expose it to downstream crates.
#![allow(dead_code)]

use super::{
    BridgeError, BuildProfile, Engine, EngineDiagnostic, EngineFunction, EngineValue, Measurement,
    Scope,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::hash::Hash;

// The v7 common record has exactly this independent S/P inventory. The v6
// reader and its schema intentionally keep their existing contract.
const REQUEST_VERSION: u32 = 4;
const REQUEST_MODE: &str = "profile_replay";
const RESULT_VERSION: u32 = 7;

const COMMON_VALUES: [(&str, Scope); 8] = [
    ("LOC", Scope::S),
    ("BLOC", Scope::S),
    ("CLOC", Scope::S),
    ("SLOC", Scope::S),
    ("PP_BRANCH_COUNT", Scope::P),
    ("PP_ELIF_COUNT", Scope::P),
    ("PP_DEPTH", Scope::P),
    ("P_COMPLEXITY", Scope::P),
];

#[cfg(test)]
#[path = "internal_replay_schema.rs"]
mod schema;

#[derive(Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[cfg_attr(
    test,
    schemars(deny_unknown_fields, rename = "InternalProfileReplayRequest")
)]
struct Request<'a> {
    #[cfg_attr(test, schemars(schema_with = "schema::request_version"))]
    request_version: u32,
    #[cfg_attr(test, schemars(schema_with = "schema::request_mode"))]
    mode: &'static str,
    main: &'a str,
    profile: &'a BuildProfile,
}

pub(crate) fn analyze(
    _engine: &Engine,
    main: &str,
    profile: &BuildProfile,
) -> Result<ResultRecord, BridgeError> {
    exchange(main, profile, Engine::call_abi_bytes)
}

fn exchange(
    main: &str,
    profile: &BuildProfile,
    call: impl FnOnce(&str) -> Result<Vec<u8>, BridgeError>,
) -> Result<ResultRecord, BridgeError> {
    let request = Request {
        request_version: REQUEST_VERSION,
        mode: REQUEST_MODE,
        main,
        profile,
    };
    let wire = serde_json::to_string(&request).expect("request serializes");
    // Exactly one ABI call. In particular, propagate a legacy engine's v4
    // rejection; never retry with a path, v2 or v3.
    let bytes = call(&wire)?;
    let text = std::str::from_utf8(&bytes).map_err(|err| invalid(err.to_string()))?;
    let result: ResultRecord =
        serde_json::from_str(text).map_err(|err| invalid(err.to_string()))?;
    result.validate()?;
    Ok(result)
}

fn invalid(message: impl Into<String>) -> BridgeError {
    BridgeError::InvalidResult(message.into())
}

#[derive(Debug, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, schemars(rename = "InternalProfileReplayResult"))]
pub(crate) struct ResultRecord {
    #[cfg_attr(test, schemars(schema_with = "schema::result_version"))]
    result_version: u32,
    clang_version: String,
    #[cfg_attr(test, schemars(regex(pattern = "^sha256:[a-f0-9]{64}$")))]
    input_hash: String,
    #[cfg_attr(test, schemars(schema_with = "schema::common_values"))]
    values: Vec<EngineValue>,
    functions: Vec<EngineFunction>,
    diagnostics: Vec<EngineDiagnostic>,
    replay: Replay,
}

macro_rules! wire_enum {
    ($name:ident { $($variant:ident),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Hash)]
        #[cfg_attr(test, derive(schemars::JsonSchema))]
        #[serde(rename_all = "snake_case")]
        enum $name { $($variant),+ }
    };
}
wire_enum!(Frontend {
    NotRun,
    EndedWithoutError,
    EndedWithError
});
wire_enum!(TargetInitialization {
    NotAttempted,
    Initialized,
    ClangUnknownTriple,
    FailedUnclassified
});
wire_enum!(RootKind {
    Directory,
    HeaderMap,
    Framework,
    Unknown
});
wire_enum!(QualificationState { Excluded, Unproven });
wire_enum!(Exclusion {
    FrontendError,
    NonportableLookup,
    FileMacroExpansion,
    SourceLocationExpression,
    IncludeNextDirective,
    HasIncludeNextExpansion
});
wire_enum!(ProofGap {
    CapabilityAuditMissing,
    FrontendNotRun,
    SourceLocationWatcherNotInstalled,
    RetainedAstWalkNotRun,
    RetainedAstWalkInterrupted,
    PragmaHandlerUnproven,
    SourceLocationTokenCandidate
});
wire_enum!(Gate {
    NotEvaluated,
    Failed,
    Passed
});

#[derive(Debug, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
struct Replay {
    frontend: Frontend,
    settings: Settings,
    qualification: Qualification,
    source_formula: String,
    effective_formula: String,
    ast_observed: bool,
    correspondence_observed: bool,
    effective: Vec<Effective>,
    pairs: Vec<Pair>,
    // One D record per S function; the S↔E link is only the explicit Pair.
    differences: Vec<Difference>,
}

#[derive(Debug, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
struct Settings {
    target: Target,
    requested_roots: Vec<String>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    #[cfg_attr(test, schemars(required, schema_with = "schema::nullable::<Vfs>"))]
    vfs: Option<Vfs>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    #[cfg_attr(
        test,
        schemars(required, schema_with = "schema::nullable::<Preprocessor>")
    )]
    preprocessor: Option<Preprocessor>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    #[cfg_attr(
        test,
        schemars(required, schema_with = "schema::nullable::<ExternalSources>")
    )]
    external_sources: Option<ExternalSources>,
}
#[derive(Debug, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
struct Target {
    requested: String,
    initialization: TargetInitialization,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    #[cfg_attr(test, schemars(required, schema_with = "schema::nullable::<String>"))]
    actual: Option<String>,
}
#[derive(Debug, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
struct Vfs {
    snapshot_in_memory: bool,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    #[cfg_attr(test, schemars(required, schema_with = "schema::nullable::<String>"))]
    working_directory: Option<String>,
}
#[derive(Debug, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
struct Preprocessor {
    gnu_c17: bool,
    modules: bool,
    implicit_modules: bool,
    pragmas_enabled: bool,
    roots: Vec<Root>,
}
#[derive(Debug, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
struct Root {
    kind: RootKind,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    #[cfg_attr(test, schemars(required, schema_with = "schema::nullable::<String>"))]
    path: Option<String>,
}
#[derive(Debug, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
struct ExternalSources {
    ast: bool,
    sema: bool,
    preprocessor: bool,
}
#[derive(Debug, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
struct Qualification {
    state: QualificationState,
    exclusions: Vec<Exclusion>,
    proof_gaps: Vec<ProofGap>,
}
#[derive(Debug, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
struct Effective {
    name: String,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    #[cfg_attr(test, schemars(required, schema_with = "schema::nullable::<Origins>"))]
    observed: Option<Origins>,
    coverage_issue_count: u64,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    #[cfg_attr(test, schemars(required, schema_with = "schema::nullable::<i64>"))]
    exact: Option<i64>,
}
#[derive(Debug, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
struct Origins {
    source: i64,
    macro_body: i64,
    builtin_or_generated: i64,
    unresolved: i64,
}
#[derive(Debug, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
struct Pair {
    source_index: usize,
    effective_index: usize,
}
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
struct Difference {
    #[serde(deserialize_with = "Deserialize::deserialize")]
    #[cfg_attr(test, schemars(required, schema_with = "schema::nullable::<i64>"))]
    value: Option<i64>,
    gates: Gates,
}
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
struct Gates {
    ast_observed: Gate,
    correspondence_observed: Gate,
    unique_pair: Gate,
    source_exact: Gate,
    effective_observed: Gate,
    effective_exact: Gate,
    source_formula_present: Gate,
    effective_formula_present: Gate,
    same_formula: Gate,
}

impl Gate {
    fn from_fact(fact: bool) -> Self {
        if fact { Self::Passed } else { Self::Failed }
    }
    fn when(reached: bool, fact: bool) -> Self {
        if reached {
            Self::from_fact(fact)
        } else {
            Self::NotEvaluated
        }
    }
}

impl ResultRecord {
    fn validate(&self) -> Result<(), BridgeError> {
        if self.result_version != RESULT_VERSION {
            return Err(invalid(format!(
                "unsupported result_version {}",
                self.result_version
            )));
        }
        if self.clang_version.is_empty()
            || !self
                .input_hash
                .strip_prefix("sha256:")
                .is_some_and(|digits| {
                    digits.len() == 64
                        && digits
                            .bytes()
                            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
                })
        {
            return Err(invalid("invalid v7 common source facts"));
        }
        if self.values.len() != COMMON_VALUES.len()
            || self
                .values
                .iter()
                .zip(COMMON_VALUES)
                .any(|(row, (id, scope))| row.metric_id != id || row.scope != scope)
        {
            return Err(invalid("incorrect v7 common S/P inventory or order"));
        }
        let replay = &self.replay;
        replay.validate_stage()?;
        for e in &replay.effective {
            let total = e
                .observed
                .as_ref()
                .map(|o| {
                    [o.source, o.macro_body, o.builtin_or_generated, o.unresolved]
                        .into_iter()
                        .try_fold(0_i64, |sum, n| {
                            (n >= 0).then(|| sum.checked_add(n)).flatten()
                        })
                        .filter(|&sum| sum > 0)
                        .ok_or_else(|| invalid("invalid v7 E observation"))
                })
                .transpose()?;
            if e.exact != total.filter(|_| e.coverage_issue_count == 0) {
                return Err(invalid("v7 E exact value disagrees with its observation"));
            }
        }
        if self.functions.len() != replay.differences.len() {
            return Err(invalid("v7 D rows do not cover the S functions"));
        }
        let mut paired = vec![None; self.functions.len()];
        let mut used_effective = HashSet::new();
        for pair in &replay.pairs {
            let Some(slot) = paired.get_mut(pair.source_index) else {
                return Err(invalid("v7 pair has an invalid S index"));
            };
            if pair.effective_index >= replay.effective.len()
                || slot.replace(pair.effective_index).is_some()
                || !used_effective.insert(pair.effective_index)
            {
                return Err(invalid("v7 pair is out of range or not one-to-one"));
            }
        }
        for ((source, &effective), actual) in
            self.functions.iter().zip(&paired).zip(&replay.differences)
        {
            let s = match source.s_complexity {
                Measurement::Available { value } if value > 0 => Some(value),
                Measurement::Available { .. } => return Err(invalid("invalid v7 S complexity")),
                Measurement::Unknown { .. } => None,
            };
            let expected =
                replay.expected_difference(s, effective.map(|index| &replay.effective[index]))?;
            if *actual != expected {
                return Err(invalid("v7 D value or independent gates are inconsistent"));
            }
        }
        Ok(())
    }
}

fn distinct<T: Eq + Hash>(values: &[T]) -> bool {
    values.iter().collect::<HashSet<_>>().len() == values.len()
}

impl Replay {
    fn validate_stage(&self) -> Result<(), BridgeError> {
        let q = &self.qualification;
        let started = self.frontend != Frontend::NotRun;
        let error = self.frontend == Frontend::EndedWithError;
        let clean = self.frontend == Frontend::EndedWithoutError;
        let settings = &self.settings;
        let initialized = settings.target.initialization == TargetInitialization::Initialized;
        // The combined producer installs the watcher before ParseAST and only
        // walks retained expressions after error-free completion. Failures
        // after entry can still retain callback and watched-token prefixes.
        let has_gap = |gap| q.proof_gaps.contains(&gap);
        let gaps_match_stage = has_gap(ProofGap::FrontendNotRun) != started
            && has_gap(ProofGap::SourceLocationWatcherNotInstalled) != started
            && has_gap(ProofGap::RetainedAstWalkNotRun) != clean
            && (clean || !has_gap(ProofGap::RetainedAstWalkInterrupted))
            && (started
                || !(has_gap(ProofGap::PragmaHandlerUnproven)
                    || has_gap(ProofGap::SourceLocationTokenCandidate)));
        if !distinct(&q.exclusions)
            || !distinct(&q.proof_gaps)
            || !q.proof_gaps.contains(&ProofGap::CapabilityAuditMissing)
            || !gaps_match_stage
            || q.exclusions.contains(&Exclusion::FrontendError) != error
            || (q.state == QualificationState::Excluded) == q.exclusions.is_empty()
            || (!clean && q.exclusions.contains(&Exclusion::SourceLocationExpression))
            || (!started && !q.exclusions.is_empty())
            || settings.target.requested.is_empty()
            || settings
                .target
                .actual
                .as_ref()
                .is_some_and(String::is_empty)
            || settings.target.initialization == TargetInitialization::NotAttempted
            || initialized != settings.target.actual.is_some()
            || initialized != started
            || settings.vfs.is_some() != started
            || settings.preprocessor.is_some() != started
            || settings.external_sources.is_some() != started
            || self.ast_observed != clean
            || (self.correspondence_observed && !self.ast_observed)
            || (!self.correspondence_observed && !self.pairs.is_empty())
            || (!self.ast_observed && !self.effective.is_empty())
        {
            return Err(invalid(
                "inconsistent v7 frontend, target or qualification stage",
            ));
        }
        Ok(())
    }

    fn expected_difference(
        &self,
        source: Option<i64>,
        effective: Option<&Effective>,
    ) -> Result<Difference, BridgeError> {
        let s_formula = !self.source_formula.is_empty();
        let e_formula = !self.effective_formula.is_empty();
        let same_formula = self.source_formula == self.effective_formula;
        let paired = effective.is_some();
        let observed = effective.is_some_and(|e| e.observed.is_some());
        let exact = effective.and_then(|e| e.exact);
        let gates = Gates {
            ast_observed: Gate::from_fact(self.ast_observed),
            correspondence_observed: Gate::when(self.ast_observed, self.correspondence_observed),
            unique_pair: Gate::when(self.correspondence_observed, paired),
            source_exact: Gate::from_fact(source.is_some()),
            effective_observed: Gate::when(paired, observed),
            effective_exact: Gate::when(observed, exact.is_some()),
            source_formula_present: Gate::from_fact(s_formula),
            effective_formula_present: Gate::when(paired, e_formula),
            same_formula: Gate::when(paired && s_formula && e_formula, same_formula),
        };
        let value = match (source, exact, gates.same_formula) {
            (Some(s), Some(e), Gate::Passed) => {
                Some(e.checked_sub(s).ok_or_else(|| invalid("v7 D overflow"))?)
            }
            _ => None,
        };
        Ok(Difference { value, gates })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::{Language, VirtualFile};
    use serde_json::{Value, json};
    use std::ffi::CString;
    use std::ptr;

    const TARGET: &str = "x86_64-unknown-linux-gnu";
    const MAIN: &str = "src/main.c";
    const FUNCTION: &str = "int f(void) { return 0; }\r\n";

    fn profile(content: &str) -> BuildProfile {
        BuildProfile {
            language: Language::Gnu17,
            target: TARGET.into(),
            directory: "/project".into(),
            include_roots: vec!["inc".into()],
            macros: vec![],
            files: vec![VirtualFile {
                path: MAIN.into(),
                content: content.into(),
            }],
        }
    }

    fn wire(profile: &BuildProfile) -> String {
        json!({"request_version":4,"mode":"profile_replay","main":MAIN,"profile":profile})
            .to_string()
    }

    fn rejected(raw: impl AsRef<[u8]>) {
        let raw = CString::new(raw.as_ref()).unwrap();
        let mut result = ptr::null_mut();
        // SAFETY: valid C string and writable out slot, per ABI v1.
        let status = unsafe { crate::lcm_analyze_file(raw.as_ptr(), &mut result) };
        let result_was_null = result.is_null();
        if !result_was_null {
            // SAFETY: free any unexpected result from this ABI call just once.
            unsafe { crate::lcm_free_string(result) };
        }
        assert_eq!(
            status.code,
            1,
            "invalid v4 accepted or returned a non-request error: {:.256}",
            raw.to_string_lossy()
        );
        assert!(result_was_null, "invalid requests return no owned string");
    }

    #[test]
    fn v4_fixed_input_shape_and_spelling_are_strict_without_changing_v2_v3() {
        let p = profile(FUNCTION);
        let base = wire(&p);
        for (original, replacement) in [
            (r#""request_version":4"#, r#""request_version":4.0"#),
            (r#""request_version":4"#, r#""request_version":4e0"#),
            (
                r#""request_version":4"#,
                r#""request_version":4,"request_versi\u006fn":4"#,
            ),
            (
                r#""main":"src/main.c""#,
                r#""main":"src/main.c","m\u0061in":"src/main.c""#,
            ),
            (
                r#""language":"gnu17""#,
                r#""language":"gnu17","languag\u0065":"gnu17""#,
            ),
            (
                r#""macros":[]"#,
                r#""macros":[{"op":"undef","name":"A","n\u0061me":"B"}]"#,
            ),
            (
                r#""path":"src/main.c""#,
                r#""path":"src/main.c","p\u0061th":"src/main.c""#,
            ),
            (
                r#""path":"src/main.c""#,
                r#""path":"src/main.c","extra":[]"#,
            ),
            (r#""main":"src/main.c""#, r#""path":"src/main.c""#),
            (r#""main":"src/main.c""#, r#""main":"missing.c""#),
            (r#""main":"src/main.c""#, r#""main":null"#),
            (
                r#""main":"src/main.c""#,
                r#""main":"src/main.c","content":"second body""#,
            ),
            (r#""target":"x86_64-unknown-linux-gnu""#, r#""target":"""#),
            (r#""target":"x86_64-unknown-linux-gnu""#, r#""target":[]"#),
            (r#""language":"gnu17""#, r#""language":"c17""#),
            (r#"\r\n"#, r#"\u0000"#),
            (r#"\r\n"#, r#"\ud800"#),
            (r#"\r\n"#, r#"\udc00"#),
            (r#"\r\n"#, r#"\ud800\u0041"#),
        ] {
            assert!(base.contains(original), "bad test mutation {original}");
            rejected(base.replace(original, replacement));
        }
        let mut bad_utf8 = base.into_bytes();
        let byte = bad_utf8.iter_mut().find(|c| **c == b'}').unwrap();
        // Invalid UTF-8 within the JSON string, not malformed JSON punctuation.
        *byte = 0xff;
        rejected(bad_utf8);

        let engine = Engine::load().unwrap();
        let content = "\u{feff}/* λ 👋 \\u0000 */\r\nint f(void) { return 0; }";
        let actual = analyze(&engine, MAIN, &profile(content)).unwrap();
        let snapshot = engine.analyze_source_snapshot(content).unwrap();
        let v2 = engine.observe_profile(MAIN, profile(content)).unwrap();
        assert_eq!(
            (
                snapshot.result_version,
                v2.result_version,
                actual.result_version
            ),
            (6, 6, 7)
        );
        assert_eq!(actual.input_hash, snapshot.input_hash);
        assert_eq!(actual.values, snapshot.values);
        assert_eq!(actual.functions, snapshot.functions);
        assert_eq!(actual.diagnostics, snapshot.diagnostics);
        assert_eq!(v2.input_hash, snapshot.input_hash);
        assert!(v2.profile.is_some() && snapshot.profile.is_none());
        let escaped = wire(&profile(content)).replace('👋', r"\ud83d\udc4b");
        let response = Engine::call_abi(&escaped).unwrap();
        let result: ResultRecord = serde_json::from_str(&response).unwrap();
        result.validate().unwrap();
        assert_eq!(result.input_hash, actual.input_hash);
    }

    #[test]
    fn v4_counts_decoded_bytes_across_files_and_accepts_the_exact_limits() {
        let mut p = profile("");
        p.target = "unknown-unknown-unknown".into();
        let engine = Engine::load().unwrap();
        for i in 1..4096 {
            p.files.push(VirtualFile {
                path: format!("inc/{i}.h"),
                content: String::new(),
            });
        }
        analyze(&engine, MAIN, &p).unwrap();
        p.files.push(VirtualFile {
            path: "inc/overflow.h".into(),
            content: String::new(),
        });
        rejected(wire(&p));
        p.files.truncate(2);
        // Non-ASCII data contributes UTF-8 bytes, not UTF-16 units. The
        // unsupported target preserves source facts, but never parses the TU.
        p.files[1].content = "λ".repeat((32 * 1024 * 1024 - 2) / 2);
        p.files[0].content = "\r\n".into();
        let result = analyze(&engine, MAIN, &p).unwrap();
        assert_eq!(result.replay.frontend, Frontend::NotRun);
        p.files[0].content.push(' ');
        rejected(wire(&p));
    }

    #[test]
    fn v7_distinguishes_zero_difference_from_unproved_and_failed_frontends() {
        let engine = Engine::load().unwrap();
        // The earlier inactive definition exists only in S; list position
        // cannot identify the later active function's E evidence.
        let mut p = profile(&format!(
            "#include <h.h>\n#pragma once\n#if 0\nint inactive(void) {{ return 1; }}\n#endif\n{FUNCTION}"
        ));
        p.files.push(VirtualFile {
            path: "inc/h.h".into(),
            content: "/* ordinary header */\n".into(),
        });
        let result = analyze(&engine, MAIN, &p).unwrap();
        let r = &result.replay;
        assert_eq!(r.frontend, Frontend::EndedWithoutError);
        assert_eq!(r.qualification.state, QualificationState::Unproven);
        assert!(
            r.qualification
                .proof_gaps
                .contains(&ProofGap::CapabilityAuditMissing)
        );
        assert!(
            r.qualification
                .proof_gaps
                .contains(&ProofGap::PragmaHandlerUnproven)
        );
        assert!(r.settings.preprocessor.as_ref().unwrap().pragmas_enabled);
        assert_eq!(result.functions[0].name, "inactive");
        assert_eq!(r.differences[0].value, None);
        assert_eq!(r.differences[1].value, Some(0));
        assert_eq!(r.pairs.len(), 1);
        assert_eq!(r.effective[r.pairs[0].effective_index].name, "f");
        assert_ne!(r.pairs[0].source_index, r.pairs[0].effective_index);

        for (prefix, target, frontend) in [
            ("#error pp failure\n", TARGET, Frontend::EndedWithError),
            (
                "int invalid = undeclared;\n",
                TARGET,
                Frontend::EndedWithError,
            ),
            ("", "unknown-unknown-unknown", Frontend::NotRun),
        ] {
            let content = format!("{prefix}{FUNCTION}");
            let mut p = profile(&content);
            p.target = target.into();
            let actual = analyze(&engine, MAIN, &p).unwrap();
            let snapshot = engine.analyze_source_snapshot(&content).unwrap();
            assert_eq!(actual.values, snapshot.values);
            assert_eq!(actual.functions, snapshot.functions);
            assert_eq!(actual.replay.frontend, frontend);
            assert_eq!(actual.replay.differences[0].value, None);
            assert_eq!(
                actual.replay.differences[0].gates.effective_observed,
                Gate::NotEvaluated
            );
            assert!(actual.replay.effective.is_empty() && actual.replay.pairs.is_empty());
        }
    }

    #[test]
    fn frozen_v7_zero_and_no_value_match_fixed_source_facts() {
        const ROOT: &str = "main.c";
        let source = Engine::load()
            .unwrap()
            .analyze_source_snapshot(FUNCTION)
            .unwrap();
        assert!(source.profile.is_none());
        for (label, target, request, response, frontend, difference) in [
            (
                "clean",
                TARGET,
                include_str!("../tests/fixtures/validated-profile/clean.v4.json"),
                include_bytes!("../tests/fixtures/validated-profile/clean.v7.json").as_slice(),
                Frontend::EndedWithoutError,
                Some(0),
            ),
            (
                "not-run",
                "unknown-unknown-unknown",
                include_str!("../tests/fixtures/validated-profile/not-run.v4.json"),
                include_bytes!("../tests/fixtures/validated-profile/not-run.v7.json").as_slice(),
                Frontend::NotRun,
                None,
            ),
        ] {
            let mut p = profile(FUNCTION);
            p.target = target.into();
            p.include_roots.clear();
            p.files[0].path = ROOT.into();
            let result = exchange(ROOT, &p, |sent| {
                assert_eq!(
                    sent.parse::<Value>().unwrap(),
                    request.parse::<Value>().unwrap(),
                    "{label}"
                );
                Ok(response.to_vec())
            })
            .unwrap();
            assert_eq!(result.input_hash, source.input_hash, "{label}");
            assert_eq!(result.values, source.values, "{label}");
            assert_eq!(result.functions, source.functions, "{label}");
            assert_eq!(result.diagnostics, source.diagnostics, "{label}");

            let replay = result.replay;
            assert_eq!(replay.frontend, frontend);
            assert_eq!(replay.qualification.state, QualificationState::Unproven);
            assert_eq!(replay.differences.len(), 1);
            assert_eq!(replay.differences[0].value, difference);
            if frontend == Frontend::EndedWithoutError {
                let [pair] = replay.pairs.as_slice() else {
                    panic!("expected one native pair")
                };
                assert_eq!((pair.source_index, pair.effective_index), (0, 0));
                let [effective] = replay.effective.as_slice() else {
                    panic!("expected one E definition")
                };
                assert_eq!(effective.name, source.functions[pair.source_index].name);
                assert_eq!(effective.exact, Some(1));
                assert_eq!(replay.differences[0].gates.same_formula, Gate::Passed);
            } else {
                assert!(replay.effective.is_empty() && replay.pairs.is_empty());
                assert_eq!(replay.differences[0].gates.unique_pair, Gate::NotEvaluated);
            }

            let mut altered: Value = serde_json::from_slice(response).unwrap();
            altered["replay"]["differences"][0]["value"] = if difference.is_some() {
                Value::Null
            } else {
                json!(0)
            };
            assert!(
                matches!(
                    exchange(ROOT, &p, |_| Ok(altered.to_string().into_bytes())),
                    Err(BridgeError::InvalidResult(_))
                ),
                "zero and missing D must not be interchangeable: {label}"
            );
        }
    }

    #[test]
    fn private_consumer_rejects_inconsistent_v7_without_a_second_abi_call() {
        let p = profile(FUNCTION);
        let error = exchange(MAIN, &p, |sent| {
            assert_eq!(
                sent.parse::<Value>().unwrap(),
                wire(&p).parse::<Value>().unwrap()
            );
            Err(BridgeError::Engine {
                code: 1,
                message: "unsupported request_version".into(),
            })
        })
        .unwrap_err();
        assert!(
            matches!(error, BridgeError::Engine { code: 1, message } if message == "unsupported request_version")
        );

        let native = Engine::call_abi_bytes(&wire(&p)).unwrap();
        let valid: Value = serde_json::from_slice(&native).unwrap();
        for (path, mutation) in [
            ("/result_version", json!(6)),
            ("/replay/frontend", json!("not_run")),
            ("/replay/settings/preprocessor", Value::Null),
            ("/replay/settings/target/actual", Value::Null),
            ("/replay/qualification/state", json!("eligible")),
            ("/replay/qualification/proof_gaps", json!([])),
            ("/replay/pairs/0/effective_index", json!(30)),
            ("/replay/effective/0/exact", json!(0)),
            ("/replay/effective/0/coverage_issue_count", json!(1)),
            ("/replay/effective/0/observed/source", json!(-1)),
            ("/replay/effective_formula", json!("other")),
            ("/replay/differences/0/value", Value::Null),
            ("/replay/differences/0/gates/unique_pair", json!("failed")),
        ] {
            let mut bad = valid.clone();
            *bad.pointer_mut(path).unwrap() = mutation;
            assert!(
                matches!(
                    exchange(MAIN, &p, |_| Ok(bad.to_string().into_bytes())),
                    Err(BridgeError::InvalidResult(_))
                ),
                "mutation at {path}"
            );
        }
        let mut bad = valid;
        let pairs = bad["replay"]["pairs"].as_array_mut().unwrap();
        pairs.push(pairs[0].clone());
        assert!(matches!(
            exchange(MAIN, &p, |_| Ok(bad.to_string().into_bytes())),
            Err(BridgeError::InvalidResult(_))
        ));
        assert!(matches!(
            exchange(MAIN, &p, |_| Ok(vec![0xff])),
            Err(BridgeError::InvalidResult(_))
        ));
    }

    #[test]
    fn v7_rejects_proof_gaps_that_disagree_with_frontend_reachability() {
        let mut refused = profile(FUNCTION);
        refused.target = "unknown-unknown-unknown".into();
        let native: Value =
            serde_json::from_slice(&Engine::call_abi_bytes(&wire(&refused)).unwrap()).unwrap();
        analyze(&Engine::load().unwrap(), MAIN, &refused).unwrap();
        for (reason, insert) in [
            ("source_location_token_candidate", true),
            ("pragma_handler_unproven", true),
            ("retained_ast_walk_interrupted", true),
            ("source_location_watcher_not_installed", false),
            ("retained_ast_walk_not_run", false),
        ] {
            let mut bad = native.clone();
            let gaps = bad["replay"]["qualification"]["proof_gaps"]
                .as_array_mut()
                .unwrap();
            if insert {
                assert!(!gaps.contains(&json!(reason)));
                gaps.push(json!(reason));
            } else {
                let length = gaps.len();
                gaps.retain(|row| row != reason);
                assert_eq!(gaps.len(), length - 1);
            }
            assert!(
                matches!(
                    exchange(MAIN, &refused, |_| Ok(bad.to_string().into_bytes())),
                    Err(BridgeError::InvalidResult(_))
                ),
                "unexpectedly accepted mutated reason {reason}"
            );
        }

        // Both failure paths can consume watched tokens and run callbacks
        // before failing; neither walks the retained AST afterwards.
        for error in ["#error stop in PP\n", "int bad = undeclared;\n"] {
            let p = profile(&format!(
                "#pragma once\nconst char *path(void) {{ return __builtin_FILE(); }}\n{error}"
            ));
            let replay = analyze(&Engine::load().unwrap(), MAIN, &p).unwrap().replay;
            assert_eq!(replay.frontend, Frontend::EndedWithError);
            let gaps = &replay.qualification.proof_gaps;
            assert!(gaps.contains(&ProofGap::SourceLocationTokenCandidate));
            assert!(gaps.contains(&ProofGap::PragmaHandlerUnproven));
            assert!(gaps.contains(&ProofGap::RetainedAstWalkNotRun));
            assert!(!gaps.contains(&ProofGap::SourceLocationWatcherNotInstalled));
            assert!(
                !replay
                    .qualification
                    .exclusions
                    .contains(&Exclusion::SourceLocationExpression)
            );
        }
    }

    #[test]
    fn v7_requires_every_common_measurement_in_the_fixed_order() {
        let p = profile(FUNCTION);
        let native: Value =
            serde_json::from_slice(&Engine::call_abi_bytes(&wire(&p)).unwrap()).unwrap();
        for change in ["empty", "duplicate", "swapped", "scope", "fewer", "more"] {
            let mut bad = native.clone();
            let values = bad["values"].as_array_mut().unwrap();
            match change {
                "empty" => values.clear(),
                "duplicate" => values[1] = values[0].clone(),
                "swapped" => values.swap(0, 1),
                "scope" => values[4]["scope"] = json!("S"),
                "fewer" => {
                    values.pop();
                }
                "more" => values.push(values[0].clone()),
                _ => unreachable!(),
            }
            assert!(
                matches!(
                    exchange(MAIN, &p, |_| Ok(bad.to_string().into_bytes())),
                    Err(BridgeError::InvalidResult(_))
                ),
                "unexpectedly accepted {change} common values"
            );
        }
    }
}
