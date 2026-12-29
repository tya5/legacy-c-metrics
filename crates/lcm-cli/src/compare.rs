//! `lcm compare` (ADR-033): the values of two stored snapshots, side by side.

use std::collections::BTreeMap;
use std::path::Path;

use lcm_core::{ArtifactSnapshot, Incompatibility};
use lcm_storage::StoredSnapshot;
use serde::{Serialize, Serializer, ser::SerializeSeq};
use serde_json::{Value, json};

use crate::failure::Failure;
use crate::rows::Stop;

/// A validated `lcm compare` request over two stored snapshots, ready to be written.
pub(crate) struct Prepared {
    base: StoredSnapshot,
    head: StoredSnapshot,
    metrics: Vec<String>,
    /// What each path holds, in path order.
    units: Vec<Unit>,
    incompatibilities: Vec<Incompatibility>,
}

/// Validate the options, open both snapshots and check that they can be compared
/// (FR-024). Nothing is compared yet.
pub(crate) fn prepare(
    db: &Path,
    base: i64,
    head: i64,
    metrics: &[String],
    allow_incompatible: bool,
) -> Result<Prepared, Failure> {
    for metric in metrics {
        if !lcm_core::catalog().metrics.iter().any(|m| &m.id == metric) {
            return Err(crate::report::invalid("metric", metric));
        }
    }
    let unreadable = |err| unreadable(db, err);
    let base = StoredSnapshot::open(db, Some(base)).map_err(unreadable)?;
    let head = StoredSnapshot::open(db, Some(head)).map_err(unreadable)?;
    let incompatibilities = lcm_diff::incompatibilities(
        (
            base.schema_version().map_err(unreadable)?,
            &base.formula_versions().map_err(unreadable)?,
        ),
        (
            head.schema_version().map_err(unreadable)?,
            &head.formula_versions().map_err(unreadable)?,
        ),
        metrics,
    );
    if !incompatibilities.is_empty() && !allow_incompatible {
        return Err(Failure::base_mismatch(
            base.snapshot_id(),
            head.snapshot_id(),
            &incompatibilities,
        ));
    }
    let units = units_by_path(Some(&base), &head).map_err(unreadable)?;
    Ok(Prepared {
        base,
        head,
        metrics: metrics.to_vec(),
        units,
        incompatibilities,
    })
}

/// A snapshot that cannot be read from the database: not found (a usage error) or a
/// storage failure.
pub(crate) fn unreadable(db: &Path, err: lcm_storage::Error) -> Failure {
    match err {
        lcm_storage::Error::SnapshotNotFound(requested) => Failure::input(
            "snapshot_not_found",
            err.to_string(),
            json!({"snapshot": requested}),
        ),
        other => Failure::storage(
            format!("cannot read the snapshots from {}: {other}", db.display()),
            json!({"path": db.to_string_lossy()}),
        ),
    }
}

/// What one path holds in the compared snapshots.
#[derive(Default)]
pub(crate) struct Unit {
    /// The ordinals of the source file: (base, head).
    pub(crate) files: (Option<usize>, Option<usize>),
    /// The linked ELF files of every profile (ADR-079).
    pub(crate) base_artifacts: Vec<ArtifactSnapshot>,
    pub(crate) head_artifacts: Vec<ArtifactSnapshot>,
}

/// The source files and artifacts of the head and the base, joined by path, in path
/// order.
pub(crate) fn units_by_path(
    base: Option<&StoredSnapshot>,
    head: &StoredSnapshot,
) -> Result<Vec<Unit>, lcm_storage::Error> {
    let mut units: BTreeMap<String, Unit> = BTreeMap::new();
    if let Some(base) = base {
        for (path, ordinal) in base.files_by_path()? {
            units.entry(path).or_default().files.0 = Some(ordinal);
        }
        for artifact in base.artifacts()? {
            let unit = units.entry(artifact.path.clone()).or_default();
            unit.base_artifacts.push(artifact);
        }
    }
    for (path, ordinal) in head.files_by_path()? {
        units.entry(path).or_default().files.1 = Some(ordinal);
    }
    for artifact in head.artifacts()? {
        let unit = units.entry(artifact.path.clone()).or_default();
        unit.head_artifacts.push(artifact);
    }
    Ok(units.into_values().collect())
}

/// The files of both snapshots joined by path; both lists are in path order.
pub(crate) fn pair_by_path(
    base: Vec<(String, usize)>,
    head: Vec<(String, usize)>,
) -> Vec<(Option<usize>, Option<usize>)> {
    let (mut base, mut head) = (base.into_iter().peekable(), head.into_iter().peekable());
    let mut files = Vec::new();
    loop {
        let order = match (base.peek(), head.peek()) {
            (None, None) => return files,
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (Some((b, _)), Some((h, _))) => b.cmp(h),
        };
        files.push(match order {
            std::cmp::Ordering::Less => (base.next().map(|(_, o)| o), None),
            std::cmp::Ordering::Greater => (None, head.next().map(|(_, o)| o)),
            std::cmp::Ordering::Equal => (base.next().map(|(_, o)| o), head.next().map(|(_, o)| o)),
        });
    }
}

impl Prepared {
    /// The `compare` envelope. The rows are written as the files are compared, so
    /// a failure to read a snapshot ends the output like a write failure: exit 40
    /// and no second envelope (ADR-015).
    pub(crate) fn envelope(&self) -> impl Serialize + '_ {
        let warnings = self
            .warnings()
            .into_iter()
            .map(|(code, message)| warning(code, &message))
            .collect();
        Envelope {
            command: "compare",
            diagnostics: warnings,
            error: None,
            lcm_output_version: 1,
            result: ResultView {
                base_snapshot_id: self.base.snapshot_id(),
                head_snapshot_id: self.head.snapshot_id(),
                incompatibilities: &self.incompatibilities,
                rows: Rows(self),
            },
            status: "complete",
        }
    }
}

/// The keys are in sorted order, like every other envelope.
#[derive(Serialize)]
struct Envelope<'a> {
    command: &'static str,
    diagnostics: Vec<Value>,
    error: Option<()>,
    lcm_output_version: u32,
    result: ResultView<'a>,
    status: &'static str,
}

#[derive(Serialize)]
struct ResultView<'a> {
    base_snapshot_id: i64,
    head_snapshot_id: i64,
    incompatibilities: &'a [Incompatibility],
    rows: Rows<'a>,
}

/// The rows, file by file in path order; only the files being compared are held.
struct Rows<'a>(&'a Prepared);

impl Serialize for Rows<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(None)?;
        self.0
            .each_row(|row| seq.serialize_element(row))
            .map_err(|stop| stop.serializer_error(|err| err))?;
        seq.end()
    }
}

impl Prepared {
    /// Hand each row to `visit` as a JSON value (the keys sorted, like every other
    /// document), path by path. The JSON and the CSV writers both
    /// come through here.
    pub(crate) fn each_row<E>(
        &self,
        mut visit: impl FnMut(&Value) -> Result<(), E>,
    ) -> Result<(), Stop<E>> {
        let Prepared {
            base,
            head,
            metrics,
            units,
            ..
        } = self;
        for unit in units {
            let (base_file, head_file) = unit.files;
            let base_file = base_file
                .map(|ordinal| base.read_file(ordinal))
                .transpose()
                .map_err(Stop::read)?;
            let head_file = head_file
                .map(|ordinal| head.read_file(ordinal))
                .transpose()
                .map_err(Stop::read)?;
            let mut rows = lcm_diff::compare_file(base_file.as_ref(), head_file.as_ref(), metrics);
            rows.extend(lcm_diff::compare_artifacts(
                &unit.base_artifacts,
                &unit.head_artifacts,
                metrics,
            ));
            for row in rows {
                let row = serde_json::to_value(&row).map_err(Stop::read)?;
                visit(&row).map_err(Stop::Visit)?;
            }
        }
        Ok(())
    }

    /// The warnings of the comparison, for the `diagnostics` of the envelope and for
    /// stderr under `--format csv`: (code, message).
    pub(crate) fn warnings(&self) -> Vec<(&'static str, String)> {
        version_warnings(&self.incompatibilities)
    }

    /// The warnings as the lines of stderr under `--format csv`, which has no
    /// `result.incompatibilities` to point to.
    pub(crate) fn stderr_warnings(&self) -> Vec<String> {
        self.warnings()
            .into_iter()
            .map(|_| describe(&self.incompatibilities))
            .collect()
    }

    /// The document around the table of `--format html` (ADR-048).
    pub(crate) fn html_document(&self) -> crate::html::Document {
        crate::html::Document {
            command: "lcm compare",
            rows_title: None,
            summary: vec![
                ("Base snapshot", self.base.snapshot_id().to_string()),
                ("Head snapshot", self.head.snapshot_id().to_string()),
                ("Tool version", env!("CARGO_PKG_VERSION").to_owned()),
            ],
            warnings: self
                .warnings()
                .into_iter()
                .map(|(code, _)| (code.to_owned(), describe(&self.incompatibilities)))
                .collect(),
            before: Vec::new(),
            sections: Vec::new(),
        }
    }

    /// The columns of `--format csv`: the keys of a row of `schemas/compare.schema.json`
    /// in order, a range in place (ADR-038).
    pub(crate) fn columns() -> Vec<crate::csv::Column> {
        use crate::csv::{keys, range};
        let mut columns = keys(&[
            &["ambiguous"],
            &["base_availability"],
            &["base_entity_id"],
            &["base_formula_version"],
        ]);
        columns.extend(range("base_source_range"));
        columns.extend(keys(&[
            &["base_unavailable_reason"],
            &["base_value"],
            &["build_profile_id"],
            &["candidates"],
            &["delta"],
            &["delta_type"],
            &["entity"],
            &["entity_id"],
            &["head_availability"],
            &["head_formula_version"],
            &["head_unavailable_reason"],
            &["head_value"],
            &["metric_id"],
            &["moved"],
            &["scope"],
            &["source"],
        ]));
        columns.extend(range("source_range"));
        columns.extend(keys(&[&["symbol"]]));
        columns
    }
}

/// The warning of a comparison across versions: (code, message).
pub(crate) fn version_warnings(
    incompatibilities: &[Incompatibility],
) -> Vec<(&'static str, String)> {
    if incompatibilities.is_empty() {
        return Vec::new();
    }
    vec![(
        "incompatible_base",
        format!(
            "the snapshots differ in {} versions; the differences are in result.incompatibilities",
            incompatibilities.len()
        ),
    )]
}

/// A warning about the whole result, as an entry of `diagnostics`.
pub(crate) fn warning(code: &str, message: &str) -> Value {
    json!({
        "build_profile_id": null,
        "code": code,
        "location": null,
        "message": message,
        "path": null,
        "severity": "warning",
        "source_range": null,
    })
}

/// The differing versions in one line for stderr: `the snapshots differ in 2 versions:
/// snapshot_schema_version 1 -> 2; formula_version c.x 1 -> 2`.
pub(crate) fn describe(incompatibilities: &[Incompatibility]) -> String {
    let found: Vec<String> = incompatibilities
        .iter()
        .map(|found| {
            let kind = serde_json::to_value(found.kind)
                .ok()
                .and_then(|kind| kind.as_str().map(str::to_owned))
                .unwrap_or_default();
            let metric = found
                .metric_id
                .as_deref()
                .map(|metric| format!(" {metric}"))
                .unwrap_or_default();
            format!("{kind}{metric} {} -> {}", found.base, found.head)
        })
        .collect();
    format!(
        "the snapshots differ in {} versions: {}",
        found.len(),
        found.join("; ")
    )
}
