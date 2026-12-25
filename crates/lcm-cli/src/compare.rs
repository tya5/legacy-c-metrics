//! `lcm compare` (ADR-033): the values of two stored snapshots, side by side.

use std::path::Path;

use lcm_core::Incompatibility;
use lcm_storage::StoredSnapshot;
use serde::{
    Serialize, Serializer,
    ser::{Error as _, SerializeSeq},
};
use serde_json::{Value, json};

use crate::failure::Failure;

/// A validated `lcm compare` request over two stored snapshots, ready to be written.
pub(crate) struct Prepared {
    base: StoredSnapshot,
    head: StoredSnapshot,
    metrics: Vec<String>,
    /// The ordinals of the file of each path, in path order: (base, head).
    files: Vec<(Option<usize>, Option<usize>)>,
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
    let files = pair_by_path(
        base.files_by_path().map_err(unreadable)?,
        head.files_by_path().map_err(unreadable)?,
    );
    Ok(Prepared {
        base,
        head,
        metrics: metrics.to_vec(),
        files,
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
        let warnings = if self.incompatibilities.is_empty() {
            Vec::new()
        } else {
            vec![json!({
                "build_profile_id": null,
                "code": "incompatible_base",
                "location": null,
                "message": format!(
                    "the snapshots differ in {} versions; the differences are in result.incompatibilities",
                    self.incompatibilities.len()
                ),
                "path": null,
                "severity": "warning",
                "source_range": null,
            })]
        };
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
        let Prepared {
            base,
            head,
            metrics,
            files,
            ..
        } = self.0;
        let mut seq = s.serialize_seq(None)?;
        for &(base_file, head_file) in files {
            let base_file = base_file
                .map(|ordinal| base.read_file(ordinal))
                .transpose()
                .map_err(S::Error::custom)?;
            let head_file = head_file
                .map(|ordinal| head.read_file(ordinal))
                .transpose()
                .map_err(S::Error::custom)?;
            for row in lcm_diff::compare_file(base_file.as_ref(), head_file.as_ref(), metrics) {
                // Through `Value` for the sorted key order of every document.
                let row = serde_json::to_value(&row).map_err(S::Error::custom)?;
                seq.serialize_element(&row)?;
            }
        }
        seq.end()
    }
}
