//! Dispatch captured inputs once, with no retry by host path. Closures let
//! tests verify the same branch logic without changing the engine ABI.

use std::{io, path::Path};

use lcm_cpp_bridge::{BridgeError, SourceOnlyResult};

use super::{
    compile_entry::CompilePlan,
    explicit_vfs::AssembledInput,
    file_capture::{CaptureError, MissingDependencyLeaf, OwnedMain, capture_main},
};

#[derive(Debug, thiserror::Error)]
pub(crate) enum AttemptError {
    #[error("cannot establish display root: {0}")]
    DisplayRoot(#[source] io::Error),
    #[error("main is outside display root or has no valid display path")]
    DisplayPath,
    #[error(transparent)]
    Capture(#[from] CaptureError),
    #[error(transparent)]
    MainCapture(CaptureError),
    #[error("profile observation failed: {0}")]
    ProfileEngine(#[source] BridgeError),
    #[error("source snapshot failed after {reason}: {source}")]
    SnapshotEngine {
        reason: MissingDependencyLeaf,
        #[source]
        source: BridgeError,
    },
    #[error("captured main is unexpectedly not UTF-8")]
    InvalidFixedMain(#[source] std::str::Utf8Error),
}

pub(super) struct Prepared<'plan, 'source> {
    display: String,
    main: OwnedMain<'plan, 'source>,
}

impl<'plan, 'source> Prepared<'plan, 'source> {
    pub(super) fn new(
        plan: &'plan CompilePlan<'source>,
        main: &str,
        display_root: &Path,
    ) -> Result<Self, AttemptError> {
        let root = display_root
            .canonicalize()
            .map_err(AttemptError::DisplayRoot)?;
        if !root.is_dir() {
            return Err(AttemptError::DisplayPath);
        }
        let main = capture_main(plan, main).map_err(AttemptError::MainCapture)?;
        let display = main.display_path(&root).ok_or(AttemptError::DisplayPath)?;
        Ok(Self { display, main })
    }

    pub(super) fn display(&self) -> &str {
        &self.display
    }

    pub(super) fn run(
        &self,
        dependencies: &[&str],
        profile: impl FnOnce(AssembledInput) -> Result<SourceOnlyResult, BridgeError>,
        snapshot: impl FnOnce(&str) -> Result<SourceOnlyResult, BridgeError>,
    ) -> Result<(SourceOnlyResult, Option<MissingDependencyLeaf>), AttemptError> {
        match self.main.capture_profile(dependencies) {
            Ok(input) => profile(input)
                .map(|source| (source, None))
                .map_err(AttemptError::ProfileEngine),
            Err(CaptureError::MissingDependencyLeaf(reason)) => {
                let content = std::str::from_utf8(self.main.bytes())
                    .map_err(AttemptError::InvalidFixedMain)?;
                match snapshot(content) {
                    Ok(source) => Ok((source, Some(reason))),
                    Err(source) => Err(AttemptError::SnapshotEngine { reason, source }),
                }
            }
            Err(error) => Err(error.into()),
        }
    }
}
