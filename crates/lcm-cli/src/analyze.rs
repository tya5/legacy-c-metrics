use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::unit_cache::{
    CacheSettings, NoResult, UnitCache, profile as cached_profile, source_only,
};
use lcm_core::{
    AccessKind, AccessRecord, AnalysisStatus, ArtifactSnapshot, Availability, ByteOrder,
    CatalogStatus, ClangRecordLayout, ConfigSnapshot, Diagnostic, DiagnosticLocation,
    DiagnosticSeverity, EntityKind, EvidenceInput, FileProfile, FileSnapshot, FunctionOrigin,
    FunctionSnapshot, FunctionTranslationUnits, LayoutMember, MacroKind, MacroSnapshot,
    MetricValue, OutsideText, ProfileSnapshot, RecordKind, RecordSnapshot, RegisterRule,
    SOURCE_PATH_INVALID, Scope, SourceRange, ToolInfo, TranslationUnitValues, UnavailableReason,
    profiles_with_unusable_entries,
};
use lcm_cpp_bridge::{
    ABI_VERSION, AccessKind as EngineAccessKind, ClangDefinition, DiagnosticCode,
    EffectiveMeasurement, EffectiveOnlyFunction, EffectiveUnavailableReason, EngineMacro,
    EngineRecord, EngineRecordKind, Interrupt, MacroPoints, Measurement, ProfileAnalysis,
    ProfileDiagnostic, ProfileDiagnosticCode, ProfileRequest, ProfileResult, ProfileStatus,
    RegisterRule as EngineRegisterRule, Severity, SourceOnlyResult, WrittenBraces, lost_unit,
};
use lcm_storage::{Dependence, MacroPart, Scratch, SnapshotWriter};

use crate::artifact::ArtifactEvidence;
use crate::call_graph::{CallLedger, FunctionCallValues, FunctionKey};
use crate::compile_commands::{Entry, Input, normalize};
use crate::completeness::Completeness;
use crate::config::{Excluder, NamePattern};
use crate::coverage::CoverageEvidence;
use crate::engine_process::{EngineCalls, EngineProcesses};
use crate::failure::Failure;
use crate::findings::{FileFindings, FindingLedger};
use crate::fingerprints::CompiledUse;
use crate::headers::{
    self, Agreement, HeaderProfile, HeaderUse, Headers, OnlyKey, RecordShape, RecordUse, Verdict,
};
use crate::isr;
use crate::layouts::{self, TargetPaths};
use crate::macros::{FileMacroValues, MacroLedger, agreed_points};
use crate::parallel::ordered;
use crate::pending::{Pending, pipelined};
use crate::profile_stats;
use crate::sarif_import::SarifEvidence;
use crate::source_metrics::{self, Reading};
use crate::stack_usage::{StackEvidence, StackProbe};
use crate::symbol_deps::{FileSymbolValues, SymbolLedger};
use crate::type_graph::{FileTypeValues, TypeLedger};
use crate::uncompiled::{self, FileUncompiled};
use crate::unseen::UnseenReads;
use crate::variables::{self, VariableState};

#[derive(Debug, thiserror::Error)]
pub enum AnalyzeError {
    /// 入力・使用法エラー（終了コード10）。
    #[error("{message}")]
    Usage {
        code: &'static str,
        message: String,
        details: serde_json::Value,
    },
    /// 解析エラー（終了コード20）。
    #[error("{0}")]
    Analysis(String),
    /// 入力によらず、エンジンの子プロセスを使えない（ADR-097。終了コード40）。
    #[error("{0}")]
    Engine(String),
    /// 翻訳単位のキャッシュを読み書きできない（終了コード40）。
    #[error("{0}")]
    Cache(String),
    /// 解析の作業用データベースに書けない、または読めない（終了コード40）。値は黙って捨てない。
    #[error("{0}")]
    Scratch(String),
    /// `--cache-verify`: キャッシュの結果が、解析し直した結果と違う（終了コード31）。
    #[error("cache verification failed for {path} (stage {stage})")]
    Verification {
        stage: &'static str,
        path: String,
        build_profile_id: Option<String>,
    },
}

impl From<lcm_storage::Error> for AnalyzeError {
    fn from(err: lcm_storage::Error) -> Self {
        Self::Scratch(err.to_string())
    }
}

impl From<AnalyzeError> for crate::failure::Failure {
    fn from(err: AnalyzeError) -> Self {
        match err {
            AnalyzeError::Usage {
                code,
                message,
                details,
            } => Self::input(code, message, details),
            AnalyzeError::Analysis(message) => Self::analysis(message),
            AnalyzeError::Engine(message) => Self::engine(message),
            AnalyzeError::Cache(message) => Self::cache(message),
            AnalyzeError::Scratch(message) => {
                Self::storage_at(None, "keep the analysis work tables", &message)
            }
            AnalyzeError::Verification {
                stage,
                path,
                build_profile_id,
            } => Self::verification_mismatch(stage, &path, build_profile_id.as_deref()),
        }
    }
}

/// The location of an engine diagnostic, with its path made root-relative when
/// it lies under the root (symlinks resolved, as for the analyzed files).
fn location(root: Option<&Path>, path: &str, line: u32, column: Option<u32>) -> DiagnosticLocation {
    let engine_path = Path::new(path);
    let relative = root.and_then(|root| {
        let resolved = engine_path.canonicalize().ok();
        let under = resolved
            .as_deref()
            .and_then(|resolved| resolved.strip_prefix(root).ok())
            .or_else(|| engine_path.strip_prefix(root).ok())?;
        under
            .components()
            .map(|component| component.as_os_str().to_str())
            .collect::<Option<Vec<_>>>()
            .map(|parts| parts.join("/"))
    });
    DiagnosticLocation {
        path: relative.unwrap_or_else(|| path.to_owned()),
        line,
        column: column.unwrap_or(1),
    }
}

/// ADR-024 supplement (E13): within a profile, a warning that points outside
/// the reporting unit's own file (into a header) is kept only by the first unit,
/// in input order, that reports it with the same code, message and location.
/// Errors stay with every unit: each is why that unit's E is unavailable. The
/// warnings kept so far are in the work tables (ADR-072).
///
/// Drop from `diagnostics`, which the unit compiled from `unit_file` reported
/// in the `profile`th profile, the header warnings an earlier unit kept.
pub(crate) fn drop_repeated_warnings(
    scratch: &Scratch,
    root: Option<&Path>,
    profile: usize,
    unit_file: &Path,
    diagnostics: &mut Vec<ProfileDiagnostic>,
) -> Result<(), AnalyzeError> {
    let profile = u32::try_from(profile).expect("fewer than 2^32 profiles");
    let mut kept = Vec::with_capacity(diagnostics.len());
    for d in diagnostics.drain(..) {
        let elsewhere = d
            .path
            .as_deref()
            .filter(|path| Path::new(path) != unit_file);
        if let (Severity::Warning, Some(path), Some(line)) = (d.severity, elsewhere, d.line) {
            let at = location(root, path, line, d.column);
            let new = scratch.warning_is_new(
                profile,
                &code_tag(&ProfileCode::from(d.code)),
                &d.message,
                &at.path,
                at.line,
                at.column,
            )?;
            if !new {
                continue;
            }
        }
        kept.push(d);
    }
    *diagnostics = kept;
    Ok(())
}

/// Diagnostics about one function (or file) across the build profiles or
/// translation units.
#[derive(Serialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(super) enum FunctionCode {
    /// ADR-022: the profiles that compile the function give it different Clang
    /// names, or one does (its units, or one that reads it several times).
    InconsistentEffectiveName,
    /// ADR-024: the translation units of a profile that read a header give one
    /// of its values differently.
    TranslationUnitDependent,
}

/// `ProfileDiagnosticCode` as serialized in the envelope.
#[derive(Serialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(super) enum ProfileCode {
    MissingHeader,
    UnsupportedCompilerFlag,
    FrontendError,
    UnresolvedOrigin,
    /// ADR-083: a unit reads a function several times, with different values.
    InclusionDependent,
    /// ADR-089: an error of lcm's own in the unit.
    InternalError,
    /// ADR-092: an attribute that made an interrupt judgement unknown.
    IgnoredAttribute,
}

impl From<ProfileDiagnosticCode> for ProfileCode {
    fn from(code: ProfileDiagnosticCode) -> Self {
        match code {
            ProfileDiagnosticCode::MissingHeader => Self::MissingHeader,
            ProfileDiagnosticCode::UnsupportedCompilerFlag => Self::UnsupportedCompilerFlag,
            ProfileDiagnosticCode::FrontendError => Self::FrontendError,
            ProfileDiagnosticCode::UnresolvedOrigin => Self::UnresolvedOrigin,
            ProfileDiagnosticCode::InclusionDependent => Self::InclusionDependent,
            ProfileDiagnosticCode::InternalError => Self::InternalError,
            ProfileDiagnosticCode::IgnoredAttribute => Self::IgnoredAttribute,
        }
    }
}

/// Where the result of an analysis goes (ADR-015): the `--db` file, or a
/// temporary database without it, whether an incomplete result is refused, and
/// the configuration the snapshot records (ADR-023).
#[derive(Clone, Copy)]
pub(crate) struct Destination<'a> {
    pub(crate) db: Option<&'a Path>,
    pub(crate) require_complete: bool,
    /// The configuration file used, if any.
    pub(crate) config: Option<&'a ConfigSnapshot>,
    /// Files its `exclude` left out of the input; those it leaves out of the
    /// files the analysis adds (ADR-024) are counted by the analysis.
    pub(crate) excluded_file_count: u64,
    /// How many jobs (one translation unit of one build profile, or one file
    /// without profiles) run at once. The result does not depend on it.
    pub(crate) jobs: usize,
    /// ADR-056: the translation-unit cache, opened with the engine; `None`
    /// with `--no-cache`.
    pub(crate) cache: Option<&'a CacheSettings>,
}

/// A confirmed analysis: the published snapshot, read back in input order, and
/// the one completeness judgement over it.
pub(crate) struct Stored {
    pub(crate) snapshot: lcm_storage::StoredSnapshot,
    pub(crate) completeness: Completeness,
    /// How the cache served the analysis; `None` without a cache.
    pub(crate) cache: Option<lcm_core::CacheReport>,
}

/// Who chose the files to analyze (ADR-091).
pub(crate) enum Selection<'a> {
    /// FILE arguments or `--source-list`: an unusable one is an input error.
    Named(&'a [PathBuf]),
    /// The databases: an unusable entry fails only itself.
    Database,
}

/// The entries of the databases that cannot be analyzed, one diagnostic each.
/// `exclude` drops an entry before it is looked at (ADR-023).
fn unusable_entries(
    root: &Path,
    lexical_root: &Path,
    input: &Input,
    excluder: &Excluder,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for profile in &input.profiles {
        for entry in profile.entries() {
            if lexical_relative(lexical_root, root, &entry.file)
                .is_some_and(|relative| excluder.matches(&relative))
            {
                continue;
            }
            if let Err(unusable) = usable_path(root, &entry.file) {
                diagnostics.push(Diagnostic {
                    severity: DiagnosticSeverity::Error,
                    code: SOURCE_PATH_INVALID.to_owned(),
                    message: format!("{}: {}", unusable.reason, unusable.message),
                    path: entry.written.clone(),
                    build_profile_id: Some(profile.id.clone()),
                    source_range: None,
                    location: None,
                });
            }
        }
    }
    diagnostics
}

/// `files` を指定順に解析し、結果を届いた順に保存して、確定したスナップショットを返す。
/// `input`の構成ごとに、そのデータベースにエントリのあるファイルのE/Dを出す（ADR-016）。
pub fn run(
    root: Option<&Path>,
    selection: Selection,
    input: &Input,
    destination: Destination,
) -> Result<Stored, Failure> {
    let root = match root {
        Some(root) => root.to_path_buf(),
        None => std::env::current_dir().map_err(|err| AnalyzeError::Usage {
            code: "invalid_root",
            message: format!("cannot read the current directory: {err}"),
            details: json!({"path": null}),
        })?,
    };
    let lexical_root = normalize(&std::path::absolute(&root).unwrap_or_else(|_| root.clone()));
    let root = root.canonicalize().map_err(|err| AnalyzeError::Usage {
        code: "invalid_root",
        message: format!("root {}: {err}", root.display()),
        details: json!({"path": root.to_string_lossy()}),
    })?;

    // The configuration's `exclude` drops files from every input mode, judged on
    // the lexical root-relative path before the file is looked at (ADR-023): a
    // generated file that does not exist yet may still be excluded.
    let mut excluder = Excluder::new(&input.exclude);
    let (files, chosen_by_database) = match selection {
        Selection::Named(files) => (files, false),
        Selection::Database => (input.files.as_slice(), true),
    };
    let files = files
        .iter()
        .filter(|file| {
            !lexical_relative(&lexical_root, &root, file).is_some_and(|rel| excluder.excludes(&rel))
        })
        .collect::<Vec<_>>();
    if files.is_empty() {
        return Err(no_files_left(excluder.count()).into());
    }
    let destination = Destination {
        excluded_file_count: excluder.count(),
        ..destination
    };
    let (files, unusable) = if chosen_by_database {
        let usable: Vec<_> = files
            .iter()
            .copied()
            .filter(|file| usable_path(&root, file).is_ok())
            .collect();
        // With no usable entry there is nothing to analyze: the first one is
        // refused like a named file.
        if usable.is_empty() {
            (files, Vec::new())
        } else {
            (
                usable,
                unusable_entries(&root, &lexical_root, input, &excluder),
            )
        }
    } else {
        (files, Vec::new())
    };

    // Every path is checked before anything is analyzed or opened (agent-integration
    // §2.3): a snapshot holds each path once (ADR-017), so a file named twice is
    // refused like a duplicate in a source list, where it is first seen.
    let mut first_seen = std::collections::HashMap::new();
    let jobs = files
        .into_iter()
        .enumerate()
        .map(|(index, file)| {
            let relative = root_relative(&root, file)?;
            if let Some(first) = first_seen.insert(relative.clone(), index) {
                return Err(AnalyzeError::Usage {
                    code: "duplicate_source_path",
                    message: format!(
                        "{relative} is named by arguments {} and {}",
                        first + 1,
                        index + 1
                    ),
                    details: json!({"position": index + 1, "first_position": first + 1}),
                });
            }
            let absolute = std::path::absolute(file)
                .map_err(|err| source_path_invalid(file, "io", err.to_string()))?;
            Ok((absolute, relative))
        })
        .collect::<Result<Vec<_>, AnalyzeError>>()?;
    run_jobs(
        jobs.into_iter(),
        input,
        Some(&root),
        destination,
        excluder,
        unusable,
    )
}

/// `file` relative to the root, by its lexically normalized absolute path (no
/// file system access), or None when it is not under the root.
fn lexical_relative(lexical_root: &Path, canonical_root: &Path, file: &Path) -> Option<String> {
    let file = normalize(&std::path::absolute(file).ok()?);
    let relative = file
        .strip_prefix(lexical_root)
        .or_else(|_| file.strip_prefix(canonical_root))
        .ok()?;
    relative
        .components()
        .map(|part| part.as_os_str().to_str())
        .collect::<Option<Vec<_>>>()
        .map(|parts| parts.join("/"))
}

/// Every selected file was excluded by the configuration (ADR-023).
pub(crate) fn no_files_left(excluded: u64) -> AnalyzeError {
    AnalyzeError::Usage {
        code: "no_source_files",
        message: format!(
            "the configuration's exclude leaves no file to analyze ({excluded} excluded)"
        ),
        details: json!({}),
    }
}

/// The external evidence's work of one analysis.
#[derive(Default)]
struct Evidence {
    stack: StackEvidence,
    sarif: SarifEvidence,
    coverage: CoverageEvidence,
    artifacts: ArtifactEvidence,
}

/// ADR-074, ADR-076, ADR-077, ADR-079: every external evidence input of the profiles, into
/// `scratch`: for each profile its `.su` files, then its SARIF logs, then its LCOV
/// tracefiles, then its linked ELF files, numbered in that order. The ELF files are
/// read whole here: they give values of their own, not of a source file.
fn load_evidence(input: &Input, root: &Path, scratch: &Scratch) -> Result<Evidence, Failure> {
    let mut coverage = CoverageEvidence::default();
    let mut stack = StackEvidence::default();
    let mut sarif = SarifEvidence::new(input.profiles.len(), input.rules.clone());
    let mut artifacts = ArtifactEvidence::default();
    let mut next_input = 0;
    for (number, profile) in input.profiles.iter().enumerate() {
        stack.load_profile(number, profile, root, scratch, &mut next_input)?;
        sarif.load_profile(number, profile, root, scratch, &mut next_input)?;
        coverage.load_profile(number, profile, root, scratch, &mut next_input)?;
        artifacts.load_profile(profile, root, &mut next_input)?;
    }
    Ok(Evidence {
        stack,
        sarif,
        coverage,
        artifacts,
    })
}

/// Execute a nonempty list of validated jobs in input order: open the database
/// (exit 40 on failure), then analyze. Inputs are checked by the callers.
pub(crate) fn run_jobs(
    jobs: impl Iterator<Item = (PathBuf, String)> + Send,
    input: &Input,
    root: Option<&Path>,
    destination: Destination,
    excluder: Excluder,
    unusable: Vec<Diagnostic>,
) -> Result<Stored, Failure> {
    let scratch = Scratch::open()
        .map_err(|err| Failure::storage_at(None, "keep the analysis work tables", &err))?;
    // The evidence is read first: a file that is not a `.su` file or a SARIF log stops
    // the run before the snapshot's database is opened.
    let evidence = match root {
        Some(root) => load_evidence(input, root, &scratch)?,
        None => Evidence::default(),
    };
    let writer = SnapshotWriter::open(destination.db)
        .map_err(|err| storage_failure(destination, "store the snapshot", &err))?;
    let engine = EngineProcesses::default();
    // After the inputs and the database: a failure of the cache is the last
    // thing that can stop an analysis before it starts.
    let cache = destination.cache.map(UnitCache::open).transpose()?;
    let mut stored = run_jobs_with(
        jobs,
        input.profiles.iter().map(|p| p.snapshot()).collect(),
        destination,
        writer,
        &Pending::new(PENDING_RESULTS),
        Analyzer::new(&engine, input, root, excluder, cache.as_ref(), scratch)
            .with_evidence(evidence)
            .with_unusable(unusable)?,
    )?;
    stored.cache = cache.map(|cache| cache.report());
    Ok(stored)
}

pub(super) fn run_list_jobs(
    jobs: impl Iterator<Item = (PathBuf, String)> + Send,
    destination: Destination,
) -> Result<Stored, Failure> {
    run_jobs(
        jobs,
        &Input::default(),
        None,
        destination,
        Excluder::new(&[]),
        Vec::new(),
    )
}

/// The code of the diagnostics of an error of lcm's own (ADR-089).
const INTERNAL_ERROR: &str = "internal_error";

/// How many analyzed results may wait for the storage thread. Analysis stops
/// producing at this limit, so memory does not grow with the number of files.
const PENDING_RESULTS: usize = 4;

/// One analyzed file.
#[derive(Clone)]
pub(crate) struct FileResult {
    pub(crate) file: FileSnapshot,
    pub(crate) diagnostics: Vec<Diagnostic>,
    pub(crate) clang_version: String,
}

/// A result on its way to storage.
pub(crate) enum Arrived {
    /// The result of the file that is `ordinal`th in the input.
    File {
        ordinal: usize,
        result: Box<FileResult>,
    },
    /// The engine gave not even S/P for the file that is `ordinal`th in the
    /// input, which has no result (ADR-097): a diagnostic for each unit of it.
    Lost {
        ordinal: usize,
        diagnostics: Vec<Diagnostic>,
    },
    /// The per-profile values of a stored file's macro definitions, its
    /// `M_UNUSED_COUNT`, its include values and edges, known once every unit
    /// has been analyzed (ADR-026, ADR-032, ADR-035).
    Macros(FileMacroValues),
    /// The call edges and `FAN_OUT`/`FAN_IN` of a stored function, known
    /// once every unit has been analyzed (ADR-046).
    Calls(FunctionCallValues),
    /// A stored file's `EXTERNAL_SYMBOL_COUNT`, `DATA_COUPLING`,
    /// `CONTROL_COUPLING` and references, and the values of the variables
    /// defined in it, known once every unit has been analyzed (ADR-055, ADR-085).
    Symbols(FileSymbolValues),
    /// The names written in a stored file where no unit gave them to the
    /// compiler, known once every unit has been analyzed (ADR-102).
    Uncompiled(FileUncompiled),
    /// A stored file's `TYPE_CYCLE_COUNT` and its records' `TYPE_FAN_OUT`
    /// and `TYPE_FAN_IN`, known once every file is stored (ADR-062).
    Types(FileTypeValues),
    /// A stored file's findings of the rules and whether it was checked, known
    /// once every unit has been analyzed (ADR-069).
    Findings(FileFindings),
    /// The external evidence's inputs and how many of their lines no function
    /// took, known once every file is stored (ADR-074), and the linked ELF files
    /// with their values (ADR-079).
    Evidence {
        inputs: Vec<EvidenceInput>,
        artifacts: Vec<ArtifactSnapshot>,
    },
}

/// The storage side of the pipeline: writes each result as it arrives, in any
/// order, and keeps only what the publication decision needs.
pub(crate) struct Storing<'a> {
    destination: Destination<'a>,
    profiles: Vec<ProfileSnapshot>,
    writer: SnapshotWriter,
    /// The snapshot starts when its first result arrives: the tool's Clang
    /// version is known only from an analysis.
    started: bool,
    completeness: Completeness,
    /// The diagnostics of no file (ADR-091, ADR-097), stored with the snapshot.
    unusable: Vec<Diagnostic>,
    /// The input positions of the files without a result (ADR-097).
    lost: BTreeSet<usize>,
}

impl<'a> Storing<'a> {
    pub(crate) fn new(
        destination: Destination<'a>,
        profiles: Vec<ProfileSnapshot>,
        writer: SnapshotWriter,
    ) -> Self {
        Self {
            destination,
            profiles,
            writer,
            started: false,
            completeness: Completeness::default(),
            unusable: Vec::new(),
            lost: BTreeSet::new(),
        }
    }

    pub(crate) fn observe_unusable(&mut self, unusable: &[Diagnostic]) {
        self.completeness.observe_unusable(unusable);
        self.unusable = unusable.to_vec();
    }

    pub(crate) fn store(&mut self, arrived: Arrived) -> Result<(), lcm_storage::Error> {
        let (ordinal, result) = match arrived {
            Arrived::File { ordinal, result } => (ordinal, *result),
            Arrived::Lost {
                ordinal,
                diagnostics,
            } => {
                self.completeness.observe_lost(ordinal, &diagnostics);
                self.lost.insert(ordinal);
                self.unusable.extend(diagnostics);
                return Ok(());
            }
            Arrived::Macros(file) => {
                self.writer.write_file_values(file.ordinal, &file.file)?;
                self.writer.write_includes(file.ordinal, &file.includes)?;
                for (definition, values) in &file.definitions {
                    self.writer
                        .write_macro_values(file.ordinal, *definition, values)?;
                }
                self.completeness.observe_values(
                    file.ordinal,
                    &file.path,
                    file.file
                        .iter()
                        .chain(file.definitions.iter().flat_map(|(_, values)| values)),
                );
                return Ok(());
            }
            Arrived::Calls(function) => {
                self.writer.write_function_calls(
                    function.ordinal,
                    function.function,
                    &function.values,
                    &function.calls,
                )?;
                self.completeness.observe_values(
                    function.ordinal,
                    &function.path,
                    &function.values,
                );
                return Ok(());
            }
            Arrived::Symbols(file) => {
                self.writer.write_symbol_references(
                    file.ordinal,
                    &file.values,
                    &file.references,
                    &file.variable_references,
                    &file.variable_declarations,
                )?;
                for (variable, values) in &file.variables {
                    self.writer
                        .write_variable_values(file.ordinal, *variable, values)?;
                }
                self.completeness.observe_values(
                    file.ordinal,
                    &file.path,
                    file.values
                        .iter()
                        .chain(file.variables.iter().flat_map(|(_, values)| values)),
                );
                return Ok(());
            }
            Arrived::Uncompiled(file) => {
                self.writer.write_uncompiled(file.ordinal, &file.names)?;
                return Ok(());
            }
            Arrived::Findings(file) => {
                self.writer
                    .write_findings(file.ordinal, &file.findings, &file.availability)?;
                return Ok(());
            }
            Arrived::Evidence { inputs, artifacts } => {
                self.writer.write_evidence_inputs(&inputs)?;
                self.writer.write_artifacts(&artifacts)?;
                return Ok(());
            }
            Arrived::Types(file) => {
                self.writer.write_file_values(file.ordinal, &file.file)?;
                for (record, values) in &file.records {
                    self.writer
                        .write_record_values(file.ordinal, *record, values)?;
                }
                self.completeness.observe_values(
                    file.ordinal,
                    &file.path,
                    file.file
                        .iter()
                        .chain(file.records.iter().flat_map(|(_, values)| values)),
                );
                return Ok(());
            }
        };
        if !self.started {
            self.writer.start(
                &tool_info(result.clang_version),
                &self.profiles,
                self.destination.config,
            )?;
            self.started = true;
        }
        self.completeness.observe(ordinal, &result.file);
        self.writer
            .write_file(ordinal, &result.file, &result.diagnostics)
    }

    /// Publish the stored results, with `added_excluded` more files left out
    /// by `exclude`, unless `--require-complete` is not met. Dropping `self`
    /// instead publishes nothing.
    pub(crate) fn publish(mut self, added_excluded: u64) -> Result<Stored, Failure> {
        if self.destination.require_complete && !self.completeness.is_complete() {
            return Err(Failure::incomplete(&self.completeness));
        }
        // Without one result there is nothing to publish.
        if !self.started
            && let Some(first) = self.unusable.iter().find(|one| one.code == INTERNAL_ERROR)
        {
            return Err(Failure::engine(format!(
                "{}: {}",
                first.path, first.message
            )));
        }
        self.writer
            .write_snapshot_diagnostics(&self.unusable)
            .and_then(|()| self.writer.close_gaps(&self.lost))
            .map_err(|err| storage_failure(self.destination, "store the snapshot", &err))?;
        let snapshot = self
            .writer
            .publish(self.destination.excluded_file_count + added_excluded)
            .map_err(|err| storage_failure(self.destination, "store the snapshot", &err))?;
        Ok(Stored {
            snapshot,
            completeness: self.completeness,
            cache: None,
        })
    }
}

/// The analysis side of the pipeline.
pub(crate) trait Analysis {
    /// The diagnostics of the database entries that are not among the jobs
    /// (ADR-091).
    fn unusable(&self) -> &[Diagnostic] {
        &[]
    }

    /// Analyze `jobs` (the files in input order) with `workers` jobs at once,
    /// and hand their results, those of files the jobs added, and the macro
    /// values to `store` (`false`: stop). The results and what the jobs add
    /// depend on the input only, never on `workers` or on how the jobs
    /// complete (NFR-004). Gives how many files the jobs added that `exclude`
    /// left out.
    fn run(
        self,
        jobs: impl Iterator<Item = (PathBuf, String)> + Send,
        workers: usize,
        store: &mut dyn FnMut(Arrived) -> bool,
    ) -> Result<u64, AnalyzeError>;
}

/// Why a run of parallel jobs ended before its last job.
enum Halt {
    Failed(AnalyzeError),
    /// The storage thread failed; its error is reported.
    Stopped,
}

impl From<AnalyzeError> for Halt {
    fn from(err: AnalyzeError) -> Self {
        Self::Failed(err)
    }
}

/// The end of a run of parallel jobs: `None` when every job was done, else what
/// the analysis gives when the storage thread stopped it, `stopped`.
fn ended(run: Result<(), Halt>, stopped: u64) -> Result<Option<u64>, AnalyzeError> {
    match run {
        Ok(()) => Ok(None),
        Err(Halt::Stopped) => Ok(Some(stopped)),
        Err(Halt::Failed(err)) => Err(err),
    }
}

/// An analysis of each job on its own.
#[cfg(test)]
pub(crate) struct EachFile<F>(pub(crate) F);

#[cfg(test)]
impl<F: Fn(&Path, String) -> Result<FileResult, AnalyzeError> + Sync> Analysis for EachFile<F> {
    fn run(
        self,
        jobs: impl Iterator<Item = (PathBuf, String)> + Send,
        workers: usize,
        store: &mut dyn FnMut(Arrived) -> bool,
    ) -> Result<u64, AnalyzeError> {
        let run = ordered(
            jobs.enumerate(),
            workers,
            |(ordinal, (absolute, relative))| (ordinal, (self.0)(&absolute, relative)),
            |_, (ordinal, result)| {
                if store(Arrived::File {
                    ordinal,
                    result: Box::new(result?),
                }) {
                    Ok(())
                } else {
                    Err(Halt::Stopped)
                }
            },
        );
        ended(run, 0).map(|_| 0)
    }
}

/// Analyze the jobs on worker threads while another thread stores each result as
/// it arrives (ADR-015). All jobs must succeed and `--require-complete` must hold
/// before the snapshot is published; otherwise nothing is published and a
/// database file created for the run is removed.
pub(crate) fn run_jobs_with(
    jobs: impl Iterator<Item = (PathBuf, String)> + Send,
    profiles: Vec<ProfileSnapshot>,
    destination: Destination,
    writer: SnapshotWriter,
    pending: &Pending<Arrived>,
    analysis: impl Analysis,
) -> Result<Stored, Failure> {
    let mut storing = Storing::new(destination, profiles, writer);
    storing.observe_unusable(analysis.unusable());
    let (produced, stored) = pipelined(
        pending,
        |arrived| storing.store(arrived),
        |pending| {
            analysis.run(jobs, destination.jobs, &mut |arrived| {
                pending.push(arrived).is_ok()
            })
        },
    );
    // A storage failure came from a result before any analysis failure.
    if let Err(err) = stored {
        return Err(storage_failure(destination, "store the snapshot", &err));
    }
    let added_excluded = produced?;
    // Both input adapters require a nonempty plan.
    storing.publish(added_excluded)
}

/// A failure of the database that holds the result: `--db`'s file, or the
/// temporary one (whose `path` is null).
pub(crate) fn storage_failure(
    destination: Destination,
    action: &str,
    err: &lcm_storage::Error,
) -> Failure {
    Failure::storage_at(destination.db, action, err)
}

/// How one profile built one file (ADR-016, ADR-024).
pub(crate) enum Built<'a> {
    /// The file is not an analyzed translation unit of the profile, and none
    /// read it.
    Missing,
    /// The file is an analyzed translation unit of the profile.
    Unit {
        entry: &'a Entry,
        profile: Box<ProfileResult>,
    },
    /// Analyzed translation units of the profile read the file.
    Header(Box<HeaderProfile>),
}

/// One profile's outcome for one file.
pub(crate) struct ProfileRun<'a> {
    pub(crate) id: &'a str,
    pub(crate) built: Built<'a>,
}

/// An input file whose result waits until every job has been analyzed: a
/// profile has no entry for it, so the units of that profile may read it
/// (ADR-024). Its units in the other profiles are already analyzed. The work
/// table keeps what arrived (ADR-072); this is one file read back.
struct Waiting {
    ordinal: usize,
    relative: String,
    /// Whether results arrived: some profile has an entry for the file.
    analyzed: bool,
}

/// What arrived for a waiting file that has an entry in some profile, as the
/// work table keeps it: its S/P and the result of each profile with a unit.
#[derive(Serialize, Deserialize)]
struct Arrival {
    source: SourceOnlyResult,
    units: Vec<Option<ProfileResult>>,
}

/// ADR-024: the paths of the units that read a header, by input ordinal; how
/// the header's warnings and values name its units.
#[derive(Default)]
pub(crate) struct UnitPaths(BTreeMap<u32, String>);

impl UnitPaths {
    /// A unit's own file as the unit with ordinal 0.
    pub(crate) fn own(relative: &str) -> Self {
        Self(BTreeMap::from([(0, relative.to_owned())]))
    }

    /// The units that read the file in some profile of `runs`.
    fn of(scratch: &Scratch, runs: &[ProfileRun]) -> Result<Self, AnalyzeError> {
        let mut paths = BTreeMap::new();
        for run in runs {
            if let Built::Header(header) = &run.built {
                for &unit in &header.translation_units {
                    if let std::collections::btree_map::Entry::Vacant(vacant) = paths.entry(unit) {
                        vacant.insert(scratch.path_of_ordinal(unit as usize)?);
                    }
                }
            }
        }
        Ok(Self(paths))
    }
}

impl std::ops::Index<u32> for UnitPaths {
    type Output = String;

    fn index(&self, unit: u32) -> &String {
        &self.0[&unit]
    }
}

/// How many waiting files `finish` reads back at once; their engine calls run
/// in parallel.
const WAITING_BATCH: usize = 256;

/// Each profile's entry for a file and the engine's result, if it has one.
type Units<'a> = Vec<Option<(&'a Entry, ProfileResult)>>;
/// A file's S/P with its units.
type Analyzed<'a> = (SourceOnlyResult, Units<'a>);

/// What the engine calls of an analysis need; shared by every worker.
#[derive(Clone, Copy)]
struct Calls<'a> {
    engine: &'a dyn EngineCalls,
    input: &'a Input,
    root: Option<&'a Path>,
    cache: Option<&'a UnitCache>,
    /// Tests: runs when a job's engine call is over, before the job is done,
    /// and may put another result in its place.
    #[cfg(test)]
    finished: Option<&'a Finished<'a>>,
}

#[cfg(test)]
type Finished<'a> = dyn Fn(&Job<'_>, &mut Result<Done, AnalyzeError>) + Sync + 'a;

/// One engine call for an input file, and where it lies in the input.
struct Job<'a> {
    ordinal: usize,
    absolute: PathBuf,
    relative: String,
    step: Step<'a>,
    /// The file's last job: its result is complete once this one is merged.
    last: bool,
}

enum Step<'a> {
    /// The file's unit of the profile at `index`.
    Unit { index: usize, entry: &'a Entry },
    /// The file has no build profiles to analyze with: a source-only analysis.
    Source,
    /// No profile has an entry for the file: its S/P come after the units.
    NoUnit,
}

/// What an engine call returned.
enum Done {
    Unit(Box<ProfileAnalysis>),
    Source(Box<FileResult>),
    /// The engine gave no result (ADR-097), and why.
    Lost(String),
    NoUnit,
}

impl<'a> Calls<'a> {
    /// The engine calls of the input files, one per unit, in input order.
    fn plan(
        self,
        jobs: impl Iterator<Item = (PathBuf, String)> + Send,
    ) -> impl Iterator<Item = Job<'a>> + Send {
        jobs.enumerate()
            .flat_map(move |(ordinal, (absolute, relative))| {
                let mut steps: Vec<Step<'a>> = self
                    .input
                    .profiles
                    .iter()
                    .enumerate()
                    .filter_map(|(index, profile)| {
                        profile
                            .entry_for(&absolute)
                            .map(|entry| Step::Unit { index, entry })
                    })
                    .collect();
                if steps.is_empty() {
                    steps.push(if self.input.profiles.is_empty() {
                        Step::Source
                    } else {
                        Step::NoUnit
                    });
                }
                let count = steps.len();
                steps.into_iter().enumerate().map(move |(at, step)| Job {
                    ordinal,
                    absolute: absolute.clone(),
                    relative: relative.clone(),
                    step,
                    last: at + 1 == count,
                })
            })
    }

    fn call(self, job: &Job<'a>) -> Result<Done, AnalyzeError> {
        #[cfg_attr(not(test), expect(unused_mut))]
        let mut done = self.engine_call(job);
        #[cfg(test)]
        if let Some(finished) = self.finished {
            finished(job, &mut done);
        }
        done
    }

    fn engine_call(self, job: &Job<'a>) -> Result<Done, AnalyzeError> {
        let done = match &job.step {
            Step::Unit { index, entry } => {
                let root = self
                    .root
                    .expect("an analysis with build profiles has a root");
                let profile = &self.input.profiles[*index];
                cached_profile(
                    self.engine,
                    self.cache,
                    &ProfileRequest {
                        path: entry.file.clone(),
                        directory: entry.directory.clone(),
                        arguments: entry.arguments.clone(),
                        system_include: profile.system_includes.clone(),
                        root: root.to_path_buf(),
                        register_types: patterns(&self.input.embedded.register_types),
                        register_variables: patterns(&self.input.embedded.register_variables),
                    },
                    &job.relative,
                    &profile.id,
                )
                .map(|analysis| Done::Unit(Box::new(analysis)))
            }
            Step::Source => {
                analyze_source(self.engine, self.cache, &job.absolute, job.relative.clone())
                    .map(|result| Done::Source(Box::new(result)))
            }
            Step::NoUnit => Ok(Done::NoUnit),
        };
        match done {
            Ok(done) => Ok(done),
            Err(NoResult::Lost(what)) => Ok(Done::Lost(what)),
            Err(NoResult::Stop(err)) => Err(err),
        }
    }

    /// The file's S/P from a source-only call.
    fn source_only(self, absolute: &Path, relative: &str) -> Result<SourceOnlyResult, NoResult> {
        source_only(self.engine, self.cache, absolute, relative)
    }
}

/// The analysis of the jobs with the input's build profiles. S/P come from one
/// engine call per file, never per profile: from the first profile with an
/// entry, or from a source-only call when there is none.
///
/// The engine calls ([`Calls`]) run in parallel. Everything that depends on the
/// order of the input happens here, on the results taken in job order: the
/// first unit to read a header, the first reason, the first unit whose warning
/// is kept, the macro uses (NFR-004).
pub(crate) struct Analyzer<'a> {
    calls: Calls<'a>,
    input: &'a Input,
    root: Option<&'a Path>,
    headers: Headers,
    /// The configuration's `exclude`, holding the input files it left out.
    excluder: Excluder<'a>,
    /// ADR-026: what the units did with the analyzed files' macro definitions.
    ledger: MacroLedger,
    /// ADR-046: the calls the units observed in the analyzed functions.
    call_graph: CallLedger,
    /// ADR-093: the headers some unit may have read unnoticed.
    unseen: UnseenReads,
    /// ADR-072: the work tables the ledgers keep the units' observations in.
    scratch: Scratch,
    /// ADR-055: the references the units observed in the analyzed files.
    symbol_deps: SymbolLedger,
    /// ADR-069: the findings the units observed in the analyzed files.
    findings: FindingLedger,
    /// ADR-062: the record targets the units observed in the analyzed files.
    type_graph: TypeLedger,
    /// ADR-074: the analyzed functions and the `.su` files' lines.
    stack: StackEvidence,
    /// ADR-076: the external tools' SARIF results.
    sarif: SarifEvidence,
    /// ADR-077: the LCOV tracefiles.
    coverage: CoverageEvidence,
    /// ADR-079: read before the first unit, stored after the last file.
    artifacts: ArtifactEvidence,
    /// The results of the units of the file whose jobs are being merged.
    assembling: Assembling<'a>,
    /// ADR-091: the diagnostics of the database entries that are not jobs.
    unusable: Vec<Diagnostic>,
    /// ADR-097: the waiting files none of whose units gave S/P, by ordinal:
    /// for each unit its profile's number and why.
    lost: BTreeMap<usize, Vec<(usize, String)>>,
}

/// The file's S/P and its units so far, by profile.
#[derive(Default)]
struct Assembling<'a> {
    source: Option<SourceOnlyResult>,
    units: Units<'a>,
    /// The units the engine gave no result for (ADR-097): the profile's number
    /// and why.
    lost: Vec<(usize, String)>,
}

impl<'a> Analyzer<'a> {
    pub(crate) fn new(
        engine: &'a dyn EngineCalls,
        input: &'a Input,
        root: Option<&'a Path>,
        excluder: Excluder<'a>,
        cache: Option<&'a UnitCache>,
        scratch: Scratch,
    ) -> Self {
        Self {
            calls: Calls {
                engine,
                input,
                root,
                cache,
                #[cfg(test)]
                finished: None,
            },
            input,
            root,
            headers: Headers::new(input.profiles.len()),
            excluder,
            ledger: MacroLedger::new(
                input
                    .profiles
                    .iter()
                    .map(|profile| profile.id.clone())
                    .collect(),
            ),
            call_graph: CallLedger::new(
                input
                    .profiles
                    .iter()
                    .map(|profile| profile.id.clone())
                    .collect(),
                &input.embedded,
            ),
            unseen: UnseenReads::new(input.profiles.len()),
            scratch,
            symbol_deps: SymbolLedger::new(
                input
                    .profiles
                    .iter()
                    .map(|profile| profile.id.clone())
                    .collect(),
            ),
            findings: FindingLedger::new(
                input
                    .profiles
                    .iter()
                    .map(|profile| profile.id.clone())
                    .collect(),
                input.rules.clone(),
            ),
            type_graph: TypeLedger::new(
                input
                    .profiles
                    .iter()
                    .map(|profile| profile.id.clone())
                    .collect(),
            ),
            stack: StackEvidence::default(),
            sarif: SarifEvidence::default(),
            coverage: CoverageEvidence::default(),
            artifacts: ArtifactEvidence::default(),
            assembling: Assembling::default(),
            unusable: Vec::new(),
            lost: BTreeMap::new(),
        }
    }

    /// ADR-074: the `.su` files read before the analysis.
    fn with_evidence(mut self, evidence: Evidence) -> Self {
        self.stack = evidence.stack;
        self.sarif = evidence.sarif;
        self.coverage = evidence.coverage;
        self.artifacts = evidence.artifacts;
        self
    }

    /// The database entries that could not be analyzed (ADR-091): each is a
    /// unit of its profile whose analysis is not complete.
    fn with_unusable(mut self, unusable: Vec<Diagnostic>) -> Result<Self, AnalyzeError> {
        let lost = profiles_with_unusable_entries(&unusable);
        for (number, profile) in self.input.profiles.iter().enumerate() {
            if lost.contains(profile.id.as_str()) {
                self.ledger.lost_unit(&self.scratch, number)?;
                self.call_graph.lost_unit(number);
                self.type_graph.lost_unit(number);
                self.symbol_deps.lost_unit(number);
                self.unseen.lost_entry(number);
            }
        }
        self.unusable = unusable;
        Ok(self)
    }

    /// Tests: `finished` runs when each job's engine call is over.
    #[cfg(test)]
    fn with_finished(mut self, finished: &'a Finished<'a>) -> Self {
        self.calls.finished = Some(finished);
        self
    }

    /// Take the result of one engine call, in input order. Gives the file's
    /// result when this was its last call and it does not wait, or that the
    /// file has none.
    fn merge(&mut self, job: Job<'a>, done: Done) -> Result<Option<Arrived>, AnalyzeError> {
        let Job {
            ordinal,
            relative,
            step,
            last,
            ..
        } = job;
        match (step, done) {
            (Step::Source, Done::Source(result)) => {
                return Ok(Some(Arrived::File { ordinal, result }));
            }
            (Step::Source, Done::Lost(what)) => {
                return Ok(Some(lost_file(ordinal, &relative, vec![(None, what)])));
            }
            (Step::Unit { index, .. }, Done::Lost(what)) => {
                // Nothing the ledgers keep of it depends on the file's S/P.
                self.observe_result(ordinal, &relative, index, &mut lost_unit(0, what.clone()))?;
                self.assembling.lost.push((index, what));
            }
            (Step::Unit { index, entry }, Done::Unit(analysis)) => {
                self.observe_unit(ordinal, &relative, index, entry, *analysis)?;
            }
            (Step::NoUnit, Done::NoUnit) => {}
            _ => unreachable!("a call returns the result of its own step"),
        }
        if !last {
            return Ok(None);
        }
        self.number_input(&relative, ordinal)?;
        let Assembling {
            source,
            mut units,
            lost,
        } = std::mem::take(&mut self.assembling);
        units.resize_with(self.input.profiles.len(), || None);
        let analyzed = match source {
            Some(source) => {
                self.add_lost_units(&relative, &source, &mut units, lost)?;
                Some((source, units))
            }
            // The file waits for its S/P, as one without a unit does.
            None => {
                if !lost.is_empty() {
                    self.lost.insert(ordinal, lost);
                }
                None
            }
        };
        if !analyzed
            .as_ref()
            .is_some_and(|(_, units)| units.iter().all(Option::is_some))
        {
            // ADR-072: the results wait in the work table, not in memory.
            let arrival = analyzed.map(|(source, units)| Arrival {
                source,
                units: units
                    .into_iter()
                    .map(|unit| unit.map(|(_, result)| result))
                    .collect(),
            });
            let bytes = arrival
                .as_ref()
                .map(|arrival| {
                    serde_json::to_vec(arrival)
                        .map_err(|err| AnalyzeError::Analysis(err.to_string()))
                })
                .transpose()?;
            self.scratch.waiting_store(ordinal, bytes.as_deref())?;
            return Ok(None);
        }
        let (source, units) = analyzed.expect("a unit in every profile comes with S/P");
        let runs = self.runs(units, None);
        let result = Box::new(self.project(relative, source, runs)?);
        Ok(Some(Arrived::File { ordinal, result }))
    }

    /// ADR-097: among the `units` of a file with S/P `source`, those the engine
    /// gave no result for: by profile number, why.
    fn add_lost_units(
        &self,
        relative: &str,
        source: &SourceOnlyResult,
        units: &mut Units<'a>,
        lost: Vec<(usize, String)>,
    ) -> Result<(), AnalyzeError> {
        for (index, what) in lost {
            let result = lost_unit(source.functions.len(), what);
            units[index] = Some((self.entry(index, relative)?, result));
        }
        Ok(())
    }

    /// The entry of profile number `index` for the file, which is a unit of it.
    fn entry(&self, index: usize, relative: &str) -> Result<&'a Entry, AnalyzeError> {
        let root = self
            .root
            .expect("an analysis with build profiles has a root");
        self.input.profiles[index]
            .entry_for(&root.join(relative))
            .ok_or_else(|| {
                AnalyzeError::Analysis(format!(
                    "{relative}: a unit's entry is gone from its profile"
                ))
            })
    }

    /// The file is the `ordinal`th of the input: its path is found by that
    /// number, which is how a header's units are named (ADR-024).
    fn number_input(&self, relative: &str, ordinal: usize) -> Result<(), AnalyzeError> {
        let number = self.scratch.file(relative)?;
        Ok(self.scratch.store_file(number, ordinal)?)
    }

    /// One unit's result: its header observations are merged here.
    fn observe_unit(
        &mut self,
        ordinal: usize,
        relative: &str,
        index: usize,
        entry: &'a Entry,
        mut analysis: ProfileAnalysis,
    ) -> Result<(), AnalyzeError> {
        let fail =
            |err: &dyn std::fmt::Display| AnalyzeError::Analysis(format!("{relative}: {err}"));
        // Units are merged in input order, also those whose result waits.
        drop_repeated_warnings(
            &self.scratch,
            self.root,
            index,
            &entry.file,
            &mut analysis.profile.diagnostics,
        )?;
        match &self.assembling.source {
            None => self.assembling.source = Some(analysis.source),
            Some(first) if *first == analysis.source => {}
            Some(_) => {
                return Err(fail(
                    &"profiles disagree on the file's S/P (the engine must not depend on the profile)",
                ));
            }
        }
        self.observe_result(ordinal, relative, index, &mut analysis.profile)?;
        // The profiles between the last unit and this one have no result.
        self.assembling.units.resize_with(index, || None);
        self.assembling.units.push(Some((entry, analysis.profile)));
        Ok(())
    }

    /// What the ledgers keep of one unit's result, which gives them its headers.
    fn observe_result(
        &mut self,
        ordinal: usize,
        relative: &str,
        index: usize,
        result: &mut ProfileResult,
    ) -> Result<(), AnalyzeError> {
        let fail =
            |err: &dyn std::fmt::Display| AnalyzeError::Analysis(format!("{relative}: {err}"));
        let root = self
            .root
            .expect("an analysis with build profiles has a root");
        let unit_withheld = withheld(result);
        let paths = result
            .headers
            .iter()
            .map(|header| {
                headers::root_relative(root, Path::new(&header.path)).ok_or_else(|| {
                    fail(&format!(
                        "the engine reported {} as a header under the root for {}",
                        header.path, self.input.profiles[index].id
                    ))
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        self.observe_macros(index, relative, &paths, result, unit_withheld)
            .map_err(|err| fail(&err))?;
        let headers = std::mem::take(&mut result.headers);
        let unit = headers::Unit {
            ordinal,
            status: result.status,
            withheld: unit_withheld,
        };
        self.headers
            .observe(&self.scratch, index, &unit, paths.iter().zip(headers))
    }

    /// ADR-026: number the unit's analyzed files (the unit's own file, then
    /// the headers it read; an excluded one has none), renumber its points and
    /// (ADR-107) the definitions of its members' types by them, and record its
    /// macro uses and (ADR-035) include directives. `headers` are the headers'
    /// paths from the root.
    fn observe_macros(
        &mut self,
        profile: usize,
        relative: &str,
        headers: &[String],
        result: &mut ProfileResult,
        withheld: Option<EffectiveUnavailableReason>,
    ) -> Result<(), AnalyzeError> {
        let mut files = Vec::with_capacity(result.headers.len() + 1);
        // ADR-035: every analyzed file's number, also an excluded one's, as
        // the target of an include edge.
        let mut nodes = Vec::with_capacity(result.headers.len() + 1);
        let own = self.scratch.file(relative)?;
        self.unseen.unit(profile, own, !result.reads_complete);
        files.push(Some(own));
        nodes.push(own);
        for path in headers {
            let node = self.scratch.file(path)?;
            files.push((!self.excluder.matches(path)).then_some(node));
            nodes.push(node);
        }
        let renumber = |readings: &mut Vec<Vec<MacroPoints>>| {
            for points in readings {
                let mut renumbered = Vec::with_capacity(points.len());
                for point in points.iter() {
                    if let Some(file) = files[point.file as usize] {
                        renumbered.push(MacroPoints { file, ..*point });
                    }
                }
                renumbered.sort_unstable();
                *points = renumbered;
            }
        };
        for function in &mut result.functions {
            renumber(&mut function.macro_points);
        }
        for function in &mut result.effective_only {
            renumber(&mut function.macro_points);
        }
        for header in &mut result.headers {
            for function in &mut header.functions {
                renumber(&mut function.macro_points);
            }
            for function in &mut header.effective_only {
                renumber(&mut function.macro_points);
            }
        }
        let records = std::iter::once(&mut result.records)
            .chain(result.headers.iter_mut().map(|header| &mut header.records));
        for record in records.flatten().flatten() {
            for member in &mut record.layout.members {
                let target = &mut member.member_type.target;
                *target = target.and_then(|[file, line, column]| {
                    files[file as usize].map(|file| [file, line, column])
                });
            }
        }
        let uses: Vec<_> = std::iter::once(result.macros.as_ref())
            .chain(result.headers.iter().map(|header| header.macros.as_ref()))
            .collect();
        self.ledger
            .observe_unit(&self.scratch, profile, &files, &uses, withheld)?;
        let includes: Vec<_> = std::iter::once(result.includes.as_deref())
            .chain(
                result
                    .headers
                    .iter()
                    .map(|header| header.includes.as_deref()),
            )
            .collect();
        self.ledger.observe_includes(
            &self.scratch,
            profile,
            &files,
            &nodes,
            &includes,
            withheld,
        )?;
        self.call_graph
            .observe_unit(&self.scratch, profile, &files, result)?;
        self.symbol_deps
            .observe_unit(&self.scratch, profile, &files, result)?;
        uncompiled::observe_unit(&self.scratch, &files, result)?;
        self.findings
            .observe_unit(&self.scratch, profile, &files, result)?;
        self.type_graph
            .observe_unit(&self.scratch, profile, &files, &nodes, result)
    }

    /// ADR-026: the points of the file's functions, from the units that
    /// decide their E; once per function. ADR-083: a part one unit gives
    /// differently from one time it reads the function to another has that
    /// reason, also where the units differ.
    fn record_points(&mut self, runs: &[ProfileRun]) -> Result<(), AnalyzeError> {
        for (profile, run) in runs.iter().enumerate() {
            match &run.built {
                Built::Missing => {}
                Built::Unit { profile: unit, .. } => {
                    let points = unit
                        .functions
                        .iter()
                        .map(|function| &function.macro_points)
                        .chain(
                            unit.effective_only
                                .iter()
                                .map(|function| &function.macro_points),
                        );
                    for readings in points {
                        self.add_agreed_points(profile, readings, Dependence::Inclusion)?;
                    }
                }
                Built::Header(header) => {
                    let points = header
                        .functions
                        .iter()
                        .map(|function| &function.points)
                        .chain(
                            header
                                .effective_only
                                .iter()
                                .map(|function| &function.points),
                        );
                    for points in points {
                        self.add_agreed_points(
                            profile,
                            &points.distinct,
                            Dependence::TranslationUnit,
                        )?;
                        for readings in &points.within_unit {
                            let (_, dependent) = agreed_points(readings);
                            self.mark_dependent(profile, dependent, Dependence::Inclusion)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Add what `distinct` agree on of one function's points, and mark what
    /// they do not as dependent for `reason`.
    fn add_agreed_points(
        &mut self,
        profile: usize,
        distinct: &[Vec<MacroPoints>],
        reason: Dependence,
    ) -> Result<(), AnalyzeError> {
        let (agreed, dependent) = agreed_points(distinct);
        self.ledger.add_points(&self.scratch, profile, &agreed)?;
        self.mark_dependent(profile, dependent, reason)
    }

    fn mark_dependent(
        &mut self,
        profile: usize,
        dependent: Vec<(u32, u32, MacroPart)>,
        reason: Dependence,
    ) -> Result<(), AnalyzeError> {
        for (file, definition, part) in dependent {
            self.ledger
                .dependent(&self.scratch, profile, file, definition, part, reason)?;
        }
        Ok(())
    }

    /// The file's result; its macro definitions wait for their per-profile
    /// values.
    fn project(
        &mut self,
        relative: String,
        mut source: SourceOnlyResult,
        runs: Vec<ProfileRun>,
    ) -> Result<FileResult, AnalyzeError> {
        self.record_points(&runs)?;
        let written = std::mem::take(&mut source.written_identifiers);
        let macro_bodies = std::mem::take(&mut source.macro_bodies);
        let clang_version = source.clang_version.clone();
        let units = UnitPaths::of(&self.scratch, &runs)?;
        let targets = TargetPaths::of(&self.scratch, &runs)?;
        let (mut file, diagnostics, keys, probes, variable_states) = project_source_with(
            relative,
            source,
            runs,
            &units,
            &targets,
            self.root,
            FunctionOptions {
                profile_stats: self.input.profile_stats,
                isr_names: &self.input.embedded.isr_names,
            },
        )?;
        // ADR-074: the values from the `.su` lines of this file.
        let profiles: Vec<String> = self
            .input
            .profiles
            .iter()
            .map(|profile| profile.id.clone())
            .collect();
        self.stack.add_values(
            &self.scratch,
            &profiles,
            &file.path,
            &mut file.functions,
            &probes,
        )?;
        self.coverage
            .add_values(&self.scratch, &profiles, self.root, &mut file)?;
        let number = self.scratch.file(&file.path)?;
        store_function_counts(&self.scratch, number, &file.values, &profiles)?;
        self.type_graph.stored(&self.scratch, number, &file)?;
        // ADR-076: the findings of the external tools' results in this file.
        let imported = self.sarif.findings_of(
            &self.scratch,
            &profiles,
            self.root,
            &file.path,
            &file.functions,
        )?;
        self.findings
            .stored(&self.scratch, number, &clang_version, &imported)?;
        self.call_graph
            .stored(&self.scratch, number, &file.functions, &keys)?;
        self.symbol_deps
            .stored(&self.scratch, number, &file.variables, &variable_states)?;
        uncompiled::stored(&self.scratch, number, &file, &written, &macro_bodies)?;
        let ids: Vec<String> = file
            .macros
            .iter()
            .map(|definition| definition.id.clone())
            .collect();
        self.ledger
            .stored(&self.scratch, number, &file.path, &ids, &file.values)?;
        Ok(FileResult {
            file,
            diagnostics,
            clang_version,
        })
    }

    /// What the work table kept for the waiting file `relative`, with each
    /// profile's entry for it.
    fn arrival(&self, relative: &str, bytes: &[u8]) -> Result<Analyzed<'a>, AnalyzeError> {
        let Arrival { source, units } = serde_json::from_slice(bytes)
            .map_err(|err| AnalyzeError::Analysis(format!("{relative}: {err}")))?;
        let units = units
            .into_iter()
            .enumerate()
            .map(|(index, result)| {
                result
                    .map(|result| Ok((self.entry(index, relative)?, result)))
                    .transpose()
            })
            .collect::<Result<_, AnalyzeError>>()?;
        Ok((source, units))
    }

    /// Each profile's role for a file that is not a unit in every profile:
    /// its unit, the observations of the units that read it, or neither.
    fn runs(&self, units: Units<'a>, read: Option<HeaderUse>) -> Vec<ProfileRun<'a>> {
        let mut read = read.map_or_else(
            || (0..self.input.profiles.len()).map(|_| None).collect(),
            |header| header.profiles,
        );
        self.input
            .profiles
            .iter()
            .zip(units)
            .zip(read.drain(..))
            .map(|((profile, unit), header)| ProfileRun {
                id: &profile.id,
                built: match (unit, header) {
                    (Some((entry, profile)), _) => Built::Unit {
                        entry,
                        profile: Box::new(profile),
                    },
                    (None, Some(header)) => Built::Header(Box::new(header)),
                    (None, None) => Built::Missing,
                },
            })
            .collect()
    }
}

impl Analysis for Analyzer<'_> {
    fn unusable(&self) -> &[Diagnostic] {
        &self.unusable
    }

    fn run(
        mut self,
        jobs: impl Iterator<Item = (PathBuf, String)> + Send,
        workers: usize,
        store: &mut dyn FnMut(Arrived) -> bool,
    ) -> Result<u64, AnalyzeError> {
        let calls = self.calls;
        let mut files = 0;
        let run = ordered(
            calls.plan(jobs),
            workers,
            |job| {
                let done = calls.call(&job);
                (job, done)
            },
            |_, (job, done)| {
                let ordinal = job.ordinal;
                files = ordinal + 1;
                if let Some(arrived) = self.merge(job, done?)?
                    && !store(arrived)
                {
                    return Err(Halt::Stopped);
                }
                Ok(())
            },
        );
        match ended(run, 0)? {
            Some(stopped) => Ok(stopped),
            None => self.finish(files, workers, store),
        }
    }
}

impl<'a> Analyzer<'a> {
    /// After the `jobs` jobs: the waiting input files in input order, then the
    /// files the units read that are neither jobs nor excluded, by path, after
    /// the jobs (ADR-024); then the macro values.
    fn finish(
        mut self,
        jobs: usize,
        workers: usize,
        store: &mut dyn FnMut(Arrived) -> bool,
    ) -> Result<u64, AnalyzeError> {
        let calls = self.calls;
        let profiles = self.input.profiles.len();
        // The waiting files, a few at a time in input order: the paths come from
        // the work tables on this thread, the engine calls run in parallel.
        let root = self.root;
        let mut after = None;
        loop {
            let batch = self.scratch.waiting_after(after, WAITING_BATCH)?;
            let Some(&(last, _)) = batch.last() else {
                break;
            };
            after = Some(last);
            let waiting = batch
                .into_iter()
                .map(|(ordinal, analyzed)| {
                    Ok(Waiting {
                        ordinal,
                        relative: self.scratch.path_of_ordinal(ordinal)?,
                        analyzed,
                    })
                })
                .collect::<Result<Vec<_>, AnalyzeError>>()?;
            let run = ordered(
                waiting.into_iter(),
                workers,
                // A file without any unit is analyzed source-only.
                |waiting: Waiting| {
                    let called = (!waiting.analyzed).then(|| {
                        let root = root.expect("an analysis with waiting files has a root");
                        calls.source_only(&root.join(&waiting.relative), &waiting.relative)
                    });
                    (waiting, called)
                },
                |_, (waiting, called)| {
                    let read = self.headers.take(&self.scratch, &waiting.relative)?;
                    let stored = self
                        .scratch
                        .waiting_take(waiting.ordinal)
                        .map_err(AnalyzeError::from)?;
                    let lost = self.lost.remove(&waiting.ordinal).unwrap_or_default();
                    let (source, units) = match (called, stored) {
                        (Some(Ok(source)), None) => {
                            let mut units = (0..profiles).map(|_| None).collect();
                            self.add_lost_units(&waiting.relative, &source, &mut units, lost)?;
                            (source, units)
                        }
                        (Some(Err(NoResult::Stop(err))), None) => return Err(err.into()),
                        (Some(Err(NoResult::Lost(what))), None) => {
                            if read.is_some() {
                                return Err(not_the_input(&waiting.relative, &what).into());
                            }
                            let mut why: Vec<_> = lost
                                .into_iter()
                                .map(|(index, what)| {
                                    (Some(self.input.profiles[index].id.clone()), what)
                                })
                                .collect();
                            if why.is_empty() {
                                why.push((None, what));
                            }
                            return if store(lost_file(waiting.ordinal, &waiting.relative, why)) {
                                Ok(())
                            } else {
                                Err(Halt::Stopped)
                            };
                        }
                        (None, Some(bytes)) => self.arrival(&waiting.relative, &bytes)?,
                        _ => unreachable!("a file's results wait if and only if it has units"),
                    };
                    if let Some(header) = &read
                        && header.sha256 != source.input_hash
                    {
                        return Err(Halt::from(AnalyzeError::Analysis(format!(
                            "{} changed during the analysis",
                            waiting.relative
                        ))));
                    }
                    let runs = self.runs(units, read);
                    let ordinal = waiting.ordinal;
                    let result = self.project(waiting.relative, source, runs)?;
                    if store(Arrived::File {
                        ordinal,
                        result: Box::new(result),
                    }) {
                        Ok(())
                    } else {
                        Err(Halt::Stopped)
                    }
                },
            );
            if let Some(stopped) = ended(run, 0)? {
                return Ok(stopped);
            }
        }
        let Some(root) = self.root else {
            return self.store_macros(0, store);
        };
        // A job that is a unit in every profile keeps its own E. Without
        // profiles no unit read a header, and the jobs have no numbers.
        for ordinal in 0..if profiles == 0 { 0 } else { jobs } {
            let path = self.scratch.path_of_ordinal(ordinal)?;
            self.headers.discard(&self.scratch, &path)?;
        }
        let input_excluded = self.excluder.count();
        let added = self
            .headers
            .paths(&self.scratch)?
            .into_iter()
            .filter(|relative| !self.excluder.excludes(relative))
            .collect::<Vec<_>>();
        let added_excluded = self.excluder.count() - input_excluded;
        let run = ordered(
            added.into_iter().zip(jobs..),
            workers,
            |(relative, ordinal)| {
                let source = calls.source_only(&root.join(&relative), &relative);
                (relative, ordinal, source)
            },
            |_, (relative, ordinal, source)| {
                let source = source.map_err(|err| match err {
                    NoResult::Lost(what) => not_the_input(&relative, &what),
                    NoResult::Stop(err) => err,
                })?;
                let header = self
                    .headers
                    .take(&self.scratch, &relative)?
                    .ok_or_else(|| {
                        AnalyzeError::Analysis(format!("{relative} has no header readings"))
                    })?;
                if header.sha256 != source.input_hash {
                    return Err(Halt::from(AnalyzeError::Analysis(format!(
                        "{relative} changed during the analysis"
                    ))));
                }
                let units = (0..profiles).map(|_| None).collect();
                let runs = self.runs(units, Some(header));
                self.number_input(&relative, ordinal)?;
                let result = self.project(relative, source, runs)?;
                if store(Arrived::File {
                    ordinal,
                    result: Box::new(result),
                }) {
                    Ok(())
                } else {
                    Err(Halt::Stopped)
                }
            },
        );
        if let Some(stopped) = ended(run, added_excluded)? {
            return Ok(stopped);
        }
        self.store_macros(added_excluded, store)
    }

    /// Hand every stored file's macro values to `store`, once every unit has
    /// been analyzed (ADR-026); gives `added_excluded` back.
    fn store_macros(
        self,
        added_excluded: u64,
        store: &mut dyn FnMut(Arrived) -> bool,
    ) -> Result<u64, AnalyzeError> {
        if !self
            .ledger
            .into_values(&self.scratch, &self.unseen, &mut |values| {
                store(Arrived::Macros(values))
            })?
        {
            return Ok(added_excluded);
        }
        if !self
            .call_graph
            .into_values(&self.scratch, &self.unseen, &mut |values| {
                store(Arrived::Calls(values))
            })?
        {
            return Ok(added_excluded);
        }
        if !self
            .symbol_deps
            .into_values(&self.scratch, &self.unseen, &mut |values| {
                store(Arrived::Symbols(values))
            })?
        {
            return Ok(added_excluded);
        }
        if !uncompiled::into_values(&self.scratch, &mut |values| {
            store(Arrived::Uncompiled(values))
        })? {
            return Ok(added_excluded);
        }
        if !self.findings.into_values(&self.scratch, &mut |values| {
            store(Arrived::Findings(values))
        })? {
            return Ok(added_excluded);
        }
        if !self
            .type_graph
            .into_values(&self.scratch, &mut |values| store(Arrived::Types(values)))?
        {
            return Ok(added_excluded);
        }
        let profiles: Vec<String> = self
            .input
            .profiles
            .iter()
            .map(|profile| profile.id.clone())
            .collect();
        let mut inputs = self.stack.inputs(&self.scratch, &profiles)?;
        inputs.extend(self.sarif.inputs(&self.scratch, &profiles)?);
        inputs.extend(self.coverage.inputs(&self.scratch, &profiles)?);
        inputs.extend(self.artifacts.inputs);
        inputs.sort_by_key(|input| input.id);
        if !inputs.is_empty() {
            let artifacts = self.artifacts.artifacts;
            store(Arrived::Evidence { inputs, artifacts });
        }
        Ok(added_excluded)
    }
}

/// A projected file: its snapshot, its diagnostics, for each function how
/// the units identify it and what the `.su` lines are matched to it with, and
/// for each variable its state in every profile.
type ProjectedFile = (
    FileSnapshot,
    Vec<Diagnostic>,
    Vec<FunctionKey>,
    Vec<StackProbe>,
    Vec<Vec<VariableState>>,
);

/// A file's result without build profiles (source-only analysis).
pub(crate) fn analyze_source(
    engine: &dyn EngineCalls,
    cache: Option<&UnitCache>,
    absolute: &Path,
    relative: String,
) -> Result<FileResult, NoResult> {
    let source = source_only(engine, cache, absolute, &relative)?;
    let clang_version = source.clang_version.clone();
    let (file, diagnostics, ..) = project_source_with(
        relative,
        source,
        Vec::new(),
        &UnitPaths::default(),
        &TargetPaths::default(),
        None,
        FunctionOptions {
            profile_stats: false,
            isr_names: &BTreeSet::new(),
        },
    )?;
    Ok(FileResult {
        file,
        diagnostics,
        clang_version,
    })
}

fn tool_info(clang_version: String) -> ToolInfo {
    ToolInfo {
        lcm_version: env!("CARGO_PKG_VERSION").to_string(),
        engine_abi_version: ABI_VERSION,
        clang_version,
    }
}

/// Project the file's S/P evidence, and each profile's E/D, using the caller's
/// already resolved display name. Neither the host path nor the input
/// mechanism participates in IDs or diagnostic locations here.
/// What the input asks of each function beside the engine's values.
#[derive(Clone, Copy)]
pub(crate) struct FunctionOptions<'a> {
    /// `--profile-stats`: the statistics over the profiles' values.
    pub(crate) profile_stats: bool,
    /// ADR-068 `isr_names`.
    pub(crate) isr_names: &'a BTreeSet<NamePattern>,
}

fn project_source_with(
    relative: String,
    result: SourceOnlyResult,
    runs: Vec<ProfileRun>,
    units: &UnitPaths,
    targets: &TargetPaths,
    root: Option<&Path>,
    options: FunctionOptions,
) -> Result<ProjectedFile, AnalyzeError> {
    let FunctionOptions {
        profile_stats,
        isr_names,
    } = options;
    let file_entity = relative.clone();
    let sloc = result
        .values
        .iter()
        .find_map(
            |value| match (value.metric_id.as_str(), &value.measurement) {
                ("SLOC", Measurement::Available { value }) => Some(*value),
                _ => None,
            },
        )
        .expect(RECEIVED);
    let mut values = result
        .values
        .into_iter()
        .map(|value| {
            metric(
                value.metric_id,
                value.scope,
                EntityKind::File,
                file_entity.clone(),
                value.measurement.into(),
            )
        })
        .collect::<Result<Vec<_>, AnalyzeError>>()?;
    let mut function_loc = Vec::new();
    let mut s_complexity = Vec::new();
    let mut name_diagnostics = Vec::new();
    let mut dependent_diagnostics = Vec::new();
    // ADR-051: for each function (source functions, then `effective_only`
    // ones), its linkage in each profile.
    let mut linkages: Vec<Vec<Linkage>> = Vec::new();
    // ADR-074: for each function, where its head is and what it is called.
    let mut probes: Vec<StackProbe> = Vec::new();
    let preprocessed: Vec<_> = runs.iter().map(preprocessed).collect();
    let functions = result
        .functions
        .into_iter()
        .enumerate()
        .map(|(index, function)| {
            let range = function.source_range;
            let loc = range.end[0] - range.start[0];
            let id = serde_json::to_string(&(
                &relative,
                range.start,
                &function.signature,
                &function.condition_path,
                [function.braces.open, function.braces.close],
            ))
            .map_err(|err| AnalyzeError::Analysis(err.to_string()))?;
            let loc = Measurement::Available {
                value: i64::from(loc) + 1,
            };
            function_loc.push(loc.clone());
            s_complexity.push(function.s_complexity.clone());
            let s_measurement = function.s_complexity.clone();
            let function_metrics = [
                (Scope::S, "FUNCTION_LOC", loc),
                (Scope::S, "S_COMPLEXITY", function.s_complexity),
                (Scope::S, "S_BRANCH_COUNT", function.s_branch_count),
                (Scope::S, "S_LOOP_COUNT", function.s_loop_count),
                (Scope::S, "S_CONDITION_COUNT", function.s_condition_count),
                (Scope::S, "NESTING_DEPTH", function.nesting_depth),
                (Scope::S, "RETURN_COUNT", function.return_count),
                (Scope::S, "PARAMETER_COUNT", function.parameter_count),
                (Scope::S, "STATEMENT_COUNT", function.statement_count),
                (
                    Scope::S,
                    "COGNITIVE_COMPLEXITY",
                    function.cognitive_complexity,
                ),
                (Scope::S, "CONTINUATION_COUNT", function.continuation_count),
                (Scope::P, "PP_BRANCH_COUNT", function.pp_branch_count),
                (Scope::P, "PP_ELIF_COUNT", function.pp_elif_count),
                (Scope::P, "PP_DEPTH", function.pp_depth),
                (Scope::P, "P_COMPLEXITY", function.p_complexity),
            ];
            let mut values = function_metrics
                .into_iter()
                .map(|(scope, metric_id, measurement)| {
                    metric(
                        metric_id.into(),
                        scope,
                        EntityKind::Function,
                        id.clone(),
                        measurement.into(),
                    )
                })
                .collect::<Result<Vec<_>, _>>()?;
            // ADR-052: the Halstead volume and the maintainability index.
            for (metric_id, scope, reading) in [
                (
                    "HALSTEAD_VOLUME",
                    Scope::S,
                    source_metrics::halstead_volume(
                        function.halstead_length,
                        function.halstead_vocabulary,
                        &s_measurement,
                    ),
                ),
                (
                    "MAINTAINABILITY_INDEX",
                    Scope::C,
                    source_metrics::maintainability_index(
                        function.halstead_length,
                        function.halstead_vocabulary,
                        &s_measurement,
                        function.range_sloc,
                    ),
                ),
            ] {
                values.push(metric(
                    metric_id.into(),
                    scope,
                    EntityKind::Function,
                    id.clone(),
                    reading,
                )?);
            }
            let mut names = Vec::new();
            let mut function_linkage = Vec::with_capacity(runs.len());
            let mut translation_units = Vec::new();
            let mut accesses = Vec::new();
            let mut isr_evidence = Vec::new();
            let mut compiled = Vec::new();
            for (run, preprocessed) in runs.iter().zip(&preprocessed) {
                let mut judgement = isr::Judgement::None;
                let effect = match &run.built {
                    Built::Missing => {
                        function_linkage.push(Linkage::None);
                        Effect::Missing
                    }
                    Built::Unit { profile, .. } => {
                        let effect = &profile.functions[index];
                        judgement = unit_interrupt(&effect.definitions);
                        names.extend(
                            definition_names(&effect.definitions).map(|name| (run.id, name)),
                        );
                        function_linkage.push(unit_linkage(&effect.definitions));
                        translation_units.extend(unit_compiled(
                            run.id,
                            &relative,
                            &effect.effective,
                        ));
                        compiled.extend(
                            CompiledUse::of_unit(&effect.effective, &effect.compiled)
                                .entry(run.id, None),
                        );
                        Effect::Measured(effect.effective.clone())
                    }
                    Built::Header(header) => {
                        let function = &header.functions[index];
                        compiled.extend(function.fingerprints.entry(run.id, None));
                        translation_units.extend(header_compiled(
                            run.id,
                            &function.compiled,
                            &function.effective,
                            None,
                            units,
                            |value| effective_values(&id, run.id, value, Some(&s_measurement)),
                        )?);
                        names.extend(function.names.iter().map(|name| (run.id, name.as_str())));
                        function_linkage.push(agreed_linkage(
                            &function.internal,
                            &mut dependent_diagnostics,
                            || Dependent {
                                path: &relative,
                                units,
                                profile_id: run.id,
                                source_range: Some(range),
                            },
                        ));
                        judgement = agreed_interrupt(
                            &function.interrupt,
                            &mut dependent_diagnostics,
                            || Dependent {
                                path: &relative,
                                units,
                                profile_id: run.id,
                                source_range: Some(range),
                            },
                        );
                        agreed(
                            &function.effective,
                            None,
                            &mut dependent_diagnostics,
                            || Dependent {
                                path: &relative,
                                units,
                                profile_id: run.id,
                                source_range: Some(range),
                            },
                        )
                    }
                };
                accesses.extend(accesses_of(run.id, &effect));
                values.extend(effective_values(&id, run.id, effect, Some(&s_measurement))?);
                isr::push_complexity(
                    &mut values,
                    &mut isr_evidence,
                    &id,
                    run.id,
                    judgement,
                    &names_in(&names, run.id),
                    isr_names,
                )?;
                // ADR-027: the selected arms that start in the function's range.
                let skipped = match &run.built {
                    Built::Missing => false,
                    Built::Unit { profile, .. } => {
                        headers::skipped(&profile.functions[index].effective)
                    }
                    Built::Header(header) => header.functions[index].compiled.is_empty(),
                };
                let reading = match preprocessed {
                    Err((availability, reason)) => Reading::unavailable(*availability, *reason),
                    Ok(_) if skipped => Reading::empty(),
                    Ok(Preprocessed { arms, .. }) => {
                        let [begin, end] = function.conditional_arms;
                        let count = arms.partition_point(|&arm| arm < end)
                            - arms.partition_point(|&arm| arm < begin);
                        reading_of(Outcome::Value(count as i64))
                    }
                };
                values.push(build_metric(
                    "PP_ACTIVE_BRANCH_COUNT",
                    Scope::E,
                    EntityKind::Function,
                    &id,
                    Some(run.id),
                    reading,
                )?);
            }
            if profile_stats {
                push_profile_statistics(&mut values, &id)?;
            }
            linkages.push(function_linkage);
            probes.push(StackProbe {
                names: names
                    .iter()
                    .map(|(profile, name)| ((*profile).to_owned(), (*name).to_owned()))
                    .collect(),
                head: (range.start[0], function.braces.open[0]),
            });
            let effective_name = match effective_name(&names) {
                Ok(name) => name.filter(|&name| Some(name) != function.name.as_deref()),
                Err(()) => {
                    name_diagnostics.push(inconsistent_names(&relative, range, &names));
                    None
                }
            };
            accesses.sort();
            isr_evidence.sort();
            Ok(FunctionSnapshot {
                calls: Vec::new(),
                translation_units,
                accesses,
                isr_evidence,
                values,
                id,
                name: function.name,
                arm_names: function.arm_names,
                effective_name: effective_name.map(str::to_owned),
                origin: FunctionOrigin::Source,
                source_range: range,
                written_sha256: Some(function.written_sha256),
                compiled,
            })
        })
        .collect::<Result<Vec<_>, AnalyzeError>>()?;
    // ADR-019: when the function set is not established, no aggregate over it
    // is claimed; each is unknown for the scan's reason.
    let count = result.function_count;
    let aggregate = |reading: Reading| match &count {
        Measurement::Available { .. } => reading,
        Measurement::Unknown { reason } => Reading::unknown(*reason),
    };
    for (metric_id, scope, reading) in [
        ("FUNCTION_COUNT", Scope::S, count.clone().into()),
        (
            "RECORD_TYPE_COUNT",
            Scope::S,
            result.record_count.clone().into(),
        ),
        (
            "S_TOTAL",
            Scope::S,
            aggregate(source_metrics::total(&s_complexity)),
        ),
        (
            "S_MAX",
            Scope::S,
            aggregate(source_metrics::maximum(&s_complexity)),
        ),
        (
            "S_AVERAGE",
            Scope::S,
            aggregate(source_metrics::average(&s_complexity)),
        ),
        (
            "MAX_FUNCTION_LOC",
            Scope::S,
            aggregate(source_metrics::maximum(&function_loc)),
        ),
        (
            "AVG_FUNCTION_LOC",
            Scope::S,
            aggregate(source_metrics::average(&function_loc)),
        ),
        (
            "PP_DIRECTIVE_DENSITY",
            Scope::P,
            source_metrics::ratio(result.directive_count, sloc),
        ),
        (
            "PP_CONDITIONAL_RATIO",
            Scope::P,
            source_metrics::ratio(result.conditional_sloc, sloc),
        ),
    ] {
        values.push(metric(
            metric_id.into(),
            scope,
            EntityKind::File,
            file_entity.clone(),
            reading,
        )?);
    }
    for (run, preprocessed) in runs.iter().zip(&preprocessed) {
        values.push(unresolved_expansion_count(
            run,
            &file_entity,
            units,
            &mut dependent_diagnostics,
        )?);
        // ADR-027: the file's selected arms and undefined names in the profile.
        for (metric_id, scope, count) in [
            (
                "PP_ACTIVE_BRANCH_COUNT",
                Scope::E,
                preprocessed.as_ref().map(|found| found.arms.len()),
            ),
            (
                // ADR-063: how many different shapes the units gave the file.
                "PP_VARIANT_COUNT",
                Scope::E,
                preprocessed.as_ref().map(|found| found.variants),
            ),
            (
                "PP_UNDEFINED_MACRO_COUNT",
                Scope::M,
                preprocessed.as_ref().map(|found| found.undefined),
            ),
            (
                "M_REDEFINITION_COUNT",
                Scope::M,
                preprocessed.as_ref().map(|found| found.redefined),
            ),
        ] {
            let reading = match count {
                Ok(count) => reading_of(Outcome::Value(count as i64)),
                Err((availability, reason)) => Reading::unavailable(*availability, *reason),
            };
            values.push(build_metric(
                metric_id,
                scope,
                EntityKind::File,
                &file_entity,
                Some(run.id),
                reading,
            )?);
        }
    }
    // ADR-059: the E of the file's struct/union definitions in each profile.
    let record_runs = runs
        .iter()
        .map(|run| {
            record_run(
                run,
                &relative,
                units,
                targets,
                &result.records,
                &mut dependent_diagnostics,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let enums = layouts::enums(&relative, &runs, units, &mut dependent_diagnostics)?;
    let mut functions = functions;
    // ADR-046: how each function is identified in the units' results.
    let mut keys: Vec<FunctionKey> = (0..functions.len())
        .map(|index| FunctionKey::Source(u32::try_from(index).expect("fewer than 2^32 functions")))
        .collect();
    for (function, key, names) in effective_only_functions(
        &relative,
        &runs,
        units,
        options,
        &mut name_diagnostics,
        &mut dependent_diagnostics,
        &mut linkages,
    )? {
        // ADR-074: no braces are known of every record; its whole range is
        // its head.
        probes.push(StackProbe {
            names,
            head: (function.source_range.start[0], function.source_range.end[0]),
        });
        functions.push(function);
        keys.push(key);
    }
    for (run_index, run) in runs.iter().enumerate() {
        let counted = counted_functions(run, &functions)?;
        values.push(build_metric(
            "FUNCTION_COUNT",
            Scope::E,
            EntityKind::File,
            &file_entity,
            Some(run.id),
            match &counted {
                Counted::Functions(counted) => reading_of(Outcome::Value(counted.len() as i64)),
                Counted::Unavailable(availability, reason) => {
                    Reading::unavailable(*availability, *reason)
                }
            },
        )?);
        // ADR-059: the definitions the profile read.
        values.push(build_metric(
            "RECORD_TYPE_COUNT",
            Scope::E,
            EntityKind::File,
            &file_entity,
            Some(run.id),
            record_runs[run_index].count(),
        )?);
        // ADR-064: the same file and profile, available where FUNCTION_COUNT is.
        values.push(build_metric(
            "FIXED_WIDTH_TYPE_RATIO",
            Scope::E,
            EntityKind::File,
            &file_entity,
            Some(run.id),
            fixed_width_ratio(run, &counted, &relative, units, &mut dependent_diagnostics)?,
        )?);
        // ADR-068: the handlers among the file's functions, by their
        // judgement, not their E.
        values.push(build_metric(
            "ISR_COUNT",
            Scope::E,
            EntityKind::File,
            &file_entity,
            Some(run.id),
            match profile_unavailable(run) {
                Some((availability, reason)) => Reading::unavailable(availability, reason),
                None => isr::count(run.id, &functions)?,
            },
        )?);
        // ADR-051: the same file, profile and set of functions.
        let (public_api, static_ratio) = linkage_readings(
            run,
            &counted,
            &linkages,
            run_index,
            &relative,
            units,
            &mut dependent_diagnostics,
        )?;
        for (metric_id, reading) in [
            ("PUBLIC_API_COUNT", public_api),
            ("STATIC_FUNCTION_RATIO", static_ratio),
        ] {
            values.push(build_metric(
                metric_id,
                Scope::I,
                EntityKind::File,
                &file_entity,
                Some(run.id),
                reading,
            )?);
        }
    }

    // A function that several names are given to (ADR-025 R3) is measured as
    // any other: the warning does not make the file partial.
    let partial = result
        .diagnostics
        .iter()
        .any(|d| d.code != DiagnosticCode::FunctionNameVaries);
    let mut diagnostics: Vec<Diagnostic> = result
        .diagnostics
        .into_iter()
        .map(|d| Diagnostic {
            severity: DiagnosticSeverity::Warning,
            code: code_tag(&d.code),
            message: d.message,
            path: relative.clone(),
            build_profile_id: None,
            source_range: Some(d.source_range),
            location: None,
        })
        .collect();
    let mut analysis_status = if partial {
        AnalysisStatus::Partial
    } else {
        AnalysisStatus::Complete
    };
    let profile_ids: Vec<&str> = runs.iter().map(|run| run.id).collect();
    let (variables, variable_states) =
        variables::variables(&relative, &runs, units, &mut dependent_diagnostics)?
            .into_iter()
            .unzip();
    let mut file_profiles = Vec::with_capacity(runs.len());
    for run in runs {
        file_profiles.push(match run.built {
            Built::Missing => FileProfile {
                build_profile_id: run.id.to_owned(),
                analysis_status: AnalysisStatus::NotAnalyzed,
                command_hash: None,
                dependency_hash: None,
                translation_units: None,
            },
            // ADR-024: the units' own diagnostics stay with the units.
            Built::Header(header) => {
                let status = if header.partial {
                    analysis_status = AnalysisStatus::Partial;
                    AnalysisStatus::Partial
                } else {
                    AnalysisStatus::Complete
                };
                FileProfile {
                    build_profile_id: run.id.to_owned(),
                    analysis_status: status,
                    command_hash: None,
                    dependency_hash: None,
                    translation_units: Some(
                        header
                            .translation_units
                            .iter()
                            .map(|&unit| units[unit].clone())
                            .collect(),
                    ),
                }
            }
            Built::Unit { entry, profile } => {
                let status = match profile.status {
                    ProfileStatus::Complete => AnalysisStatus::Complete,
                    ProfileStatus::Partial => {
                        analysis_status = AnalysisStatus::Partial;
                        AnalysisStatus::Partial
                    }
                };
                diagnostics.extend(profile.diagnostics.iter().map(|d| {
                    Diagnostic {
                        severity: match d.severity {
                            Severity::Error => DiagnosticSeverity::Error,
                            Severity::Warning => DiagnosticSeverity::Warning,
                        },
                        code: code_tag(&ProfileCode::from(d.code)),
                        message: match d.code {
                            ProfileDiagnosticCode::InternalError => internal_error(&d.message),
                            _ => d.message.clone(),
                        },
                        path: relative.clone(),
                        build_profile_id: Some(run.id.to_owned()),
                        // Only a point in the analyzed file itself has a range here.
                        source_range: d
                            .path
                            .as_deref()
                            .filter(|path| Path::new(path) == entry.file)
                            .zip(d.line)
                            .map(|(_, line)| {
                                let point = [line, d.column.unwrap_or(1)];
                                SourceRange {
                                    start: point,
                                    end: point,
                                }
                            }),
                        location: d
                            .path
                            .as_deref()
                            .zip(d.line)
                            .map(|(path, line)| location(root, path, line, d.column)),
                    }
                }));
                FileProfile {
                    build_profile_id: run.id.to_owned(),
                    analysis_status: status,
                    command_hash: Some(command_hash(&entry.arguments)?),
                    dependency_hash: Some(dependency_hash(&profile)),
                    translation_units: None,
                }
            }
        });
    }
    diagnostics.extend(name_diagnostics);
    diagnostics.extend(dependent_diagnostics);
    let macros = result
        .macros
        .into_iter()
        .map(|definition| macro_snapshot(&relative, definition))
        .collect::<Result<Vec<_>, _>>()?;
    let records = result
        .records
        .into_iter()
        .enumerate()
        .map(|(index, record)| {
            record_snapshot(&relative, record, &profile_ids, &record_runs, index)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let snapshot = FileSnapshot {
        path: relative,
        input_hash: result.input_hash,
        analysis_status,
        profiles: file_profiles,
        values,
        functions,
        macros,
        records,
        enums,
        variables,
        // The edges are known once every unit has been analyzed (ADR-035).
        includes: Vec::new(),
        symbol_references: Vec::new(),
        variable_references: Vec::new(),
        variable_declarations: Vec::new(),
        uncompiled: Vec::new(),
        findings: Vec::new(),
        findings_availability: Vec::new(),
        outside: result
            .outside
            .into_iter()
            .map(|one| OutsideText {
                start_line: one.start_line,
                end_line: one.end_line,
                sha256: one.sha256,
            })
            .collect(),
    };
    Ok((snapshot, diagnostics, keys, probes, variable_states))
}

/// The envelope's snake_case spelling of a diagnostic code.
pub(crate) fn code_tag(code: &impl Serialize) -> String {
    match serde_json::to_value(code) {
        Ok(serde_json::Value::String(tag)) => tag,
        other => unreachable!("diagnostic codes serialize as strings: {other:?}"),
    }
}

fn sha256_tag(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

/// SHA-256 of the argv as a compact JSON array of strings.
fn command_hash(arguments: &[String]) -> Result<String, AnalyzeError> {
    serde_json::to_vec(arguments)
        .map(|json| sha256_tag(&json))
        .map_err(|err| AnalyzeError::Analysis(err.to_string()))
}

/// SHA-256 over the lines `path NUL sha256 LF` of every file Clang read,
/// sorted by path.
fn dependency_hash(profile: &ProfileResult) -> String {
    let mut dependencies: Vec<_> = profile.dependencies.iter().collect();
    dependencies.sort_by(|a, b| a.path.cmp(&b.path));
    let mut lines = String::new();
    for dependency in dependencies {
        lines.push_str(&dependency.path);
        lines.push('\0');
        lines.push_str(&dependency.sha256);
        lines.push('\n');
    }
    sha256_tag(lines.as_bytes())
}

/// What a metric value is: a number, or why there is none.
enum Outcome {
    Value(i64),
    Unavailable(Availability, UnavailableReason),
}

fn reading_of(outcome: Outcome) -> Reading {
    match outcome {
        Outcome::Value(value) => Reading {
            value: Some(value.into()),
            availability: Availability::Available,
            reason: None,
            numerator: None,
            denominator: None,
        },
        Outcome::Unavailable(availability, reason) => Reading {
            value: None,
            availability,
            reason: Some(reason),
            numerator: None,
            denominator: None,
        },
    }
}

/// The E of one entity in one profile.
enum Effect {
    /// The profile neither analyzes the file nor reads it.
    Missing,
    Measured(EffectiveMeasurement),
    /// ADR-024: the units that read the header give different values.
    Dependent,
}

/// Where a value whose units disagree is written (ADR-024).
pub(crate) struct Dependent<'a> {
    pub(crate) path: &'a str,
    /// The root-relative paths of the input files, by input ordinal.
    pub(crate) units: &'a UnitPaths,
    pub(crate) profile_id: &'a str,
    /// The function's range; `None` for a value of the file.
    pub(crate) source_range: Option<SourceRange>,
}

/// The profile's E from what its units gave (ADR-024), with the warning that
/// names the units when they disagree.
fn agreed<'a>(
    agreement: &Agreement<EffectiveMeasurement>,
    withheld: Option<(usize, EffectiveUnavailableReason)>,
    diagnostics: &mut Vec<Diagnostic>,
    at: impl FnOnce() -> Dependent<'a>,
) -> Effect {
    match agreement.verdict(withheld) {
        Verdict::Agreed(value) => Effect::Measured(value.clone()),
        Verdict::Unavailable(reason) => {
            Effect::Measured(EffectiveMeasurement::Unavailable { reason })
        }
        Verdict::NotApplicable => Effect::Measured(EffectiveMeasurement::Unavailable {
            reason: EffectiveUnavailableReason::NotApplicable,
        }),
        Verdict::Dependent(values) => {
            diagnostics.push(dependent(at(), values, effective_text));
            Effect::Dependent
        }
    }
}

/// ADR-065: the accesses of a function in a profile where its E is available.
fn accesses_of(profile_id: &str, effect: &Effect) -> Vec<AccessRecord> {
    let Effect::Measured(EffectiveMeasurement::Available { accesses, .. }) = effect else {
        return Vec::new();
    };
    accesses
        .iter()
        .map(|access| AccessRecord {
            build_profile_id: profile_id.to_owned(),
            position: access.position,
            kind: match access.kind {
                EngineAccessKind::Read => AccessKind::Read,
                EngineAccessKind::Write => AccessKind::Write,
                EngineAccessKind::ReadWrite => AccessKind::ReadWrite,
            },
            volatile: access.volatile,
            register: access.register,
            register_rule: access.register_rule.map(|rule| match rule {
                EngineRegisterRule::Address => RegisterRule::Address,
                EngineRegisterRule::Type => RegisterRule::Type,
                EngineRegisterRule::Variable => RegisterRule::Variable,
            }),
            register_pattern: access.register_pattern.clone(),
            macro_name: access.macro_name.clone(),
            count: access.count,
        })
        .collect()
}

/// ADR-068: how the units of a profile that read a header judge a function
/// (ADR-024), with the warning that names them where they disagree.
fn agreed_interrupt<'a, 'b>(
    agreement: &'a Agreement<Interrupt>,
    diagnostics: &mut Vec<Diagnostic>,
    at: impl FnOnce() -> Dependent<'b>,
) -> isr::Judgement<'a> {
    match agreement.verdict(None) {
        Verdict::Agreed(interrupt) => isr::Judgement::Judged(interrupt),
        Verdict::NotApplicable => isr::Judgement::None,
        Verdict::Unavailable(reason) => isr::Judgement::Dependent(unavailable(reason).1),
        Verdict::Dependent(values) => {
            diagnostics.push(dependent(at(), values, |interrupt| {
                format!(
                    "interrupt attributes [{}], ignored attribute {}",
                    interrupt.attributes.join(", "),
                    interrupt.ignored_attribute
                )
            }));
            isr::Judgement::Dependent(UnavailableReason::TranslationUnitDependent)
        }
    }
}

/// ADR-068: how the file's own unit judges a function by its definitions of it.
fn unit_interrupt(definitions: &[ClangDefinition]) -> isr::Judgement<'_> {
    match headers::one_value(definitions, |one| &one.interrupt) {
        Ok(Some(interrupt)) => isr::Judgement::Judged(interrupt),
        Ok(None) => isr::Judgement::None,
        Err(reason) => isr::Judgement::Dependent(unavailable(reason).1),
    }
}

/// The distinct names of a unit's definitions of one function.
fn definition_names(definitions: &[ClangDefinition]) -> impl Iterator<Item = &str> {
    definitions.iter().enumerate().filter_map(|(at, one)| {
        definitions[..at]
            .iter()
            .all(|earlier| earlier.name != one.name)
            .then_some(one.name.as_str())
    })
}

/// ADR-071: a registration as the engine takes it, sorted and distinct.
fn patterns(set: &BTreeSet<NamePattern>) -> Vec<String> {
    set.iter()
        .map(|pattern| pattern.as_str().to_owned())
        .collect()
}

/// The Clang names a function has in `profile_id` among `names`.
fn names_in<'a>(names: &[(&str, &'a str)], profile_id: &str) -> Vec<&'a str> {
    names
        .iter()
        .filter(|(profile, _)| *profile == profile_id)
        .map(|(_, name)| *name)
        .collect()
}

fn effective_text(value: &EffectiveMeasurement) -> String {
    match value {
        EffectiveMeasurement::Available {
            total,
            source,
            macro_body,
            builtin_or_generated,
            unresolved,
            conditional_active,
            macro_trace_coverage,
            statements,
            cognitive_complexity,
            nesting,
            mutations,
            dereferences,
            global_accesses,
            continuation_count,
            local_variable_count,
            exit_point_count,
            bitwise_expression_count,
            volatile_access_count,
            register_access_count,
            accesses,
        } => {
            let accesses: Vec<String> = accesses
                .iter()
                .map(|access| {
                    format!(
                        "{}:{} {:?}{}{}{} x{}",
                        access.position[0],
                        access.position[1],
                        access.kind,
                        if access.volatile { " volatile" } else { "" },
                        if access.register { " register" } else { "" },
                        access
                            .macro_name
                            .as_ref()
                            .map_or_else(String::new, |name| format!(" {name}")),
                        access.count
                    )
                })
                .collect();
            let coverage = macro_trace_coverage.as_ref().map_or_else(
                || "null".to_owned(),
                |ratio| format!("{}/{}", ratio.numerator, ratio.denominator),
            );
            format!(
                "E_COMPLEXITY {total} (source {source}, macro_body {macro_body}, \
                 builtin_or_generated {builtin_or_generated}, unresolved {unresolved}), \
                 E_CONDITIONAL_ACTIVE_COUNT {conditional_active}, \
                 MACRO_TRACE_COVERAGE {coverage}, STATEMENT_COUNT {statements}, \
                 COGNITIVE_COMPLEXITY {cognitive_complexity}, \
                 NESTING_DEPTH {nesting}, STATE_MUTATION_COUNT {mutations}, \
                 POINTER_DEREFERENCE_COUNT {dereferences}, \
                 GLOBAL_ACCESS_COUNT {global_accesses}, \
                 CONTINUATION_COUNT {continuation_count}, \
                 LOCAL_VARIABLE_COUNT {local_variable_count}, \
                 EXIT_POINT_COUNT {exit_point_count}, \
                 BITWISE_EXPRESSION_COUNT {bitwise_expression_count}, \
                 VOLATILE_ACCESS_COUNT {volatile_access_count}, \
                 REGISTER_ACCESS_COUNT {register_access_count}, \
                 accesses [{}]",
                accesses.join(", ")
            )
        }
        EffectiveMeasurement::Unavailable { reason } => format!("unavailable ({reason:?})"),
    }
}

/// The warning for a value that the units of one profile give differently,
/// naming the units of each value.
pub(crate) fn dependent<T>(
    at: Dependent,
    values: &[(T, Vec<u32>)],
    text: fn(&T) -> String,
) -> Diagnostic {
    let values: Vec<String> = values
        .iter()
        .map(|(value, given)| {
            let named: Vec<&str> = given.iter().map(|&unit| at.units[unit].as_str()).collect();
            format!("{} in {}", text(value), named.join(", "))
        })
        .collect();
    Diagnostic {
        severity: DiagnosticSeverity::Warning,
        code: code_tag(&FunctionCode::TranslationUnitDependent),
        message: format!(
            "the translation units of build profile {} give different values: {}",
            at.profile_id,
            values.join("; ")
        ),
        path: at.path.to_owned(),
        build_profile_id: Some(at.profile_id.to_owned()),
        source_range: at.source_range,
        location: None,
    }
}

/// ADR-058: the unit of a profile that is the function's own file, when it
/// compiled the function.
fn unit_compiled(
    profile_id: &str,
    relative: &str,
    effective: &EffectiveMeasurement,
) -> Option<FunctionTranslationUnits> {
    (!headers::skipped(effective)).then(|| FunctionTranslationUnits {
        build_profile_id: profile_id.to_owned(),
        translation_units: vec![relative.to_owned()],
        translation_unit_values: None,
    })
}

/// ADR-058: the units of a profile that compiled a header's function (input
/// ordinals in `compiled`), by path; where the units give it different values
/// (`translation_unit_dependent`, decided as [`agreed`] decides it), each
/// unit's own values.
fn header_compiled(
    profile_id: &str,
    compiled: &[u32],
    agreement: &Agreement<EffectiveMeasurement>,
    withheld: Option<(usize, EffectiveUnavailableReason)>,
    units: &UnitPaths,
    values_of: impl Fn(Effect) -> Result<Vec<MetricValue>, AnalyzeError>,
) -> Result<Option<FunctionTranslationUnits>, AnalyzeError> {
    if compiled.is_empty() {
        return Ok(None);
    }
    let mut paths: Vec<(&str, u32)> = compiled
        .iter()
        .map(|&unit| (units[unit].as_str(), unit))
        .collect();
    paths.sort_unstable();
    let translation_unit_values = match agreement.verdict(withheld) {
        Verdict::Dependent(values) => Some(
            paths
                .iter()
                .map(|&(path, unit)| {
                    let (value, _) = values
                        .iter()
                        .find(|(_, given)| given.contains(&unit))
                        .ok_or_else(|| {
                            AnalyzeError::Analysis(format!(
                                "{path} compiled a function but gave it no value"
                            ))
                        })?;
                    Ok(TranslationUnitValues {
                        translation_unit: path.to_owned(),
                        values: values_of(Effect::Measured(value.clone()))?,
                    })
                })
                .collect::<Result<Vec<_>, AnalyzeError>>()?,
        ),
        _ => None,
    };
    Ok(Some(FunctionTranslationUnits {
        build_profile_id: profile_id.to_owned(),
        translation_units: paths.iter().map(|(path, _)| (*path).to_owned()).collect(),
        translation_unit_values,
    }))
}

/// The twelve E values of one entity in one profile, and D when `s` is given
/// (functions of the source). D needs both S and E (ADR-016): otherwise it is
/// unavailable for the same reason as the operand that is.
fn effective_values(
    entity_id: &str,
    profile_id: &str,
    effective: Effect,
    s: Option<&Measurement>,
) -> Result<Vec<MetricValue>, AnalyzeError> {
    let (counted, e_unavailable) = match &effective {
        Effect::Missing => (
            None,
            Some((
                Availability::NotAvailable,
                UnavailableReason::MissingBuildProfile,
            )),
        ),
        Effect::Dependent => (
            None,
            Some((
                Availability::Unknown,
                UnavailableReason::TranslationUnitDependent,
            )),
        ),
        Effect::Measured(EffectiveMeasurement::Available {
            total,
            source,
            macro_body,
            builtin_or_generated,
            unresolved,
            conditional_active,
            macro_trace_coverage,
            statements,
            cognitive_complexity,
            nesting,
            mutations,
            dereferences,
            global_accesses,
            continuation_count,
            local_variable_count,
            exit_point_count,
            bitwise_expression_count,
            volatile_access_count,
            register_access_count,
            accesses: _,
        }) => (
            Some((
                [
                    *total,
                    *source,
                    *macro_body,
                    *builtin_or_generated,
                    *unresolved,
                    *conditional_active,
                    *statements,
                    *cognitive_complexity,
                    *nesting,
                    *mutations,
                    *dereferences,
                    *global_accesses,
                    *continuation_count,
                    *local_variable_count,
                    *exit_point_count,
                    *bitwise_expression_count,
                    *volatile_access_count,
                    *register_access_count,
                ],
                *macro_trace_coverage,
            )),
            None,
        ),
        Effect::Measured(EffectiveMeasurement::Unavailable { reason }) => {
            (None, Some(unavailable(*reason)))
        }
    };
    let ids = [
        "E_COMPLEXITY",
        "E_SOURCE",
        "E_MACRO_BODY",
        "E_BUILTIN_OR_GENERATED",
        "E_UNRESOLVED",
        "E_CONDITIONAL_ACTIVE_COUNT",
        // ADR-030: the statements of the function's expanded AST.
        "STATEMENT_COUNT",
        // ADR-039: the cognitive complexity of the function's expanded AST.
        "COGNITIVE_COMPLEXITY",
        // ADR-041: the nesting of the function's expanded AST.
        "NESTING_DEPTH",
        // ADR-044: the assignments, `++`/`--`, dereferences and references to
        // variables of file scope in the function's expanded AST.
        "STATE_MUTATION_COUNT",
        "POINTER_DEREFERENCE_COUNT",
        "GLOBAL_ACCESS_COUNT",
        // ADR-043: the return, break, continue and goto statements.
        "CONTINUATION_COUNT",
        // ADR-049: the block-scope variables defined in the function body.
        "LOCAL_VARIABLE_COUNT",
        // ADR-061: the returns, the calls that do not return and the fall off
        // the end of the body.
        "EXIT_POINT_COUNT",
        // ADR-064: the bitwise operators of the function's expanded AST.
        "BITWISE_EXPRESSION_COUNT",
        // ADR-065: the accesses whose target is volatile, or at a fixed
        // address.
        "VOLATILE_ACCESS_COUNT",
        "REGISTER_ACCESS_COUNT",
    ];
    let counts = counted.map(|(counts, _)| counts);
    let outcome = |i: usize| match (counts, e_unavailable) {
        (Some(counts), _) => Outcome::Value(counts[i]),
        (None, Some((availability, reason))) => Outcome::Unavailable(availability, reason),
        (None, None) => unreachable!("E is either counted or unavailable"),
    };
    let mut values = Vec::with_capacity(ids.len() + 1);
    for (i, id) in ids.iter().enumerate() {
        values.push(build_metric(
            id,
            Scope::E,
            EntityKind::Function,
            entity_id,
            Some(profile_id),
            reading_of(outcome(i)),
        )?);
    }
    if let Some(s) = s {
        let d = match (counts, s, e_unavailable) {
            (Some(counts), Measurement::Available { value }, _) => {
                Outcome::Value(counts[0] - value)
            }
            (Some(_), Measurement::Unknown { reason }, _) => {
                Outcome::Unavailable(Availability::Unknown, *reason)
            }
            (None, _, Some((availability, reason))) => Outcome::Unavailable(availability, reason),
            (None, _, None) => unreachable!("E is either counted or unavailable"),
        };
        values.push(build_metric(
            "D_COMPLEXITY",
            Scope::D,
            EntityKind::Function,
            entity_id,
            Some(profile_id),
            reading_of(d),
        )?);
    }
    // ADR-053: the shares of the macro-body and conditional-arm points in the
    // function's E, kept as counts. Where E is unavailable, so are they, for
    // the same reason.
    for (id, numerator) in [("D_MACRO_SHARE", 2), ("D_CONDITION_SHARE", 5)] {
        let reading = match (counts, e_unavailable) {
            (Some(counts), _) => source_metrics::ratio(counts[numerator], counts[0]),
            (None, Some((availability, reason))) => Reading::unavailable(availability, reason),
            (None, None) => unreachable!("E is either counted or unavailable"),
        };
        values.push(build_metric(
            id,
            Scope::D,
            EntityKind::Function,
            entity_id,
            Some(profile_id),
            reading,
        )?);
    }
    // ADR-002 追跡率: a ratio of the profile's points; null when it has no
    // denominator. Where E is unavailable, so is the coverage, for the same reason.
    let coverage = match (counted, e_unavailable) {
        (Some((_, Some(ratio))), _) => {
            let value =
                serde_json::Number::from_f64(ratio.numerator as f64 / ratio.denominator as f64)
                    .expect(RECEIVED);
            Reading {
                numerator: Some(ratio.numerator),
                denominator: Some(ratio.denominator),
                ..Reading::available(value)
            }
        }
        (Some((_, None)), _) => Reading::empty(),
        (None, Some((availability, reason))) => Reading::unavailable(availability, reason),
        (None, None) => unreachable!("E is either counted or unavailable"),
    };
    values.push(build_metric(
        "MACRO_TRACE_COVERAGE",
        Scope::E,
        EntityKind::Function,
        entity_id,
        Some(profile_id),
        coverage,
    )?);
    Ok(values)
}

/// The cross-profile statistics of one function (`--profile-stats`, FR-030),
/// appended to its per-profile values.
fn push_profile_statistics(values: &mut Vec<MetricValue>, id: &str) -> Result<(), AnalyzeError> {
    for (metric_id, scope, reading) in profile_stats::statistics(values) {
        values.push(build_metric(
            metric_id,
            scope,
            EntityKind::Function,
            id,
            None,
            reading,
        )?);
    }
    Ok(())
}

/// One `effective_only` record: identified across the profiles by where its
/// body braces are written, or of one profile only (ADR-022, ADR-024).
enum EffectiveOnlyRecord<'a> {
    Written {
        name: &'a str,
        source_range: SourceRange,
        braces: WrittenBraces,
    },
    /// Of one unit of a profile: the file is the unit's main file.
    Unit {
        profile_id: &'a str,
        index: usize,
        function: &'a EffectiveOnlyFunction,
    },
    /// Of the units of a profile that read a header.
    Generated {
        profile_id: &'a str,
        record: &'a headers::OnlyUse,
        withheld: Option<(usize, EffectiveUnavailableReason)>,
    },
}

/// An `effective_only` function, its key and its Clang names by profile (profile
/// id, name).
type EffectiveOnlyEntry = (FunctionSnapshot, FunctionKey, Vec<(String, String)>);

/// E functions with no source function, in profile order. A definition whose
/// body braces are written in the file is one record across the profiles
/// (ADR-022); in a profile where the file was analyzed without it, it is not
/// compiled (`not_applicable`); where an error withheld the file's E, it has
/// that reason; where no unit is or reads the file, `missing_build_profile`.
/// In a header, the units of a profile decide its value together (ADR-024).
/// Its name is the one of the first profile it appears in, with a warning when
/// the profiles name it differently. A definition whose braces come from a
/// macro expansion is a record of its profile only (ADR-016).
fn effective_only_functions(
    relative: &str,
    runs: &[ProfileRun],
    units: &UnitPaths,
    options: FunctionOptions,
    diagnostics: &mut Vec<Diagnostic>,
    dependent_diagnostics: &mut Vec<Diagnostic>,
    linkages: &mut Vec<Vec<Linkage>>,
) -> Result<Vec<EffectiveOnlyEntry>, AnalyzeError> {
    let mut records = Vec::new();
    let mut seen = BTreeSet::new();
    let mut written = |name, source_range, braces| {
        seen.insert(braces).then_some(EffectiveOnlyRecord::Written {
            name,
            source_range,
            braces,
        })
    };
    for run in runs {
        match &run.built {
            Built::Missing => {}
            Built::Unit { profile, .. } => {
                for (index, function) in profile.effective_only.iter().enumerate() {
                    match function.braces {
                        Some(braces) => records.extend(written(
                            function.definitions[0].name.as_str(),
                            function.source_range,
                            braces,
                        )),
                        None => records.push(EffectiveOnlyRecord::Unit {
                            profile_id: run.id,
                            index,
                            function,
                        }),
                    }
                }
            }
            Built::Header(header) => {
                for record in &header.effective_only {
                    match &record.key {
                        OnlyKey::Written(braces) => records.extend(written(
                            record.name.as_str(),
                            record.source_range,
                            *braces,
                        )),
                        OnlyKey::Generated { .. } => records.push(EffectiveOnlyRecord::Generated {
                            profile_id: run.id,
                            record,
                            withheld: header.withheld,
                        }),
                    }
                }
            }
        }
    }
    records
        .into_iter()
        .map(|record| match record {
            EffectiveOnlyRecord::Unit {
                profile_id,
                index,
                function,
            } => {
                // Braces from a macro expansion: one definition (ADR-083).
                let name = &function.definitions[0].name;
                let id = json_id(&(
                    "effective_only",
                    profile_id,
                    relative,
                    function.source_range.start,
                    name,
                    index,
                ))?;
                linkages.push(
                    runs.iter()
                        .map(|run| {
                            if run.id == profile_id {
                                unit_linkage(&function.definitions)
                            } else {
                                Linkage::None
                            }
                        })
                        .collect(),
                );
                let effect = Effect::Measured(function.effective.clone());
                let accesses = accesses_of(profile_id, &effect);
                let mut values = effective_values(&id, profile_id, effect, None)?;
                let mut isr_evidence = Vec::new();
                isr::push_complexity(
                    &mut values,
                    &mut isr_evidence,
                    &id,
                    profile_id,
                    unit_interrupt(&function.definitions),
                    &[name.as_str()],
                    options.isr_names,
                )?;
                Ok((
                    FunctionSnapshot {
                        calls: Vec::new(),
                        translation_units: unit_compiled(profile_id, relative, &function.effective)
                            .into_iter()
                            .collect(),
                        accesses,
                        isr_evidence,
                        values,
                        id,
                        name: Some(name.clone()),
                        arm_names: None,
                        effective_name: None,
                        origin: FunctionOrigin::EffectiveOnly,
                        source_range: function.source_range,
                        written_sha256: None,
                        compiled: CompiledUse::of_unit(&function.effective, &function.compiled)
                            .entry(profile_id, None)
                            .into_iter()
                            .collect(),
                    },
                    FunctionKey::Unit(u32::try_from(index).expect("fewer than 2^32 functions")),
                    vec![(profile_id.to_owned(), name.clone())],
                ))
            }
            EffectiveOnlyRecord::Generated {
                profile_id,
                record,
                withheld,
            } => {
                let id = json_id(&(
                    "effective_only",
                    profile_id,
                    relative,
                    record.source_range.start,
                    &record.name,
                ))?;
                let at = || Dependent {
                    path: relative,
                    units,
                    profile_id,
                    source_range: Some(record.source_range),
                };
                let effect = agreed(&record.effective, withheld, dependent_diagnostics, at);
                let linkage = agreed_linkage(&record.internal, dependent_diagnostics, at);
                let judgement = agreed_interrupt(&record.interrupt, dependent_diagnostics, at);
                let translation_units = header_compiled(
                    profile_id,
                    &record.compiled,
                    &record.effective,
                    withheld,
                    units,
                    |value| effective_values(&id, profile_id, value, None),
                )?
                .into_iter()
                .collect();
                linkages.push(
                    runs.iter()
                        .map(|run| {
                            if run.id == profile_id {
                                linkage
                            } else {
                                Linkage::None
                            }
                        })
                        .collect(),
                );
                let accesses = accesses_of(profile_id, &effect);
                let mut values = effective_values(&id, profile_id, effect, None)?;
                let mut isr_evidence = Vec::new();
                isr::push_complexity(
                    &mut values,
                    &mut isr_evidence,
                    &id,
                    profile_id,
                    judgement,
                    &record.names.iter().map(String::as_str).collect::<Vec<_>>(),
                    options.isr_names,
                )?;
                Ok((
                    FunctionSnapshot {
                        calls: Vec::new(),
                        translation_units,
                        accesses,
                        isr_evidence,
                        values,
                        id,
                        name: Some(record.name.clone()),
                        arm_names: None,
                        effective_name: None,
                        origin: FunctionOrigin::EffectiveOnly,
                        source_range: record.source_range,
                        written_sha256: None,
                        compiled: record
                            .fingerprints
                            .entry(profile_id, withheld)
                            .into_iter()
                            .collect(),
                    },
                    match &record.key {
                        OnlyKey::Written(braces) => FunctionKey::Written(*braces),
                        OnlyKey::Generated { start, name } => FunctionKey::Generated {
                            start: *start,
                            name: name.clone(),
                        },
                    },
                    record
                        .names
                        .iter()
                        .map(|name| (profile_id.to_owned(), name.clone()))
                        .collect(),
                ))
            }
            EffectiveOnlyRecord::Written {
                name,
                source_range,
                braces,
            } => {
                let id = json_id(&("effective_only", relative, [braces.open, braces.close]))?;
                let mut values = Vec::new();
                let mut names = Vec::new();
                let mut function_linkage = Vec::with_capacity(runs.len());
                let mut translation_units = Vec::new();
                let mut accesses = Vec::new();
                let mut isr_evidence = Vec::new();
                let mut compiled = Vec::new();
                for run in runs {
                    let mut judgement = isr::Judgement::None;
                    let effect = match &run.built {
                        Built::Missing => {
                            function_linkage.push(Linkage::None);
                            Effect::Missing
                        }
                        Built::Unit { profile, .. } => Effect::Measured(
                            match profile
                                .effective_only
                                .iter()
                                .find(|f| f.braces == Some(braces))
                            {
                                Some(function) => {
                                    judgement = unit_interrupt(&function.definitions);
                                    names.extend(
                                        definition_names(&function.definitions)
                                            .map(|name| (run.id, name)),
                                    );
                                    function_linkage.push(unit_linkage(&function.definitions));
                                    translation_units.extend(unit_compiled(
                                        run.id,
                                        relative,
                                        &function.effective,
                                    ));
                                    compiled.extend(
                                        CompiledUse::of_unit(
                                            &function.effective,
                                            &function.compiled,
                                        )
                                        .entry(run.id, None),
                                    );
                                    function.effective.clone()
                                }
                                None => {
                                    function_linkage.push(Linkage::None);
                                    let effective = EffectiveMeasurement::Unavailable {
                                        reason: withheld(profile)
                                            .unwrap_or(EffectiveUnavailableReason::NotApplicable),
                                    };
                                    compiled.extend(
                                        CompiledUse::of_unit(&effective, &[]).entry(run.id, None),
                                    );
                                    effective
                                }
                            },
                        ),
                        Built::Header(header) => match header
                            .effective_only
                            .iter()
                            .find(|record| record.key == OnlyKey::Written(braces))
                        {
                            Some(record) => {
                                compiled.extend(record.fingerprints.entry(run.id, header.withheld));
                                names.extend(
                                    record.names.iter().map(|name| (run.id, name.as_str())),
                                );
                                let at = || Dependent {
                                    path: relative,
                                    units,
                                    profile_id: run.id,
                                    source_range: Some(record.source_range),
                                };
                                function_linkage.push(agreed_linkage(
                                    &record.internal,
                                    dependent_diagnostics,
                                    at,
                                ));
                                judgement =
                                    agreed_interrupt(&record.interrupt, dependent_diagnostics, at);
                                translation_units.extend(header_compiled(
                                    run.id,
                                    &record.compiled,
                                    &record.effective,
                                    header.withheld,
                                    units,
                                    |value| effective_values(&id, run.id, value, None),
                                )?);
                                agreed(
                                    &record.effective,
                                    header.withheld,
                                    dependent_diagnostics,
                                    at,
                                )
                            }
                            None => {
                                function_linkage.push(Linkage::None);
                                compiled
                                    .extend(CompiledUse::default().entry(run.id, header.withheld));
                                Effect::Measured(EffectiveMeasurement::Unavailable {
                                    reason: header.withheld.map_or(
                                        EffectiveUnavailableReason::NotApplicable,
                                        |(_, r)| r,
                                    ),
                                })
                            }
                        },
                    };
                    accesses.extend(accesses_of(run.id, &effect));
                    values.extend(effective_values(&id, run.id, effect, None)?);
                    isr::push_complexity(
                        &mut values,
                        &mut isr_evidence,
                        &id,
                        run.id,
                        judgement,
                        &names_in(&names, run.id),
                        options.isr_names,
                    )?;
                }
                accesses.sort();
                isr_evidence.sort();
                linkages.push(function_linkage);
                if options.profile_stats {
                    push_profile_statistics(&mut values, &id)?;
                }
                if effective_name(&names).is_err() {
                    diagnostics.push(inconsistent_names(relative, source_range, &names));
                }
                Ok((
                    FunctionSnapshot {
                        calls: Vec::new(),
                        translation_units,
                        accesses,
                        isr_evidence,
                        values,
                        id,
                        name: Some(name.to_owned()),
                        arm_names: None,
                        effective_name: None,
                        origin: FunctionOrigin::EffectiveOnly,
                        // As written in the first profile it appears in.
                        source_range,
                        written_sha256: None,
                        compiled,
                    },
                    FunctionKey::Written(braces),
                    names
                        .iter()
                        .map(|(profile, name)| ((*profile).to_owned(), (*name).to_owned()))
                        .collect(),
                ))
            }
        })
        .collect()
}

/// ADR-026: a definition with its S values (ADR-032 adds
/// `M_MULTIPLE_EVALUATION_COUNT`); the per-profile values follow once every
/// unit has been analyzed.
fn macro_snapshot(relative: &str, definition: EngineMacro) -> Result<MacroSnapshot, AnalyzeError> {
    let id = json_id(&(relative, definition.name_position))?;
    let (kind, parameters, multiple) = match (
        definition.function_like,
        definition.parameter_count,
        definition.multiple_evaluation,
    ) {
        (true, Some(parameters), Some(multiple)) => {
            (MacroKind::FunctionLike, parameters.into(), multiple.into())
        }
        (false, None, None) => {
            let not_applicable = || {
                Reading::unavailable(
                    Availability::NotApplicable,
                    UnavailableReason::NotApplicable,
                )
            };
            (MacroKind::ObjectLike, not_applicable(), not_applicable())
        }
        _ => unreachable!("{RECEIVED}"),
    };
    let values = [
        ("M_PARAMETER_COUNT", parameters),
        ("M_MULTIPLE_EVALUATION_COUNT", multiple),
    ]
    .into_iter()
    .map(|(metric, reading)| build_metric(metric, Scope::M, EntityKind::Macro, &id, None, reading))
    .collect::<Result<_, _>>()?;
    Ok(MacroSnapshot {
        id,
        name: definition.name,
        kind,
        source_range: definition.source_range,
        values,
    })
}

/// ADR-054, ADR-059: a definition with its S values, and its E values and
/// (ADR-080) its layout in each profile (`profiles` and `runs` by profile; `index` the definition's).
fn record_snapshot(
    relative: &str,
    record: EngineRecord,
    profiles: &[&str],
    runs: &[RecordRun],
    index: usize,
) -> Result<RecordSnapshot, AnalyzeError> {
    let id = json_id(&(relative, record.position))?;
    let mut values = [
        ("TYPE_MEMBER_COUNT", record.member_count),
        (
            "TYPE_POINTER_INDIRECTION_MAX",
            record.pointer_indirection_max,
        ),
        ("TYPE_ARRAY_DIMENSION_MAX", record.array_dimension_max),
    ]
    .into_iter()
    .map(|(metric, measurement)| {
        build_metric(
            metric,
            Scope::S,
            EntityKind::Record,
            &id,
            None,
            measurement.into(),
        )
    })
    .collect::<Result<Vec<_>, _>>()?;
    for (profile, run) in profiles.iter().zip(runs) {
        for (metric, reading) in run.shape_readings(index) {
            values.push(build_metric(
                metric,
                Scope::E,
                EntityKind::Record,
                &id,
                Some(profile),
                reading,
            )?);
        }
    }
    Ok(RecordSnapshot {
        id,
        name: record.name,
        aliases: record.aliases,
        kind: match record.kind {
            EngineRecordKind::Struct => RecordKind::Struct,
            EngineRecordKind::Union => RecordKind::Union,
        },
        source_range: record.source_range,
        values,
        clang_record_layout: profiles
            .iter()
            .zip(runs)
            .map(|(profile, run)| run.layout(profile, index))
            .collect(),
    })
}

/// ADR-059: what one profile gives one struct/union definition.
enum RecordReading {
    Shape {
        shape: RecordShape,
        /// ADR-080; `None`: the units that read the header lay it out
        /// differently.
        layout: Option<Layout>,
    },
    /// No unit that read the file defined it: its arm is skipped.
    NotApplicable,
    /// The units that read the header give different shapes.
    Dependent,
}

/// ADR-080, ADR-107: what [`ClangRecordLayout`] has where it is available.
struct Layout {
    size_bytes: i64,
    alignment_bytes: i64,
    byte_order: ByteOrder,
    members: Vec<LayoutMember>,
    typedef_names: Vec<String>,
}

/// The units that read the file give a definition differently (ADR-024).
pub(crate) const UNITS_DIFFER: (Availability, UnavailableReason) = (
    Availability::Unknown,
    UnavailableReason::TranslationUnitDependent,
);

/// ADR-059: the E of the struct/union definitions of one file in one profile.
struct RecordRun {
    /// Why the profile has no E for any definition (and the count): no unit
    /// of it is or reads the file, or an error withheld E.
    whole: Option<(Availability, UnavailableReason)>,
    /// By definition, in the file's order.
    readings: Vec<RecordReading>,
}

impl RecordRun {
    /// The shape of definition `index` and its layout where the units agree on
    /// it, or why the profile has no shape.
    fn read(
        &self,
        index: usize,
    ) -> Result<(&RecordShape, Option<&Layout>), (Availability, UnavailableReason)> {
        if let Some(whole) = self.whole {
            return Err(whole);
        }
        match &self.readings[index] {
            RecordReading::Shape { shape, layout } => Ok((shape, layout.as_ref())),
            RecordReading::NotApplicable => Err((
                Availability::NotApplicable,
                UnavailableReason::NotApplicable,
            )),
            RecordReading::Dependent => Err(UNITS_DIFFER),
        }
    }

    /// ADR-080: the layout of definition `index` in the profile `profile`,
    /// available as its `TYPE_MEMBER_COUNT` is where the units agree on it.
    fn layout(&self, profile: &str, index: usize) -> ClangRecordLayout {
        let (known, unavailable) = match self.read(index) {
            Ok((_, Some(layout))) => (Some(layout), None),
            Ok((_, None)) => (None, Some(UNITS_DIFFER)),
            Err(unavailable) => (None, Some(unavailable)),
        };
        ClangRecordLayout {
            build_profile_id: profile.to_owned(),
            availability: unavailable.map_or(Availability::Available, |(kind, _)| kind),
            unavailable_reason: unavailable.map(|(_, reason)| reason),
            size_bytes: known.map(|layout| layout.size_bytes),
            alignment_bytes: known.map(|layout| layout.alignment_bytes),
            byte_order: known.map(|layout| layout.byte_order),
            members: known.map(|layout| layout.members.clone()),
            typedef_names: known.map(|layout| layout.typedef_names.clone()),
        }
    }

    /// The E values of definition `index`, by metric.
    fn shape_readings(&self, index: usize) -> [(&'static str, Reading); 5] {
        let read = self.read(index);
        let reading = |of: fn(&RecordShape) -> i64| match read {
            Ok((shape, _)) => reading_of(Outcome::Value(of(shape))),
            Err((availability, reason)) => Reading::unavailable(availability, reason),
        };
        [
            ("TYPE_MEMBER_COUNT", reading(|shape| shape.members)),
            (
                "TYPE_POINTER_INDIRECTION_MAX",
                reading(|shape| shape.pointers),
            ),
            (
                "TYPE_ARRAY_DIMENSION_MAX",
                reading(|shape| shape.dimensions),
            ),
            ("TYPE_NESTING_DEPTH", reading(|shape| shape.nesting)),
            ("BIT_FIELD_COUNT", reading(|shape| shape.bit_fields)),
        ]
    }

    /// `RECORD_TYPE_COUNT` in E, available as `FUNCTION_COUNT` is: the
    /// definitions the profile read, unknown where the units that read a header
    /// give a definition different shapes.
    fn count(&self) -> Reading {
        if let Some((availability, reason)) = self.whole {
            return Reading::unavailable(availability, reason);
        }
        if self
            .readings
            .iter()
            .any(|reading| matches!(reading, RecordReading::Dependent))
        {
            return Reading::unknown(UnavailableReason::TranslationUnitDependent);
        }
        let read = self
            .readings
            .iter()
            .filter(|reading| matches!(reading, RecordReading::Shape { .. }))
            .count();
        reading_of(Outcome::Value(read as i64))
    }
}

/// The shapes and the layouts of the definitions of the file, as the units of
/// one profile give them (ADR-059, ADR-080).
fn record_run(
    run: &ProfileRun,
    relative: &str,
    units: &UnitPaths,
    targets: &TargetPaths,
    records: &[EngineRecord],
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<RecordRun, AnalyzeError> {
    let whole = |availability, reason| RecordRun {
        whole: Some((availability, reason)),
        readings: Vec::new(),
    };
    // The unit's own file is read by that unit alone.
    let own_units = UnitPaths::own(relative);
    let own;
    let (agreements, units): (&BTreeMap<[u32; 2], RecordUse>, &UnitPaths) = match &run.built {
        Built::Missing => {
            return Ok(whole(
                Availability::NotAvailable,
                UnavailableReason::MissingBuildProfile,
            ));
        }
        Built::Unit { profile, .. } => {
            if let Some(reason) = withheld(profile) {
                let (availability, reason) = unavailable(reason);
                return Ok(whole(availability, reason));
            }
            let found = profile.records.as_ref().expect(RECEIVED);
            let mut agreements: BTreeMap<[u32; 2], RecordUse> = BTreeMap::new();
            for record in found {
                agreements.entry(record.position).or_default().value(
                    0,
                    record.into(),
                    &record.layout,
                );
            }
            own = agreements;
            (&own, &own_units)
        }
        Built::Header(header) => {
            if let Some((_, reason)) = header.withheld {
                let (availability, reason) = unavailable(reason);
                return Ok(whole(availability, reason));
            }
            (&header.records, units)
        }
    };
    let none = RecordUse::default();
    let mut readings = Vec::with_capacity(records.len());
    for record in records {
        let agreement = agreements.get(&record.position).unwrap_or(&none);
        let at = || Dependent {
            path: relative,
            units,
            profile_id: run.id,
            source_range: Some(record.source_range),
        };
        let shape = match agreement.shape.verdict(None) {
            Verdict::Agreed(shape) => *shape,
            Verdict::Unavailable(_) => return Err(no_shape(relative)),
            Verdict::NotApplicable => {
                readings.push(RecordReading::NotApplicable);
                continue;
            }
            Verdict::Dependent(values) => {
                diagnostics.push(dependent(at(), values, record_text));
                readings.push(RecordReading::Dependent);
                continue;
            }
        };
        let layout = match agreement.layout.verdict(None) {
            Verdict::Agreed(layout) => Some(Layout {
                size_bytes: layout.size_bytes,
                alignment_bytes: layout.alignment_bytes,
                byte_order: layout.byte_order,
                members: targets.members(layout)?,
                typedef_names: layout.typedef_names.clone(),
            }),
            // The units that gave the shape gave the layout.
            Verdict::Unavailable(_) | Verdict::NotApplicable => return Err(no_shape(relative)),
            Verdict::Dependent(values) => {
                diagnostics.push(dependent(at(), &targets.differing(values), String::clone));
                None
            }
        };
        readings.push(RecordReading::Shape { shape, layout });
    }
    Ok(RecordRun {
        whole: None,
        readings,
    })
}

fn no_shape(relative: &str) -> AnalyzeError {
    AnalyzeError::Analysis(format!(
        "{relative}: a definition has no shape in a complete analysis"
    ))
}

fn record_text(shape: &RecordShape) -> String {
    format!(
        "TYPE_MEMBER_COUNT {}, TYPE_POINTER_INDIRECTION_MAX {}, TYPE_ARRAY_DIMENSION_MAX {}, \
         TYPE_NESTING_DEPTH {}, BIT_FIELD_COUNT {}",
        shape.members, shape.pointers, shape.dimensions, shape.nesting, shape.bit_fields
    )
}

pub(crate) fn json_id(value: &impl Serialize) -> Result<String, AnalyzeError> {
    serde_json::to_string(value).map_err(|err| AnalyzeError::Analysis(err.to_string()))
}

/// ADR-022: the one Clang name of a function in the profiles that compile it
/// (`None` when no E function corresponds in any), or `Err` when the profiles
/// name it differently or one gives it several names (ADR-083).
fn effective_name<'a>(names: &[(&str, &'a str)]) -> Result<Option<&'a str>, ()> {
    match names {
        [] => Ok(None),
        [(_, first), rest @ ..] if rest.iter().all(|(_, name)| name == first) => Ok(Some(first)),
        _ => Err(()),
    }
}

/// The warning for a function whose Clang name differs between profiles, the
/// units of a profile or the times one unit reads it (ADR-083).
fn inconsistent_names(relative: &str, range: SourceRange, names: &[(&str, &str)]) -> Diagnostic {
    let names: Vec<String> = names
        .iter()
        .map(|(profile, name)| format!("{profile}: {name}"))
        .collect();
    Diagnostic {
        severity: DiagnosticSeverity::Warning,
        code: code_tag(&FunctionCode::InconsistentEffectiveName),
        message: format!(
            "this function has different Clang names ({})",
            names.join(", ")
        ),
        path: relative.to_owned(),
        build_profile_id: None,
        source_range: Some(range),
        location: None,
    }
}

const PLEASE_REPORT: &str = "This is an error of lcm; please report it at \
                             https://github.com/tya5/legacy-c-metrics/issues";

/// ADR-089: the message of a unit that failed for `what`, an error of lcm's own.
fn internal_error(what: &str) -> String {
    format!(
        "lcm failed to analyze this translation unit, so it and the headers it reads have no \
         effective values: {what}. {PLEASE_REPORT}"
    )
}

/// ADR-097: the file without a result: the engine gave not even its S/P. `why`:
/// for each unit of the file its profile and what happened, or what happened to
/// the file without a unit.
fn lost_file(ordinal: usize, relative: &str, why: Vec<(Option<String>, String)>) -> Arrived {
    let diagnostics = why
        .into_iter()
        .map(|(build_profile_id, what)| Diagnostic {
            severity: DiagnosticSeverity::Error,
            code: INTERNAL_ERROR.to_owned(),
            message: format!(
                "lcm failed to analyze this file, so it is not in the result: {what}. \
                 {PLEASE_REPORT}"
            ),
            path: relative.to_owned(),
            build_profile_id,
            source_range: None,
            location: None,
        })
        .collect();
    Arrived::Lost {
        ordinal,
        diagnostics,
    }
}

/// ADR-097: the engine gave no S/P of a file it had already scanned in a unit
/// of this analysis: a failure that is not the input's.
fn not_the_input(relative: &str, what: &str) -> AnalyzeError {
    AnalyzeError::Engine(format!(
        "{relative}: the engine scanned this file in one translation unit and failed on it later: \
         {what}"
    ))
}

/// Why an error withheld E for the whole translation unit in this profile, or
/// `None` when E was computed: the first error diagnostic.
pub(crate) fn withheld(profile: &ProfileResult) -> Option<EffectiveUnavailableReason> {
    profile
        .diagnostics
        .iter()
        .find(|d| d.severity == Severity::Error)
        .and_then(|d| match d.code {
            ProfileDiagnosticCode::MissingHeader => Some(EffectiveUnavailableReason::MissingHeader),
            ProfileDiagnosticCode::UnsupportedCompilerFlag => {
                Some(EffectiveUnavailableReason::UnsupportedCompilerFlag)
            }
            ProfileDiagnosticCode::FrontendError => Some(EffectiveUnavailableReason::FrontendError),
            ProfileDiagnosticCode::InternalError => Some(EffectiveUnavailableReason::InternalError),
            ProfileDiagnosticCode::UnresolvedOrigin
            | ProfileDiagnosticCode::InclusionDependent
            | ProfileDiagnosticCode::IgnoredAttribute => None,
        })
}

/// What a result without an error gives of every file it analyzed.
pub(crate) const RECEIVED: &str = "checked when the engine's result was received (ADR-089)";

/// The availability of a file's `FUNCTION_COUNT` in E in `profile` among its
/// `values` (ADR-041), which the file values of ADR-055 and ADR-060 share.
pub(crate) fn function_count_e(
    values: &[MetricValue],
    profile: &str,
) -> Option<(Availability, Option<UnavailableReason>)> {
    values
        .iter()
        .find(|value| {
            value.metric_id == "FUNCTION_COUNT"
                && value.scope == Scope::E
                && value.build_profile_id.as_deref() == Some(profile)
        })
        .map(|value| (value.availability, value.unavailable_reason))
}

/// What a file's `FUNCTION_COUNT` in E is in each profile, by profile number
/// (`None`: the profile has no value).
pub(crate) type FunctionCounts = Vec<Option<(Availability, Option<UnavailableReason>)>>;

/// The file numbered `file` is stored with `values`: its `FUNCTION_COUNT` in E
/// of each profile of `profiles` goes to the work tables, where the symbol and
/// finding ledgers read it (ADR-072).
fn store_function_counts(
    scratch: &Scratch,
    file: u32,
    values: &[MetricValue],
    profiles: &[String],
) -> Result<(), AnalyzeError> {
    if profiles.is_empty() {
        return Ok(());
    }
    let counted: FunctionCounts = profiles
        .iter()
        .map(|profile| function_count_e(values, profile))
        .collect();
    let counted =
        serde_json::to_vec(&counted).map_err(|err| AnalyzeError::Analysis(err.to_string()))?;
    scratch.store_function_count(file, &counted)?;
    Ok(())
}

/// What `store_function_counts` kept for the file numbered `file`.
pub(crate) fn function_counts(
    scratch: &Scratch,
    file: u32,
) -> Result<FunctionCounts, AnalyzeError> {
    serde_json::from_slice(&scratch.function_count(file)?)
        .map_err(|err| AnalyzeError::Analysis(err.to_string()))
}

/// Why the profile has no E of the file's functions: `missing_build_profile`
/// where no unit of the profile is or reads the file, or the reason of an error
/// that withheld it.
pub(crate) fn profile_unavailable(run: &ProfileRun) -> Option<(Availability, UnavailableReason)> {
    let withheld = match &run.built {
        Built::Missing => {
            return Some((
                Availability::NotAvailable,
                UnavailableReason::MissingBuildProfile,
            ));
        }
        Built::Unit { profile, .. } => withheld(profile),
        Built::Header(header) => header.withheld.map(|(_, reason)| reason),
    };
    withheld.map(unavailable)
}

/// ADR-041 `FUNCTION_COUNT` in E: the file's functions (source and
/// `effective_only`) that the profile is known to compile, by their
/// `E_COMPLEXITY`; a record of another profile only (ADR-016) has no value in
/// this one. `missing_build_profile` where no unit of the profile is or reads
/// the file. An error that withheld the profile's E withholds the count for the same reason;
/// a function that may or may not be compiled leaves it unknown for its reason.
fn counted_functions(
    run: &ProfileRun,
    functions: &[FunctionSnapshot],
) -> Result<Counted, AnalyzeError> {
    if let Some((availability, reason)) = profile_unavailable(run) {
        return Ok(Counted::Unavailable(availability, reason));
    }
    let mut counted = Vec::new();
    for (index, function) in functions.iter().enumerate() {
        let Some(value) = function.values.iter().find(|v| {
            v.metric_id == "E_COMPLEXITY" && v.build_profile_id.as_deref() == Some(run.id)
        }) else {
            continue;
        };
        match (value.availability, value.unavailable_reason) {
            (Availability::Available, _)
            | (Availability::Unknown, Some(UnavailableReason::UnresolvedEffectiveStructure)) => {
                counted.push(index)
            }
            (Availability::NotApplicable, _)
            | (Availability::NotAvailable, Some(UnavailableReason::MissingBuildProfile)) => {}
            (
                Availability::Unknown,
                Some(
                    reason @ (UnavailableReason::UnmatchedFunction
                    | UnavailableReason::TranslationUnitDependent
                    | UnavailableReason::InclusionDependent),
                ),
            ) => return Ok(Counted::Unavailable(Availability::Unknown, reason)),
            (availability, reason) => {
                return Err(AnalyzeError::Analysis(format!(
                    "a function of a complete analysis has E {availability:?} {reason:?}"
                )));
            }
        }
    }
    Ok(Counted::Functions(counted))
}

/// The functions `FUNCTION_COUNT` counts in E in one profile, or why the
/// count is not known (ADR-041).
enum Counted {
    /// Their indexes among the file's function records.
    Functions(Vec<usize>),
    Unavailable(Availability, UnavailableReason),
}

/// ADR-051: the linkage Clang gave a function definition in one profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Linkage {
    Internal,
    External,
    /// The units of the profile that read the header (ADR-024), or the times
    /// one unit reads it (ADR-083), give different linkages.
    Dependent(UnavailableReason),
    /// No unit of the profile compiled it.
    None,
}

fn linkage_of(internal: bool) -> Linkage {
    if internal {
        Linkage::Internal
    } else {
        Linkage::External
    }
}

/// The linkage the file's own unit gave a function by its definitions of it.
fn unit_linkage(definitions: &[ClangDefinition]) -> Linkage {
    match headers::one_value(definitions, |one| &one.internal_linkage) {
        Ok(Some(&internal)) => linkage_of(internal),
        Ok(None) => Linkage::None,
        Err(reason) => Linkage::Dependent(unavailable(reason).1),
    }
}

/// The linkage the units of one profile gave a definition of a header
/// (ADR-024), with the warning that names the units when they disagree.
fn agreed_linkage<'a>(
    agreement: &Agreement<bool>,
    diagnostics: &mut Vec<Diagnostic>,
    at: impl FnOnce() -> Dependent<'a>,
) -> Linkage {
    match agreement.verdict(None) {
        Verdict::Agreed(&internal) => linkage_of(internal),
        Verdict::NotApplicable => Linkage::None,
        Verdict::Unavailable(reason) => Linkage::Dependent(unavailable(reason).1),
        Verdict::Dependent(values) => {
            diagnostics.push(dependent(at(), values, |&internal| {
                if internal {
                    "internal linkage".to_owned()
                } else {
                    "external linkage".to_owned()
                }
            }));
            Linkage::Dependent(UnavailableReason::TranslationUnitDependent)
        }
    }
}

/// ADR-051: the number of file-scope variable definitions with external
/// linkage of the file in one profile; `None` where the units that read the
/// header give different sets (ADR-024), with the warning that names them.
fn variable_definition_count(
    run: &ProfileRun,
    relative: &str,
    units: &UnitPaths,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Option<i64>, AnalyzeError> {
    let withheld = || {
        AnalyzeError::Analysis(format!(
            "{relative}: a counted file has no variable definitions"
        ))
    };
    match &run.built {
        Built::Missing => Err(withheld()),
        Built::Unit { profile, .. } => {
            let variables = profile.variable_definitions.as_ref().expect(RECEIVED);
            let external = variables.iter().filter(|one| !one.internal_linkage);
            Ok(Some(external.count() as i64))
        }
        Built::Header(header) => match header.variables.verdict(header.withheld) {
            Verdict::Agreed(variables) => Ok(Some(variables.len() as i64)),
            Verdict::Unavailable(_) | Verdict::NotApplicable => Err(withheld()),
            Verdict::Dependent(values) => {
                diagnostics.push(dependent(
                    Dependent {
                        path: relative,
                        units,
                        profile_id: run.id,
                        source_range: None,
                    },
                    values,
                    |variables| variables_text(variables),
                ));
                Ok(None)
            }
        },
    }
}

fn variables_text(variables: &[(String, [u32; 2])]) -> String {
    let names: Vec<&str> = variables.iter().map(|(name, _)| name.as_str()).collect();
    format!(
        "{} external-linkage variable definitions ({})",
        names.len(),
        names.join(", ")
    )
}

/// ADR-064 `FIXED_WIDTH_TYPE_RATIO` of the file in one profile: available where
/// `FUNCTION_COUNT` in E is (`counted`), not applicable without an integer
/// declaration, unknown (`translation_unit_dependent`) where the units that
/// read a header count differently (ADR-024).
fn fixed_width_ratio(
    run: &ProfileRun,
    counted: &Counted,
    relative: &str,
    units: &UnitPaths,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Reading, AnalyzeError> {
    if let Counted::Unavailable(availability, reason) = counted {
        return Ok(Reading::unavailable(*availability, *reason));
    }
    let withheld = || {
        AnalyzeError::Analysis(format!(
            "{relative}: a counted file has no type declarations"
        ))
    };
    let types = match &run.built {
        Built::Missing => return Err(withheld()),
        Built::Unit { profile, .. } => profile.type_declarations.expect(RECEIVED),
        Built::Header(header) => match header.type_declarations.verdict(header.withheld) {
            Verdict::Agreed(types) => *types,
            Verdict::Unavailable(_) | Verdict::NotApplicable => return Err(withheld()),
            Verdict::Dependent(values) => {
                diagnostics.push(dependent(
                    Dependent {
                        path: relative,
                        units,
                        profile_id: run.id,
                        source_range: None,
                    },
                    values,
                    |types| {
                        format!(
                            "{} integer declarations, {} of fixed width",
                            types.integers, types.fixed_width
                        )
                    },
                ));
                return Ok(Reading::unknown(
                    UnavailableReason::TranslationUnitDependent,
                ));
            }
        },
    };
    Ok(source_metrics::ratio(types.fixed_width, types.integers))
}

/// ADR-051 `PUBLIC_API_COUNT` and `STATIC_FUNCTION_RATIO` of the file in one
/// profile (`run_index`th). Both are available where `FUNCTION_COUNT` in E is
/// (`counted`); they are unknown where the units that read a header give
/// different linkages or variable definitions (`translation_unit_dependent`), or
/// the times one unit reads a function different linkages
/// (`inclusion_dependent`): the reason of the first such function, else of the
/// variables.
fn linkage_readings(
    run: &ProfileRun,
    counted: &Counted,
    linkages: &[Vec<Linkage>],
    run_index: usize,
    relative: &str,
    units: &UnitPaths,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(Reading, Reading), AnalyzeError> {
    let indexes = match counted {
        Counted::Unavailable(availability, reason) => {
            return Ok((
                Reading::unavailable(*availability, *reason),
                Reading::unavailable(*availability, *reason),
            ));
        }
        Counted::Functions(indexes) => indexes,
    };
    let (mut external, mut internal, mut dependent_linkage) = (0, 0, None);
    for &index in indexes {
        match linkages[index][run_index] {
            Linkage::External => external += 1,
            Linkage::Internal => internal += 1,
            Linkage::Dependent(reason) => {
                dependent_linkage.get_or_insert(reason);
            }
            Linkage::None => {
                return Err(AnalyzeError::Analysis(format!(
                    "{relative}: a function counted in E has no linkage"
                )));
            }
        }
    }
    let ratio = match dependent_linkage {
        Some(reason) => Reading::unknown(reason),
        None => source_metrics::ratio(internal, internal + external),
    };
    let variables = variable_definition_count(run, relative, units, diagnostics)?;
    let public_api = match (dependent_linkage, variables) {
        (Some(reason), _) => Reading::unknown(reason),
        (None, Some(variables)) => reading_of(Outcome::Value(external + variables)),
        (None, None) => Reading::unknown(UnavailableReason::TranslationUnitDependent),
    };
    Ok((public_api, ratio))
}

/// ADR-027: what the units of one profile selected and named in a file's
/// conditionals; ADR-032: which of its definitions they processed as
/// redefinitions.
struct Preprocessed {
    /// The conditional arms selected by any unit, sorted.
    arms: Vec<u32>,
    /// ADR-063: the number of distinct sets of arms the units selected, one
    /// set per unit (`PP_VARIANT_COUNT`); 1 for a unit's own file.
    variants: usize,
    /// The number of distinct undefined names in evaluated conditions.
    undefined: usize,
    /// The number of distinct definitions any unit processed as a
    /// redefinition (`M_REDEFINITION_COUNT`).
    redefined: usize,
}

/// The file's [`Preprocessed`] in one profile, or why the profile has none: no
/// unit read the file, or the first unit whose error withheld E.
fn preprocessed(run: &ProfileRun) -> Result<Preprocessed, (Availability, UnavailableReason)> {
    match &run.built {
        Built::Missing => Err((
            Availability::NotAvailable,
            UnavailableReason::MissingBuildProfile,
        )),
        Built::Unit { profile, .. } => match withheld(profile) {
            Some(reason) => Err(unavailable(reason)),
            None => match (
                &profile.selected_arms,
                &profile.undefined_macros,
                &profile.macros,
            ) {
                (Some(arms), Some(names), Some(macros)) => Ok(Preprocessed {
                    arms: arms.clone(),
                    variants: 1,
                    undefined: names.len(),
                    redefined: macros.redefined.len(),
                }),
                _ => unreachable!("{RECEIVED}"),
            },
        },
        Built::Header(header) => match header.withheld {
            Some((_, reason)) => Err(unavailable(reason)),
            None => Ok(Preprocessed {
                arms: header.selected_arms.iter().copied().collect(),
                variants: header.arm_sets.len(),
                undefined: header.undefined_macros.len(),
                redefined: header.redefined.len(),
            }),
        },
    }
}

/// `M_UNRESOLVED_EXPANSION_COUNT` of one file in one profile. Where an error
/// withheld E the engine has no count: the profile's error is the reason. In a
/// header, the units of the profile decide it together (ADR-024).
fn unresolved_expansion_count(
    run: &ProfileRun,
    file_entity: &str,
    units: &UnitPaths,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<MetricValue, AnalyzeError> {
    let reading = match &run.built {
        Built::Missing => Reading::unavailable(
            Availability::NotAvailable,
            UnavailableReason::MissingBuildProfile,
        ),
        Built::Unit { profile, .. } => {
            match (profile.unresolved_expansion_count, withheld(profile)) {
                (Some(count), _) => reading_of(Outcome::Value(count)),
                (None, Some(reason)) => {
                    let (availability, reason) = unavailable(reason);
                    Reading::unavailable(availability, reason)
                }
                (None, None) => unreachable!("withheld when there is no count"),
            }
        }
        Built::Header(header) => match header.unresolved_expansions.verdict(None) {
            Verdict::Agreed(count) => reading_of(Outcome::Value(*count)),
            Verdict::Unavailable(reason) => {
                let (availability, reason) = unavailable(reason);
                Reading::unavailable(availability, reason)
            }
            Verdict::NotApplicable => unreachable!("every unit that reads a file counts it"),
            Verdict::Dependent(values) => {
                diagnostics.push(dependent(
                    Dependent {
                        path: file_entity,
                        units,
                        profile_id: run.id,
                        source_range: None,
                    },
                    values,
                    |count| format!("M_UNRESOLVED_EXPANSION_COUNT {count}"),
                ));
                Reading::unavailable(
                    Availability::Unknown,
                    UnavailableReason::TranslationUnitDependent,
                )
            }
        },
    };
    build_metric(
        "M_UNRESOLVED_EXPANSION_COUNT",
        Scope::E,
        EntityKind::File,
        file_entity,
        Some(run.id),
        reading,
    )
}

/// ADR-016 値: a skipped arm is `not_applicable`; an unmatched or unresolved
/// function, or one a unit gives different values (ADR-083), is `unknown`; a profile that cannot be analyzed (missing header,
/// unsupported flag, frontend error) is `not_available`.
pub(crate) fn unavailable(reason: EffectiveUnavailableReason) -> (Availability, UnavailableReason) {
    match reason {
        EffectiveUnavailableReason::NotApplicable => (
            Availability::NotApplicable,
            UnavailableReason::NotApplicable,
        ),
        EffectiveUnavailableReason::UnmatchedFunction => {
            (Availability::Unknown, UnavailableReason::UnmatchedFunction)
        }
        EffectiveUnavailableReason::UnresolvedEffectiveStructure => (
            Availability::Unknown,
            UnavailableReason::UnresolvedEffectiveStructure,
        ),
        EffectiveUnavailableReason::MissingHeader => {
            (Availability::NotAvailable, UnavailableReason::MissingHeader)
        }
        EffectiveUnavailableReason::UnsupportedCompilerFlag => (
            Availability::NotAvailable,
            UnavailableReason::UnsupportedCompilerFlag,
        ),
        EffectiveUnavailableReason::FrontendError => {
            (Availability::NotAvailable, UnavailableReason::FrontendError)
        }
        EffectiveUnavailableReason::InclusionDependent => {
            (Availability::Unknown, UnavailableReason::InclusionDependent)
        }
        EffectiveUnavailableReason::InternalError => {
            (Availability::NotAvailable, UnavailableReason::InternalError)
        }
    }
}

fn metric(
    metric_id: String,
    scope: Scope,
    entity_kind: EntityKind,
    entity_id: String,
    reading: Reading,
) -> Result<MetricValue, AnalyzeError> {
    build_metric(&metric_id, scope, entity_kind, &entity_id, None, reading)
}

pub(crate) fn build_metric(
    metric_id: &str,
    scope: Scope,
    entity_kind: EntityKind,
    entity_id: &str,
    build_profile_id: Option<&str>,
    reading: Reading,
) -> Result<MetricValue, AnalyzeError> {
    let spec = lcm_core::catalog()
        .metrics
        .iter()
        .find(|metric| metric.id == metric_id)
        .ok_or_else(|| {
            AnalyzeError::Analysis(format!("engine returned unknown metric {metric_id}"))
        })?;
    if spec.catalog_status != CatalogStatus::Implemented || !spec.scopes.contains(&scope) {
        return Err(AnalyzeError::Analysis(format!(
            "metric {metric_id} is not implemented for scope {scope:?}"
        )));
    }
    Ok(MetricValue {
        metric_id: metric_id.to_owned(),
        scope,
        entity_kind,
        entity_id: entity_id.to_owned(),
        build_profile_id: build_profile_id.map(str::to_owned),
        value: reading.value,
        numerator: reading.numerator,
        denominator: reading.denominator,
        formula_version: spec.formula_version.clone(),
        availability: reading.availability,
        unavailable_reason: reading.reason,
        estimated: false,
        measured: false,
        evidence_inputs: Vec::new(),
    })
}

/// `source_path_invalid` (`docs/agent-integration.md` §2.3): the path as the
/// user gave it, and why it cannot be analyzed.
fn source_path_invalid(file: &Path, reason: &str, message: String) -> AnalyzeError {
    AnalyzeError::Usage {
        code: SOURCE_PATH_INVALID,
        message,
        details: json!({"path": file.to_string_lossy(), "reason": reason}),
    }
}

/// ルートからの相対パス（POSIX区切り）。ルート外・存在しないファイルは使用法エラー。
pub(crate) fn root_relative(root: &Path, file: &Path) -> Result<String, AnalyzeError> {
    usable_path(root, file)
        .map_err(|unusable| source_path_invalid(file, unusable.reason, unusable.message))
}

/// Why a source file cannot be analyzed under the root.
struct Unusable {
    reason: &'static str,
    message: String,
}

fn usable_path(root: &Path, file: &Path) -> Result<String, Unusable> {
    let unusable = |reason, message| Unusable { reason, message };
    let canonical = file.canonicalize().map_err(|err| {
        let reason = if err.kind() == std::io::ErrorKind::NotFound {
            "missing"
        } else {
            "io"
        };
        unusable(reason, format!("{}: {err}", file.display()))
    })?;
    if !canonical.is_file() {
        return Err(unusable(
            "not_a_file",
            format!("{} is not a file", file.display()),
        ));
    }
    let relative = canonical.strip_prefix(root).map_err(|_| {
        unusable(
            "outside_root",
            format!("{} is outside the root {}", file.display(), root.display()),
        )
    })?;
    // The engine reads the file: one it cannot open fails here, as this entry's.
    std::fs::File::open(&canonical)
        .map_err(|err| unusable("io", format!("{}: {err}", file.display())))?;
    relative
        .components()
        .map(|component| {
            component.as_os_str().to_str().ok_or_else(|| {
                unusable("not_utf8", format!("{} is not valid UTF-8", file.display()))
            })
        })
        .collect::<Result<Vec<_>, _>>()
        .map(|parts| parts.join("/"))
}

#[cfg(test)]
#[path = "analyze_tests.rs"]
mod tests;
