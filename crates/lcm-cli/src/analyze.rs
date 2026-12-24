use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::json;

use lcm_core::{
    AnalysisStatus, CatalogStatus, EntityKind, FileSnapshot, FunctionSnapshot, MetricValue,
    ProfileSnapshot, Scope, Snapshot, SourceRange, ToolInfo,
};
use lcm_cpp_bridge::{
    ABI_VERSION, DiagnosticCode, Engine, EngineFunction, Measurement, SourceOnlyResult,
};

use crate::source_metrics::{self, Reading};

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
        }
    }
}

pub struct Analysis {
    pub snapshot: Snapshot,
    pub diagnostics: Vec<Diagnostic>,
}

// Only the list serializer may project these file metrics. Their entity IDs
// are unallocated empty slots; output borrows the containing file's path.
pub(super) struct ListAnalysis(Analysis);

impl ListAnalysis {
    pub(super) fn files(&self) -> &[FileSnapshot] {
        &self.0.snapshot.files
    }

    /// The snapshot with each file value's entity ID filled in (the file's
    /// path), for storage. Output still borrows the path, so it is unchanged.
    pub(super) fn snapshot_with_entity_ids(&mut self) -> &Snapshot {
        for file in &mut self.0.snapshot.files {
            for value in &mut file.values {
                value.entity_id.clone_from(&file.path);
            }
        }
        &self.0.snapshot
    }

    pub(super) fn profiles(&self) -> &[ProfileSnapshot] {
        &self.0.snapshot.profiles
    }

    pub(super) fn tool(&self) -> &ToolInfo {
        &self.0.snapshot.tool
    }

    pub(super) fn diagnostics(&self) -> &[Diagnostic] {
        &self.0.diagnostics
    }

    #[cfg(test)]
    pub(super) fn repeat_files_for_writer_test(mut self, copies: usize) -> Self {
        let files = self.0.snapshot.files.clone();
        for _ in 1..copies {
            self.0.snapshot.files.extend(files.iter().cloned());
        }
        self
    }
}

#[derive(Serialize)]
pub struct Diagnostic {
    pub(super) severity: &'static str,
    pub(super) code: DiagnosticCode,
    pub(super) message: String,
    pub(super) path: String,
    pub(super) source_range: SourceRange,
}

/// `files` を指定順に source-only 解析し、スナップショットを組み立てる。
pub fn run(root: Option<&Path>, files: &[PathBuf]) -> Result<Analysis, AnalyzeError> {
    let root = match root {
        Some(root) => root.to_path_buf(),
        None => std::env::current_dir().map_err(|err| AnalyzeError::Usage {
            code: "invalid_root",
            message: format!("cannot read the current directory: {err}"),
            details: json!({"path": null}),
        })?,
    };
    let root = root.canonicalize().map_err(|err| AnalyzeError::Usage {
        code: "invalid_root",
        message: format!("root {}: {err}", root.display()),
        details: json!({"path": root.to_string_lossy()}),
    })?;

    let jobs = files.iter().map(|file| {
        let relative = root_relative(&root, file)?;
        let absolute = std::path::absolute(file)
            .map_err(|err| source_path_invalid(file, "io", err.to_string()))?;
        Ok((absolute, relative))
    });
    run_jobs(jobs)
}

/// Execute a nonempty list of jobs in input order. The argv adapter resolves
/// each job lazily to preserve its existing error order; the list adapter
/// prepares every job before entering this pipeline.
pub(crate) fn run_jobs(
    jobs: impl ExactSizeIterator<Item = Result<(PathBuf, String), AnalyzeError>>,
) -> Result<Analysis, AnalyzeError> {
    run_jobs_with(jobs, project_source)
}

pub(super) fn run_list_jobs(
    jobs: impl ExactSizeIterator<Item = Result<(PathBuf, String), AnalyzeError>>,
) -> Result<ListAnalysis, AnalyzeError> {
    run_jobs_with(jobs, |path, result| {
        project_source_with(path, result, |_| String::new())
    })
    .map(ListAnalysis)
}

fn run_jobs_with(
    jobs: impl ExactSizeIterator<Item = Result<(PathBuf, String), AnalyzeError>>,
    project: impl Fn(String, SourceOnlyResult) -> Result<(FileSnapshot, Vec<Diagnostic>), AnalyzeError>,
) -> Result<Analysis, AnalyzeError> {
    let engine = Engine::load().map_err(|err| AnalyzeError::Analysis(err.to_string()))?;
    let mut clang_version = None;
    let mut diagnostics = Vec::new();
    let mut snapshots = Vec::with_capacity(jobs.len());
    for job in jobs {
        let (absolute, relative) = job?;
        let result = engine
            .analyze_source_only(&absolute)
            .map_err(|err| AnalyzeError::Analysis(format!("{relative}: {err}")))?;
        clang_version.get_or_insert_with(|| result.clang_version.clone());
        let (snapshot, source_diagnostics) = project(relative, result)?;
        snapshots.push(snapshot);
        diagnostics.extend(source_diagnostics);
    }

    Ok(Analysis {
        snapshot: Snapshot {
            snapshot_schema_version: Snapshot::SCHEMA_VERSION,
            // Both input adapters require a nonempty plan.
            tool: tool_info(clang_version.expect("at least one file")),
            profiles: Vec::new(),
            files: snapshots,
        },
        diagnostics,
    })
}

fn tool_info(clang_version: String) -> ToolInfo {
    ToolInfo {
        lcm_version: env!("CARGO_PKG_VERSION").to_string(),
        engine_abi_version: ABI_VERSION,
        clang_version,
    }
}

/// Project source-only S/P evidence using the caller's already resolved display
/// name. Neither the host path nor the input mechanism participates in IDs or
/// diagnostic locations here.
fn project_source(
    relative: String,
    result: SourceOnlyResult,
) -> Result<(FileSnapshot, Vec<Diagnostic>), AnalyzeError> {
    project_source_with(relative, result, str::to_owned)
}

fn project_source_with(
    relative: String,
    result: SourceOnlyResult,
    file_id: impl Fn(&str) -> String,
) -> Result<(FileSnapshot, Vec<Diagnostic>), AnalyzeError> {
    let file_entity = file_id(&relative);
    let sloc = result
        .values
        .iter()
        .find_map(
            |value| match (value.metric_id.as_str(), &value.measurement) {
                ("SLOC", Measurement::Available { value }) => Some(*value),
                _ => None,
            },
        )
        .ok_or_else(|| AnalyzeError::Analysis("engine returned no SLOC".into()))?;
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
    let functions = result
        .functions
        .into_iter()
        .map(|function| {
            let range = function.source_range;
            let loc = range.end[0]
                .checked_sub(range.start[0])
                .filter(|_| {
                    range.start[0] > 0
                        && range.start[1] > 0
                        && range.end[1] > 0
                        && range.end >= range.start
                })
                .ok_or_else(|| AnalyzeError::Analysis("invalid engine function range".into()))?;
            let id = serde_json::to_string(&(
                &relative,
                range.start,
                &function.signature,
                &function.condition_path,
            ))
            .map_err(|err| AnalyzeError::Analysis(err.to_string()))?;
            let loc = Measurement::Available {
                value: i64::from(loc) + 1,
            };
            function_loc.push(loc.clone());
            s_complexity.push(function.s_complexity.clone());
            check_complexity_terms(&function)?;
            let function_metrics = [
                (Scope::S, "FUNCTION_LOC", loc),
                (Scope::S, "S_COMPLEXITY", function.s_complexity),
                (Scope::S, "S_BRANCH_COUNT", function.s_branch_count),
                (Scope::S, "S_LOOP_COUNT", function.s_loop_count),
                (Scope::S, "S_CONDITION_COUNT", function.s_condition_count),
                (Scope::S, "NESTING_DEPTH", function.nesting_depth),
                (Scope::S, "RETURN_COUNT", function.return_count),
                (
                    Scope::S,
                    "PARAMETER_COUNT",
                    Measurement::Available {
                        value: function.parameter_count,
                    },
                ),
                (Scope::P, "PP_BRANCH_COUNT", function.pp_branch_count),
                (Scope::P, "PP_ELIF_COUNT", function.pp_elif_count),
                (Scope::P, "PP_DEPTH", function.pp_depth),
                (Scope::P, "P_COMPLEXITY", function.p_complexity),
            ];
            Ok(FunctionSnapshot {
                values: function_metrics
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
                    .collect::<Result<Vec<_>, _>>()?,
                id,
                name: function.name,
                source_range: range,
            })
        })
        .collect::<Result<Vec<_>, AnalyzeError>>()?;
    let count = i64::try_from(functions.len())
        .map_err(|_| AnalyzeError::Analysis("too many functions".into()))?;
    for (metric_id, scope, reading) in [
        (
            "FUNCTION_COUNT",
            Scope::S,
            Measurement::Available { value: count }.into(),
        ),
        ("S_TOTAL", Scope::S, source_metrics::total(&s_complexity)),
        ("S_MAX", Scope::S, source_metrics::maximum(&s_complexity)),
        (
            "S_AVERAGE",
            Scope::S,
            source_metrics::average(&s_complexity),
        ),
        (
            "MAX_FUNCTION_LOC",
            Scope::S,
            source_metrics::maximum(&function_loc),
        ),
        (
            "AVG_FUNCTION_LOC",
            Scope::S,
            source_metrics::average(&function_loc),
        ),
        (
            "PP_DIRECTIVE_DENSITY",
            Scope::P,
            source_metrics::density(result.directive_count, sloc),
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
    let analysis_status = if result.diagnostics.is_empty() {
        AnalysisStatus::Complete
    } else {
        AnalysisStatus::Partial
    };
    let diagnostics = result
        .diagnostics
        .into_iter()
        .map(|d| Diagnostic {
            severity: "warning",
            code: d.code,
            message: d.message,
            path: relative.clone(),
            source_range: d.source_range,
        })
        .collect();
    let snapshot = FileSnapshot {
        path: relative,
        input_hash: result.input_hash,
        analysis_status,
        values,
        functions,
    };
    Ok((snapshot, diagnostics))
}

/// ADR-004: S_COMPLEXITY = 1 + branches + loops + conditions. The engine
/// derives the first from the other three, so a disagreement is an engine bug.
fn check_complexity_terms(function: &EngineFunction) -> Result<(), AnalyzeError> {
    if let (
        Measurement::Available { value: total },
        Measurement::Available { value: branches },
        Measurement::Available { value: loops },
        Measurement::Available { value: conditions },
    ) = (
        &function.s_complexity,
        &function.s_branch_count,
        &function.s_loop_count,
        &function.s_condition_count,
    ) && *total != 1 + branches + loops + conditions
    {
        return Err(AnalyzeError::Analysis(format!(
            "engine S_COMPLEXITY {total} is not 1 + {branches} + {loops} + {conditions} for {}",
            function.name
        )));
    }
    Ok(())
}

fn metric(
    metric_id: String,
    scope: Scope,
    entity_kind: EntityKind,
    entity_id: String,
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
        metric_id,
        scope,
        entity_kind,
        entity_id,
        build_profile_id: None,
        value: reading.value,
        numerator: reading.numerator,
        denominator: reading.denominator,
        formula_version: spec.formula_version.clone(),
        availability: reading.availability,
        unavailable_reason: reading.reason,
    })
}

/// `source_path_invalid` (`docs/agent-integration.md` §2.3): the path as the
/// user gave it, and why it cannot be analyzed.
fn source_path_invalid(file: &Path, reason: &str, message: String) -> AnalyzeError {
    AnalyzeError::Usage {
        code: "source_path_invalid",
        message,
        details: json!({"path": file.to_string_lossy(), "reason": reason}),
    }
}

/// ルートからの相対パス（POSIX区切り）。ルート外・存在しないファイルは使用法エラー。
fn root_relative(root: &Path, file: &Path) -> Result<String, AnalyzeError> {
    let canonical = file.canonicalize().map_err(|err| {
        let reason = if err.kind() == std::io::ErrorKind::NotFound {
            "missing"
        } else {
            "io"
        };
        source_path_invalid(file, reason, format!("{}: {err}", file.display()))
    })?;
    if !canonical.is_file() {
        return Err(source_path_invalid(
            file,
            "not_a_file",
            format!("{} is not a file", file.display()),
        ));
    }
    let relative = canonical.strip_prefix(root).map_err(|_| {
        source_path_invalid(
            file,
            "outside_root",
            format!("{} is outside the root {}", file.display(), root.display()),
        )
    })?;
    relative
        .components()
        .map(|component| {
            component.as_os_str().to_str().ok_or_else(|| {
                source_path_invalid(
                    file,
                    "not_utf8",
                    format!("{} is not valid UTF-8", file.display()),
                )
            })
        })
        .collect::<Result<Vec<_>, _>>()
        .map(|parts| parts.join("/"))
}

#[cfg(test)]
#[path = "analyze_tests.rs"]
mod tests;
