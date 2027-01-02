//! The one error type of the CLI (FR-036, ADR-007, `docs/agent-integration.md`
//! §2.3). Every failure after the process starts becomes a [`Failure`], which
//! `main` reports as a single stdout envelope plus one stderr line.

use serde_json::{Value, json};

use crate::completeness::Completeness;

/// 入力・設定・使用法エラー。
pub(crate) const EXIT_USAGE: u8 = 10;
/// 解析エラー。
pub(crate) const EXIT_ANALYSIS: u8 = 20;
/// 品質ゲート違反（`--require-complete`の未完了）。
pub(crate) const EXIT_GATE: u8 = 30;
/// `--cache-verify`で、キャッシュの結果が解析し直した結果と違う（ADR-056）。
pub(crate) const EXIT_VERIFICATION: u8 = 31;
/// ベーススナップショット不一致（FR-024）。
pub(crate) const EXIT_BASE_MISMATCH: u8 = 32;
/// 保存・出力エラー。
pub(crate) const EXIT_OUTPUT: u8 = 40;

#[derive(Debug)]
pub(crate) struct Failure {
    pub(crate) exit: u8,
    /// Stable snake_case code, one per distinct cause (§2.3).
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) details: Value,
}

impl Failure {
    pub(crate) fn input(code: &'static str, message: impl Into<String>, details: Value) -> Self {
        Self {
            exit: EXIT_USAGE,
            code,
            message: message.into(),
            details,
        }
    }

    pub(crate) fn analysis(message: impl Into<String>) -> Self {
        Self {
            exit: EXIT_ANALYSIS,
            code: "analysis_failed",
            message: message.into(),
            details: json!({}),
        }
    }

    /// `--require-complete` and the result has `not_available` or `unknown` values.
    pub(crate) fn incomplete(found: &Completeness) -> Self {
        Self {
            exit: EXIT_GATE,
            code: "incomplete_result",
            message: format!(
                "--require-complete: {} values are not_available and {} are unknown, in {} files; {} build profiles have a database entry or a file without a result",
                found.not_available,
                found.unknown,
                found.files.len(),
                found.unusable_profiles.len()
            ),
            details: json!({
                "not_available": found.not_available,
                "unknown": found.unknown,
                "files": found.files,
                "unusable_profiles": found.unusable_profiles,
            }),
        }
    }

    /// `lcm impact`, `lcm variables` and `lcm layout` read what the build
    /// profiles saw; a snapshot without one has no answer (ADR-103). `what`
    /// is what the command reads.
    pub(crate) fn build_profile_required(snapshot: i64, what: &str) -> Self {
        Self::input(
            "build_profile_required",
            format!(
                "snapshot {snapshot} has no build profile, and {what} are facts of a build \
                 profile: analyze again with --compile-commands"
            ),
            json!({"snapshot": snapshot}),
        )
    }

    /// A configuration file that cannot be used (ADR-023). `key` is the offending
    /// key, e.g. `analysis.exclude` or `profiles[0].name`; null for the whole file.
    pub(crate) fn invalid_config(
        path: &std::path::Path,
        key: Option<&str>,
        message: impl Into<String>,
    ) -> Self {
        Self::input(
            "invalid_config",
            message,
            json!({"path": path.to_string_lossy(), "key": key}),
        )
    }

    /// `lcm compare` of snapshots written with different versions, without
    /// `--allow-incompatible` (FR-024).
    pub(crate) fn base_mismatch(
        base: i64,
        head: i64,
        incompatibilities: &[lcm_core::Incompatibility],
    ) -> Self {
        Self {
            exit: EXIT_BASE_MISMATCH,
            code: "base_snapshot_mismatch",
            message: format!(
                "snapshots {base} and {head} differ in {} versions; --allow-incompatible compares them anyway",
                incompatibilities.len()
            ),
            details: json!({
                "base_snapshot_id": base,
                "head_snapshot_id": head,
                "incompatibilities": incompatibilities,
            }),
        }
    }

    /// `lcm impact --base` of snapshots without a build profile of the same name
    /// (ADR-119).
    pub(crate) fn no_common_profile(base: i64, head: i64) -> Self {
        Self {
            exit: EXIT_BASE_MISMATCH,
            code: "base_snapshot_mismatch",
            message: format!("snapshots {base} and {head} have no build profile in common"),
            details: json!({
                "base_snapshot_id": base,
                "head_snapshot_id": head,
                "incompatibilities": [],
            }),
        }
    }

    /// The engine's child process cannot be used, whatever the input (ADR-097).
    pub(crate) fn engine(message: impl Into<String>) -> Self {
        Self {
            exit: EXIT_OUTPUT,
            code: "engine_error",
            message: message.into(),
            details: json!({}),
        }
    }

    /// The translation-unit cache cannot be read or written (ADR-056): a
    /// storage failure, not an analysis result.
    pub(crate) fn cache(message: impl Into<String>) -> Self {
        Self {
            exit: EXIT_OUTPUT,
            code: "cache_error",
            message: message.into(),
            details: json!({}),
        }
    }

    /// `--cache-verify`: the cache's result of a unit differs from the engine's
    /// (ADR-056). The cache's entry is replaced by the engine's result.
    pub(crate) fn verification_mismatch(
        stage: &str,
        path: &str,
        build_profile_id: Option<&str>,
    ) -> Self {
        let profile = build_profile_id
            .map(|id| format!(" in build profile {id}"))
            .unwrap_or_default();
        Self {
            exit: EXIT_VERIFICATION,
            code: "verification_mismatch",
            message: format!(
                "--cache-verify: the cached result of {path}{profile} differs from the analysis (stage {stage})"
            ),
            details: json!({"stage": stage, "path": path, "build_profile_id": build_profile_id}),
        }
    }

    pub(crate) fn storage(message: impl Into<String>, details: Value) -> Self {
        Self {
            exit: EXIT_OUTPUT,
            code: "storage_error",
            message: message.into(),
            details,
        }
    }

    /// A storage failure: `action` failed in the `--db` file, or in the temporary
    /// database of an analysis without `--db`, whose `path` is null.
    pub(crate) fn storage_at(
        db: Option<&std::path::Path>,
        action: &str,
        err: &dyn std::fmt::Display,
    ) -> Self {
        match db {
            Some(db) => Self::storage(
                format!("cannot {action} in {}: {err}", db.display()),
                json!({"path": db.to_string_lossy()}),
            ),
            None => Self::storage(
                format!("cannot {action} in a temporary database: {err}"),
                json!({"path": null}),
            ),
        }
    }

    /// A clap parse error. `--help` and `--version` never come here.
    pub(crate) fn usage(err: &clap::Error) -> Self {
        let code = if err.kind() == clap::error::ErrorKind::ArgumentConflict {
            "conflicting_options"
        } else {
            "usage_error"
        };
        let text = err.to_string();
        let message = text.strip_prefix("error: ").unwrap_or(&text).trim_end();
        Self::input(code, message, json!({}))
    }
}

impl From<crate::source_list::InputError> for Failure {
    fn from(err: crate::source_list::InputError) -> Self {
        Self::input(
            err.code,
            err.message,
            json!({"line": err.line, "first_line": err.first_line}),
        )
    }
}
