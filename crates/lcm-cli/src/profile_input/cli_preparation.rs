//! Private profile CLI contract preparation, not wired to the installed CLI.

use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
};

use lcm_cpp_bridge::{Engine, ProfileDiagnosticCode, ProfileStatus};

use crate::analyze::{Analysis, AnalyzeError, project_single_source};

use super::{
    ProfileInputError,
    file_capture::MissingDependencyLeaf,
    observe_explicit,
    profile_metadata::{Document, MAX_DB_BYTES, MAX_MANIFEST_BYTES},
};

pub(crate) struct ExplicitPaths<'a> {
    pub(crate) database: &'a Path,
    pub(crate) manifest: &'a Path,
    pub(crate) display_root: Option<&'a Path>,
    pub(crate) main: &'a str,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ReadFailure {
    #[error("not a regular file")]
    NotRegular,
    #[error("size exceeds {limit} bytes")]
    TooLarge { limit: usize },
    #[error("EOF after {actual} bytes, short of the opened file length {expected}")]
    ShortRead { actual: usize, expected: usize },
    #[error("I/O: {0}")]
    Io(#[from] io::Error),
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum PrepareError {
    #[error("cannot resolve path against the startup working directory: {0:?}")]
    Path(PathBuf),
    #[error("cannot read {kind:?} at {path:?}: {source}")]
    Document {
        kind: Document,
        path: PathBuf,
        #[source]
        source: ReadFailure,
    },
    #[error(transparent)]
    Input(#[from] ProfileInputError),
    #[error(transparent)]
    Projection(#[from] AnalyzeError),
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum Continuation {
    #[error(transparent)]
    ListedLeaf(MissingDependencyLeaf),
    #[error("preprocessing reported an active include missing from the captured input")]
    MissingHeader,
    #[error("preprocessor observation was incomplete")]
    PreprocessorIncomplete,
    #[error("frontend observation was incomplete")]
    FrontendIncomplete,
}

type PreparedSource = (Analysis, Vec<Continuation>);

/// Resolve only ordinary cwd-relative paths or explicit absolute paths. In
/// particular Windows drive-relative paths cannot pick a separate drive cwd.
fn from_cwd(cwd: &Path, path: &Path) -> Result<PathBuf, PrepareError> {
    if path.is_absolute() {
        return Ok(path.to_owned());
    }
    if path.as_os_str().is_empty()
        || !cwd.is_absolute()
        || matches!(
            path.components().next(),
            Some(Component::Prefix(_) | Component::RootDir)
        )
    {
        return Err(PrepareError::Path(path.to_owned()));
    }
    Ok(cwd.join(path))
}

fn read_document(path: &Path, kind: Document, limit: usize) -> Result<Vec<u8>, PrepareError> {
    let read = || -> Result<Vec<u8>, ReadFailure> {
        // Precheck avoids opening a FIFO in the stable-tree model. Check the
        // actual opened handle too; metadata and reads then use that handle.
        if !fs::metadata(path)?.is_file() {
            return Err(ReadFailure::NotRegular);
        }
        let mut file = File::open(path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(ReadFailure::NotRegular);
        }
        let expected = usize::try_from(metadata.len())
            .ok()
            .filter(|&len| len <= limit)
            .ok_or(ReadFailure::TooLarge { limit })?;
        read_bounded(&mut file, expected, limit)
    };
    read().map_err(|source| PrepareError::Document {
        kind,
        path: path.to_owned(),
        source,
    })
}

fn read_bounded(
    reader: &mut impl Read,
    expected: usize,
    limit: usize,
) -> Result<Vec<u8>, ReadFailure> {
    let mut bytes = Vec::new();
    let mut scratch = [0; 8192];
    loop {
        let left = limit - bytes.len();
        let cap = left.clamp(1, scratch.len());
        let n = match reader.read(&mut scratch[..cap]) {
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if n == 0 {
            return if bytes.len() < expected {
                Err(ReadFailure::ShortRead {
                    actual: bytes.len(),
                    expected,
                })
            } else {
                Ok(bytes)
            };
        }
        if n > left {
            return Err(ReadFailure::TooLarge { limit });
        }
        bytes.extend_from_slice(&scratch[..n]);
    }
}

/// The single future CLI handoff. `complete` refers only to this S/P
/// envelope; there is no public profile record or qualification result.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "remove when the private contract is connected to the CLI"
    )
)]
pub(crate) fn run_profile_input(
    engine: &Engine,
    cwd: &Path,
    paths: ExplicitPaths<'_>,
    output: impl Write,
) -> u8 {
    emit(
        prepare_with(cwd, paths, |db, manifest, main, root| {
            observe_explicit(engine, db, manifest, main, root)
        }),
        output,
    )
}

fn prepare_with(
    cwd: &Path,
    paths: ExplicitPaths<'_>,
    observe: impl FnOnce(&[u8], &[u8], &str, &Path) -> Result<super::Observation, ProfileInputError>,
) -> Result<PreparedSource, PrepareError> {
    let database = from_cwd(cwd, paths.database)?;
    let manifest = from_cwd(cwd, paths.manifest)?;
    let display_root = match paths.display_root {
        Some(root) => from_cwd(cwd, root)?,
        None if cwd.is_absolute() => cwd.to_owned(),
        None => return Err(PrepareError::Path(cwd.to_owned())),
    };
    let db = read_document(&database, Document::Database, MAX_DB_BYTES)?;
    let deps = read_document(&manifest, Document::Manifest, MAX_MANIFEST_BYTES)?;
    let (display, mut result, reason) = observe(&db, &deps, paths.main, &display_root)?;
    let mut notices: Vec<_> = reason.map(Continuation::ListedLeaf).into_iter().collect();
    if let Some(profile) = result.profile.take() {
        let missing = profile
            .diagnostics
            .iter()
            .any(|d| d.code == ProfileDiagnosticCode::MissingHeader);
        if missing {
            notices.push(Continuation::MissingHeader);
        }
        if profile
            .diagnostics
            .iter()
            .any(|d| d.code == ProfileDiagnosticCode::PreprocessorError)
            || (!missing && profile.pp_status == ProfileStatus::Partial)
        {
            notices.push(Continuation::PreprocessorIncomplete);
        } else if !missing && profile.status == ProfileStatus::Partial {
            // A PP failure can cause secondary AST diagnostics. Do not
            // promote them to independent source diagnoses or locations.
            notices.push(Continuation::FrontendIncomplete);
        }
    }
    Ok((project_single_source(display, result)?, notices))
}

#[path = "cli_contract_output.rs"]
mod contract_output;
use contract_output::emit;

#[cfg(test)]
#[path = "../../tests/profile_input/cli_preparation_tests.rs"]
mod tests;
