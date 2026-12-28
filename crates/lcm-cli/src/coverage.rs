//! ADR-077: `COVERAGE_LINES` and `COVERAGE_BRANCHES` of each function and file and
//! profile, from LCOV tracefiles. Every record is known before the first unit: the
//! records go to the analysis's work tables, each with the file its section's path
//! resolves to. When a file is stored, its records are read and its values are
//! decided from them and its E. After the last file the work tables say how many
//! records of each input are on no line of an analyzed file.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use lcm_core::{
    Availability, EntityKind, EvidenceInput, EvidenceKind, FileSnapshot, MetricValue, Scope,
    UnavailableReason,
};
use lcm_evidence::{LcovError, Section};
use lcm_storage::{CoverageBranch, CoverageRecord, Scratch};
use serde_json::{Number, json};
use sha2::{Digest, Sha256};

use crate::analyze::{AnalyzeError, build_metric, function_count_e, root_relative};
use crate::compile_commands::Profile;
use crate::failure::Failure;
use crate::source_metrics::Reading;
use crate::stack_usage::resolve;

const LINES: &str = "COVERAGE_LINES";
const BRANCHES: &str = "COVERAGE_BRANCHES";

/// What is known of the profiles' tracefiles besides the work tables.
#[derive(Default)]
pub(crate) struct CoverageEvidence {
    /// By profile number: the profile has `coverage` (even with no `.info`).
    configured: Vec<bool>,
}

fn invalid(profile: &str, path: &Path, line: Option<usize>, message: String) -> Failure {
    Failure::input(
        "invalid_evidence",
        message,
        json!({"build_profile_id": profile, "path": path.to_string_lossy(), "line": line}),
    )
}

impl CoverageEvidence {
    /// Read every `*.info` below the `coverage` directories of the profile numbered
    /// `number` into `scratch`; the inputs get the IDs from `next_input` on. A file
    /// that cannot be read or has a line that is not of the format is an
    /// `invalid_evidence` input error, naming the file and the line.
    pub(crate) fn load_profile(
        &mut self,
        number: usize,
        profile: &Profile,
        root: &Path,
        scratch: &Scratch,
        next_input: &mut u32,
    ) -> Result<(), Failure> {
        let storage = |err: lcm_storage::Error| {
            Failure::storage_at(None, "keep the analysis work tables", &err)
        };
        if self.configured.len() <= number {
            self.configured.resize(number + 1, false);
        }
        self.configured[number] = !profile.coverage.is_empty();
        let profile_number = u32::try_from(number).expect("fewer than 2^32 profiles");
        let directories = profile.directories();
        let mut files = BTreeSet::new();
        for directory in &profile.coverage {
            let found = lcm_evidence::info_files(directory).map_err(|err| {
                invalid(
                    &profile.id,
                    directory,
                    None,
                    format!("cannot read {}: {err}", directory.display()),
                )
            })?;
            files.extend(found);
        }
        // The ids follow the order of the paths the snapshot records.
        let mut recorded: Vec<(String, PathBuf)> = files
            .into_iter()
            .map(|file| {
                let path = root_relative(root, &file)
                    .unwrap_or_else(|_| file.to_string_lossy().replace('\\', "/"));
                (path, file)
            })
            .collect();
        recorded.sort();
        // What a path resolves to is the same for every section of it.
        let mut resolved: HashMap<String, Option<String>> = HashMap::new();
        for (path, file) in recorded {
            let (bytes, sections) = read(&profile.id, &file)?;
            let id = *next_input;
            *next_input += 1;
            scratch
                .add_coverage_input(
                    id,
                    profile_number,
                    &path,
                    &format!("sha256:{:x}", Sha256::digest(&bytes)),
                )
                .map_err(storage)?;
            let mut seq = 0;
            for section in sections {
                let file = resolved
                    .entry(section.path.clone())
                    .or_insert_with(|| resolve(&section.path, root, &directories))
                    .clone();
                for record in section.records {
                    scratch
                        .add_coverage_record(&CoverageRecord {
                            profile: profile_number,
                            file: file.clone(),
                            line: record.line,
                            branch: record.branch.map(|branch| CoverageBranch {
                                block: branch.block,
                                location: branch.location,
                                name: branch.name,
                                unreachable: branch.unreachable,
                            }),
                            hit: record.hit,
                            input: id,
                            seq,
                        })
                        .map_err(storage)?;
                    seq += 1;
                }
            }
        }
        Ok(())
    }

    /// The inputs with the number of their records that are on no line of an
    /// analyzed file; after the last file is stored. `profiles` are the profiles' ids.
    pub(crate) fn inputs(
        &self,
        scratch: &Scratch,
        profiles: &[String],
    ) -> Result<Vec<EvidenceInput>, AnalyzeError> {
        scratch
            .coverage_inputs()?
            .into_iter()
            .map(|input| {
                Ok(EvidenceInput {
                    id: input.id,
                    kind: EvidenceKind::Coverage,
                    build_profile_id: profiles.get(input.profile as usize).cloned().ok_or_else(
                        || AnalyzeError::Scratch("an evidence input of no profile".into()),
                    )?,
                    path: input.path,
                    sha256: input.sha256,
                    tool: None,
                    tool_version: None,
                    standard: None,
                    run: None,
                    other_kinds: None,
                    unmatched: input.unmatched,
                })
            })
            .collect()
    }

    /// Give the file and its functions their coverage values in each profile they
    /// have an E in. `root` is the analysis root.
    pub(crate) fn add_values(
        &self,
        scratch: &Scratch,
        profiles: &[String],
        root: Option<&Path>,
        file: &mut FileSnapshot,
    ) -> Result<(), AnalyzeError> {
        let mut lines = None;
        for (number, profile) in profiles.iter().enumerate() {
            let configured = self.configured.get(number).copied().unwrap_or(false);
            let records = match root {
                Some(root) if configured => {
                    let lines = match lines {
                        Some(lines) => lines,
                        None => *lines.insert(line_count(&root.join(&file.path))?),
                    };
                    let number = u32::try_from(number).expect("fewer than 2^32 profiles");
                    scratch.coverage_records_of(number, &file.path, lines)?
                }
                _ => Vec::new(),
            };
            let records = Records::of(&records);
            // The file's values go with its `FUNCTION_COUNT` in E.
            if let Some(effective) = function_count_e(&file.values, profile) {
                let id = file
                    .values
                    .iter()
                    .find(|value| value.entity_kind == EntityKind::File)
                    .map(|value| value.entity_id.clone())
                    .expect("a value of the file exists");
                let made =
                    records.values(EntityKind::File, &id, profile, effective, 1..=u32::MAX)?;
                file.values.extend(made);
            }
            for function in &mut file.functions {
                let Some(effective) = function
                    .values
                    .iter()
                    .find(|value| {
                        value.metric_id == "E_COMPLEXITY"
                            && value.build_profile_id.as_deref() == Some(profile)
                    })
                    .map(|value| (value.availability, value.unavailable_reason))
                else {
                    continue;
                };
                let range = function.source_range;
                let made = records.values(
                    EntityKind::Function,
                    &function.id,
                    profile,
                    effective,
                    range.start[0]..=range.end[0],
                )?;
                function.values.extend(made);
            }
        }
        Ok(())
    }
}

/// Whether something ran, and the inputs that say so.
#[derive(Default)]
struct Point {
    hit: bool,
    excluded: bool,
    inputs: BTreeSet<u32>,
}

/// The records of one file in one profile, the same line and the same branch of
/// the inputs added up.
#[derive(Default)]
struct Records {
    lines: BTreeMap<u32, Point>,
    /// By (line, block, location, branch).
    branches: BTreeMap<(u32, u32, Option<u32>, String), Point>,
}

impl Records {
    fn of(records: &[CoverageRecord]) -> Self {
        let mut made = Self::default();
        for record in records {
            let point = match &record.branch {
                None => made.lines.entry(record.line).or_default(),
                Some(branch) => {
                    let point = made
                        .branches
                        .entry((
                            record.line,
                            branch.block,
                            branch.location,
                            branch.name.clone(),
                        ))
                        .or_default();
                    point.excluded |= branch.unreachable;
                    point
                }
            };
            point.hit |= record.hit;
            point.inputs.insert(record.input);
        }
        made
    }

    /// The two values of the entity whose lines are `range`. `effective` is the
    /// availability of its E in the profile.
    fn values(
        &self,
        kind: EntityKind,
        id: &str,
        profile: &str,
        effective: (Availability, Option<UnavailableReason>),
        range: std::ops::RangeInclusive<u32>,
    ) -> Result<[MetricValue; 2], AnalyzeError> {
        let make =
            |metric, reading| build_metric(metric, Scope::Ext, kind, id, Some(profile), reading);
        // Not compiled in the profile, or its E is not known: the coverage says
        // the same, and no record is evidence of it.
        if let (availability, Some(reason)) = effective
            && availability != Availability::Available
        {
            let reading = || Reading::unavailable(availability, reason);
            return Ok([make(LINES, reading())?, make(BRANCHES, reading())?]);
        }
        let missing = || {
            Reading::unavailable(
                Availability::NotAvailable,
                UnavailableReason::MissingEvidence,
            )
        };
        let lines: Vec<&Point> = self.lines.range(range.clone()).map(|(_, p)| p).collect();
        // With no line, what ran cannot be told from what was not measured.
        if lines.is_empty() {
            return Ok([make(LINES, missing())?, make(BRANCHES, missing())?]);
        }
        let first = (*range.start(), 0, None, String::new());
        let branches: Vec<&Point> = self
            .branches
            .range(first..)
            .take_while(|((line, ..), _)| range.contains(line))
            .map(|(_, point)| point)
            .filter(|point| !point.excluded)
            .collect();
        let branches = if !branches.is_empty() {
            measured(make(BRANCHES, ratio(&branches))?, &branches)
        } else if self.branches.is_empty() {
            // A file with no `BRDA` at all may come from a run that writes none.
            make(BRANCHES, missing())?
        } else {
            make(BRANCHES, Reading::empty())?
        };
        Ok([measured(make(LINES, ratio(&lines))?, &lines), branches])
    }
}

fn ratio(points: &[&Point]) -> Reading {
    let numerator = points.iter().filter(|point| point.hit).count() as i64;
    let denominator = points.len() as i64;
    let value = Number::from_f64(numerator as f64 / denominator as f64)
        .expect("a ratio of a set that is not empty");
    Reading {
        numerator: Some(numerator),
        denominator: Some(denominator),
        ..Reading::available(value)
    }
}

fn measured(mut value: MetricValue, points: &[&Point]) -> MetricValue {
    value.measured = true;
    value.evidence_inputs = points
        .iter()
        .flat_map(|point| point.inputs.iter().copied())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    value
}

fn line_count(file: &Path) -> Result<u32, AnalyzeError> {
    let bytes = std::fs::read(file)
        .map_err(|err| AnalyzeError::Analysis(format!("{}: {err}", file.display())))?;
    let ended = bytes.iter().filter(|&&byte| byte == b'\n').count();
    let open = bytes.last().is_some_and(|&byte| byte != b'\n');
    Ok(u32::try_from(ended + usize::from(open)).unwrap_or(u32::MAX))
}

fn read(profile: &str, file: &Path) -> Result<(Vec<u8>, Vec<Section>), Failure> {
    let bytes = std::fs::read(file).map_err(|err| {
        invalid(
            profile,
            file,
            None,
            format!("cannot read {}: {err}", file.display()),
        )
    })?;
    let text = std::str::from_utf8(&bytes).map_err(|_| {
        invalid(
            profile,
            file,
            None,
            format!("{} is not UTF-8 text", file.display()),
        )
    })?;
    let sections = lcm_evidence::parse_lcov(text).map_err(
        |LcovError {
             line_number,
             message,
         }| {
            invalid(
                profile,
                file,
                Some(line_number),
                format!("{}:{line_number}: {message}", file.display()),
            )
        },
    )?;
    Ok((bytes, sections))
}
