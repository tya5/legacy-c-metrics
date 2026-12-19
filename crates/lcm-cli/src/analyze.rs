use std::path::{Path, PathBuf};

use lcm_core::{
    AnalysisStatus, Availability, EntityKind, FileSnapshot, MetricValue, Snapshot, ToolInfo,
};
use lcm_cpp_bridge::{ABI_VERSION, Engine};

const SNAPSHOT_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, thiserror::Error)]
pub enum AnalyzeError {
    /// 入力・使用法エラー（終了コード10）。
    #[error("{0}")]
    Usage(String),
    /// 解析エラー（終了コード20）。
    #[error("{0}")]
    Analysis(String),
}

/// `files` を指定順に source-only 解析し、スナップショットを組み立てる。
pub fn run(root: Option<&Path>, files: &[PathBuf]) -> Result<Snapshot, AnalyzeError> {
    let root = match root {
        Some(root) => root.to_path_buf(),
        None => std::env::current_dir().map_err(|err| {
            AnalyzeError::Usage(format!("cannot read the current directory: {err}"))
        })?,
    };
    let root = root
        .canonicalize()
        .map_err(|err| AnalyzeError::Usage(format!("root {}: {err}", root.display())))?;

    let engine = Engine::load().map_err(|err| AnalyzeError::Analysis(err.to_string()))?;
    let mut clang_version = None;
    let mut snapshots = Vec::with_capacity(files.len());
    for file in files {
        let relative = root_relative(&root, file)?;
        let absolute = std::path::absolute(file)
            .map_err(|err| AnalyzeError::Usage(format!("{}: {err}", file.display())))?;
        let result = engine
            .analyze_source_only(&absolute)
            .map_err(|err| AnalyzeError::Analysis(format!("{relative}: {err}")))?;
        clang_version.get_or_insert(result.clang_version);

        let values = result
            .values
            .into_iter()
            .map(|value| {
                let spec = lcm_core::catalog()
                    .metrics
                    .iter()
                    .find(|metric| metric.id == value.metric_id)
                    .ok_or_else(|| {
                        AnalyzeError::Analysis(format!(
                            "engine returned unknown metric {}",
                            value.metric_id
                        ))
                    })?;
                Ok(MetricValue {
                    metric_id: value.metric_id,
                    scope: value.scope,
                    entity_kind: EntityKind::File,
                    entity_id: relative.clone(),
                    build_profile_id: None,
                    value: Some(value.value.into()),
                    formula_version: spec.formula_version.clone(),
                    availability: Availability::Available,
                    unavailable_reason: None,
                })
            })
            .collect::<Result<Vec<_>, AnalyzeError>>()?;
        snapshots.push(FileSnapshot {
            path: relative,
            input_hash: result.input_hash,
            analysis_status: AnalysisStatus::Complete,
            values,
        });
    }

    Ok(Snapshot {
        snapshot_schema_version: SNAPSHOT_SCHEMA_VERSION,
        tool: ToolInfo {
            lcm_version: env!("CARGO_PKG_VERSION").to_string(),
            engine_abi_version: ABI_VERSION,
            // `files` is non-empty (clap requires at least one), so a version was recorded.
            clang_version: clang_version.expect("at least one file"),
        },
        files: snapshots,
    })
}

/// ルートからの相対パス（POSIX区切り）。ルート外・存在しないファイルは使用法エラー。
fn root_relative(root: &Path, file: &Path) -> Result<String, AnalyzeError> {
    let canonical = file
        .canonicalize()
        .map_err(|err| AnalyzeError::Usage(format!("{}: {err}", file.display())))?;
    if !canonical.is_file() {
        return Err(AnalyzeError::Usage(format!(
            "{} is not a file",
            file.display()
        )));
    }
    let relative = canonical.strip_prefix(root).map_err(|_| {
        AnalyzeError::Usage(format!(
            "{} is outside the root {}",
            file.display(),
            root.display()
        ))
    })?;
    relative
        .components()
        .map(|component| {
            component.as_os_str().to_str().ok_or_else(|| {
                AnalyzeError::Usage(format!("{} is not valid UTF-8", file.display()))
            })
        })
        .collect::<Result<Vec<_>, _>>()
        .map(|parts| parts.join("/"))
}
