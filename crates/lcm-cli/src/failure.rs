//! The one error type of the CLI (FR-036, ADR-007, `docs/agent-integration.md`
//! §2.3). Every failure after the process starts becomes a [`Failure`], which
//! `main` reports as a single stdout envelope plus one stderr line.

use serde_json::{Value, json};

/// 入力・設定・使用法エラー。
pub(crate) const EXIT_USAGE: u8 = 10;
/// 解析エラー。
pub(crate) const EXIT_ANALYSIS: u8 = 20;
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

    pub(crate) fn storage(message: impl Into<String>, details: Value) -> Self {
        Self {
            exit: EXIT_OUTPUT,
            code: "storage_error",
            message: message.into(),
            details,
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
