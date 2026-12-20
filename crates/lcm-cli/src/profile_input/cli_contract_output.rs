//! The adopted envelope mapping for the private path. Stage and reason are
//! selected from typed errors, never inferred from human-readable messages.

use std::io::Write;

use serde::Serialize;
use serde_json::json;

use crate::{
    EXIT_ANALYSIS, EXIT_OUTPUT, EXIT_USAGE, error_envelope, success_envelope, write_document,
};

use super::{Continuation, PrepareError, PreparedSource, ProfileInputError, ReadFailure};
use crate::profile_input::{
    explicit_vfs::AssemblyError,
    file_capture::CaptureError,
    profile_metadata::{Document, MetadataError},
    replay::AttemptError,
};

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Stage {
    Paths,
    Database,
    Manifest,
    CompileArguments,
    Display,
    MainCapture,
    DependencyCapture,
    ProfileObservation,
    FixedMainAnalysis,
    Projection,
}

impl From<Document> for Stage {
    fn from(doc: Document) -> Self {
        match doc {
            Document::Database => Self::Database,
            Document::Manifest => Self::Manifest,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Reason {
    InvalidPath,
    NotRegularFile,
    LimitExceeded,
    ShortRead,
    Io,
    InvalidUtf8,
    InvalidJson,
    Nul,
    InvalidDependency,
    InvalidArguments,
    UnsupportedArguments,
    UnverifiedTarget,
    InvalidDisplayPath,
    MainMismatch,
    InvalidCapture,
    DisallowedCaptureNode,
    CaptureAlias,
    UnsupportedCaptureRoot,
    EngineFailure,
    InvalidFixedMain,
    ProjectionFailure,
}

enum ErrorCode {
    InvalidProfileInput,
    ProfileInputFailed,
    UnsupportedProfile,
    AnalysisFailed,
}

impl ErrorCode {
    fn as_str(&self) -> &'static str {
        match self {
            Self::InvalidProfileInput => "invalid_profile_input",
            Self::ProfileInputFailed => "profile_input_failed",
            Self::UnsupportedProfile => "unsupported_profile",
            Self::AnalysisFailed => "analysis_failed",
        }
    }

    fn exit(&self) -> u8 {
        match self {
            Self::AnalysisFailed => EXIT_ANALYSIS,
            _ => EXIT_USAGE,
        }
    }
}

#[derive(Serialize)]
struct Details {
    stage: Stage,
    reason: Reason,
}

fn classify(error: &PrepareError) -> (ErrorCode, Details) {
    use ErrorCode::*;
    use Reason::*;
    let (code, stage, reason) = match error {
        PrepareError::Path(_) => (InvalidProfileInput, Stage::Paths, InvalidPath),
        PrepareError::Document { kind, source, .. } => {
            let (code, reason) = match source {
                ReadFailure::NotRegular => (ProfileInputFailed, NotRegularFile),
                ReadFailure::TooLarge { .. } => (InvalidProfileInput, LimitExceeded),
                ReadFailure::ShortRead { .. } => (ProfileInputFailed, ShortRead),
                ReadFailure::Io(_) => (ProfileInputFailed, Io),
            };
            (code, (*kind).into(), reason)
        }
        PrepareError::Projection(_) => (AnalysisFailed, Stage::Projection, ProjectionFailure),
        PrepareError::Input(error) => match error {
            ProfileInputError::Metadata(error) => {
                let (stage, reason) = match error {
                    MetadataError::ByteLimit(doc) => ((*doc).into(), LimitExceeded),
                    MetadataError::InvalidUtf8(doc) => ((*doc).into(), InvalidUtf8),
                    MetadataError::InvalidJson(doc, _) => ((*doc).into(), InvalidJson),
                    MetadataError::Nul(doc) => ((*doc).into(), Nul),
                    MetadataError::InvalidDependency { .. } => (Stage::Manifest, InvalidDependency),
                };
                (InvalidProfileInput, stage, reason)
            }
            ProfileInputError::InvalidCommand { .. } => (
                InvalidProfileInput,
                Stage::CompileArguments,
                InvalidArguments,
            ),
            ProfileInputError::UnsupportedCommand { .. } => (
                UnsupportedProfile,
                Stage::CompileArguments,
                UnsupportedArguments,
            ),
            ProfileInputError::UnverifiedTarget(_) => (
                UnsupportedProfile,
                Stage::CompileArguments,
                UnverifiedTarget,
            ),
            ProfileInputError::Replay(error) => match error {
                AttemptError::DisplayRoot(_) => (ProfileInputFailed, Stage::Display, Io),
                AttemptError::DisplayPath => {
                    (InvalidProfileInput, Stage::Display, InvalidDisplayPath)
                }
                AttemptError::MainCapture(error) => capture_error(error, Stage::MainCapture),
                AttemptError::Capture(error) => capture_error(error, Stage::DependencyCapture),
                AttemptError::ProfileEngine(_) => {
                    (AnalysisFailed, Stage::ProfileObservation, EngineFailure)
                }
                AttemptError::SnapshotEngine { .. } => {
                    (AnalysisFailed, Stage::FixedMainAnalysis, EngineFailure)
                }
                AttemptError::InvalidFixedMain(_) => {
                    (AnalysisFailed, Stage::FixedMainAnalysis, InvalidFixedMain)
                }
            },
        },
    };
    (code, Details { stage, reason })
}

fn capture_error(error: &CaptureError, stage: Stage) -> (ErrorCode, Stage, Reason) {
    use ErrorCode::*;
    use Reason::*;
    let (code, reason) = match error {
        CaptureError::MissingDependencyLeaf(_) | CaptureError::Io { .. } => {
            (ProfileInputFailed, Io)
        }
        CaptureError::DisallowedNode(_) => (ProfileInputFailed, DisallowedCaptureNode),
        CaptureError::Alias { .. } => (InvalidProfileInput, CaptureAlias),
        CaptureError::InvalidRoot => (UnsupportedProfile, UnsupportedCaptureRoot),
        #[cfg(windows)]
        CaptureError::NotLocalRoot => (UnsupportedProfile, UnsupportedCaptureRoot),
        CaptureError::Logical(error) => (
            InvalidProfileInput,
            match error {
                AssemblyError::MainMismatch => MainMismatch,
                AssemblyError::InvalidUtf8(_) => InvalidUtf8,
                AssemblyError::NulByte(_) => Nul,
                AssemblyError::FileLimit | AssemblyError::ByteLimit => LimitExceeded,
                _ => InvalidCapture,
            },
        ),
    };
    (code, stage, reason)
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum NoticeCode {
    ListedDependencyMissing,
    MissingHeader,
    PreprocessorIncomplete,
    FrontendIncomplete,
}

pub(super) fn emit(result: Result<PreparedSource, PrepareError>, output: impl Write) -> u8 {
    let (envelope, exit) = match result {
        Ok((mut analysis, notices)) => {
            let mut diagnostics = analysis
                .diagnostics
                .iter()
                .map(|d| json!(d))
                .collect::<Vec<_>>();
            for notice in notices {
                let code = match notice {
                    Continuation::ListedLeaf(_) => NoticeCode::ListedDependencyMissing,
                    Continuation::MissingHeader => NoticeCode::MissingHeader,
                    Continuation::PreprocessorIncomplete => NoticeCode::PreprocessorIncomplete,
                    Continuation::FrontendIncomplete => NoticeCode::FrontendIncomplete,
                };
                let file = &mut analysis.snapshot.files[0];
                file.analysis_status = lcm_core::AnalysisStatus::Partial;
                diagnostics.push(json!({"severity":"warning","code":code,
                    "message":notice.to_string(),"path":file.path,"source_range":null}));
            }
            (
                success_envelope("analyze", &analysis.snapshot, &diagnostics),
                0,
            )
        }
        Err(error) => {
            let (code, details) = classify(&error);
            let exit = code.exit();
            (
                error_envelope(code.as_str(), &error.to_string(), json!(details)),
                exit,
            )
        }
    };
    match write_document(output, &envelope) {
        Ok(()) => exit,
        Err(_) => EXIT_OUTPUT,
    }
}
