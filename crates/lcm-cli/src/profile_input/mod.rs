//! Private explicit-input pipeline; no command-line or public result policy.

pub(crate) mod cli_preparation;
mod compile_entry;
mod explicit_vfs;
mod file_capture;
mod profile_metadata;
mod replay;

use std::path::Path;

use lcm_cpp_bridge::{Engine, SourceOnlyResult};

use compile_entry::NormalizeError;
use file_capture::MissingDependencyLeaf;
use profile_metadata::{MetadataError, ProfileMetadata};
use replay::{AttemptError, Prepared};

#[derive(Debug, thiserror::Error)]
pub(crate) enum ProfileInputError {
    #[error(transparent)]
    Metadata(#[from] MetadataError),
    #[error("invalid compiler argument {argument:?}: {reason}")]
    InvalidCommand {
        argument: Option<usize>,
        reason: &'static str,
    },
    #[error("unsupported compiler argument {argument:?} ({value:?}): {reason}")]
    UnsupportedCommand {
        argument: Option<usize>,
        value: String,
        reason: &'static str,
    },
    #[error("target {0:?} is outside the internal observation scope")]
    UnverifiedTarget(String),
    #[error(transparent)]
    Replay(#[from] AttemptError),
}

impl From<NormalizeError<'_>> for ProfileInputError {
    fn from(error: NormalizeError<'_>) -> Self {
        match error {
            NormalizeError::Invalid { argument, reason } => {
                Self::InvalidCommand { argument, reason }
            }
            NormalizeError::Unsupported {
                argument,
                value,
                reason,
            } => Self::UnsupportedCommand {
                argument,
                value: value.to_owned(),
                reason,
            },
        }
    }
}

/// Display key, result, and the typed reason only when v3 was selected.
type Observation = (String, SourceOnlyResult, Option<MissingDependencyLeaf>);

/// Accept only explicit metadata bytes. Successful profile observation and
/// fixed-main source-only fallback are mutually exclusive. No wire/public
/// eligibility decision (including closed replay qualification) is made here.
pub(crate) fn observe_explicit(
    engine: &Engine,
    database: &[u8],
    manifest: &[u8],
    main: &str,
    display_root: &Path,
) -> Result<Observation, ProfileInputError> {
    let metadata = ProfileMetadata::parse(database, manifest)?;
    let plan = metadata.plan()?;
    // This is the target exercised by the internal observation fixtures, not
    // a product target allowlist or proof of replay qualification.
    if plan.target != "x86_64-unknown-linux-gnu" {
        return Err(ProfileInputError::UnverifiedTarget(plan.target.to_owned()));
    }
    let prepared = Prepared::new(&plan, main, display_root)?;
    let dependencies: Vec<_> = metadata.dependency_keys().collect();
    let (result, reason) = prepared.run(
        &dependencies,
        |input| engine.observe_profile(&input.main, input.profile),
        |content| engine.analyze_source_snapshot(content),
    )?;
    Ok((prepared.display().to_owned(), result, reason))
}

#[cfg(test)]
#[path = "../../tests/profile_input/compile_entry_normalization.rs"]
mod compile_entry_normalization;
#[cfg(test)]
#[path = "../../tests/profile_input/explicit_dependency_source_fallback.rs"]
mod explicit_dependency_source_fallback;
#[cfg(test)]
#[path = "../../tests/profile_input/explicit_file_capture.rs"]
mod explicit_file_capture;
#[cfg(test)]
#[path = "../../tests/profile_input/explicit_profile_metadata_input.rs"]
mod explicit_profile_metadata_input;
#[cfg(test)]
#[path = "../../tests/profile_input/explicit_vfs_input_assembly.rs"]
mod explicit_vfs_input_assembly;
