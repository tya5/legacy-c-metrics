//! ADR-074: `STACK_ALLOCATION_ESTIMATE` of each function and profile, from the
//! compiler's `.su` files. Every line is known before the first unit: the lines go
//! to the analysis's work tables, each with the file its path resolves to. When a
//! file is stored, its functions take the lines of that file, and their values are
//! decided then, from the lines, the function's names, its head and its E. Nothing
//! of the functions is kept; after the last file the work tables say how many lines
//! of each input no function took.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use lcm_core::{
    Availability, EntityKind, EvidenceInput, EvidenceKind, FunctionSnapshot, MetricValue, Scope,
    UnavailableReason,
};
use lcm_evidence::{Frame, StackKind, StackReading, SuError};
use lcm_storage::{Scratch, StackLine};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::analyze::{AnalyzeError, build_metric, root_relative};
use crate::compile_commands::{Profile, normalize};
use crate::failure::Failure;
use crate::source_metrics::Reading;

const METRIC: &str = "STACK_ALLOCATION_ESTIMATE";

/// What is known of the profiles' `.su` files besides the work tables.
#[derive(Default)]
pub(crate) struct StackEvidence {
    /// By profile number: the profile has `stack_usage` (even with no `.su`).
    configured: Vec<bool>,
}

fn invalid(profile: &str, path: &Path, line: Option<usize>, message: String) -> Failure {
    Failure::input(
        "invalid_evidence",
        message,
        json!({"build_profile_id": profile, "path": path.to_string_lossy(), "line": line}),
    )
}

fn kind_code(kind: StackKind) -> i64 {
    match kind {
        StackKind::Static => 0,
        StackKind::Dynamic => 1,
        StackKind::DynamicBounded => 2,
    }
}

fn kind_of(code: i64) -> StackKind {
    match code {
        1 => StackKind::Dynamic,
        2 => StackKind::DynamicBounded,
        _ => StackKind::Static,
    }
}

impl StackEvidence {
    /// Read every `*.su` below the `stack_usage` directories of the profile numbered
    /// `number` into `scratch`; the inputs get the IDs from `next_input` on. A file that
    /// cannot be read or has a line that is not a `.su` line is an `invalid_evidence`
    /// input error, naming the file and the line.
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
        self.configured[number] = !profile.stack_usage.is_empty();
        let profile_number = u32::try_from(number).expect("fewer than 2^32 profiles");
        let directories = profile.directories();
        let mut files = BTreeSet::new();
        for directory in &profile.stack_usage {
            let found = lcm_evidence::su_files(directory).map_err(|err| {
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
        // What a path resolves to is the same for every line of it.
        let mut resolved: HashMap<String, Option<String>> = HashMap::new();
        for (path, file) in recorded {
            let (bytes, frames) = read(&profile.id, &file)?;
            let id = *next_input;
            *next_input += 1;
            scratch
                .add_stack_input(
                    id,
                    profile_number,
                    &path,
                    &format!("sha256:{:x}", Sha256::digest(&bytes)),
                )
                .map_err(storage)?;
            for (seq, frame) in frames.into_iter().enumerate() {
                let file = resolved
                    .entry(frame.path.clone())
                    .or_insert_with(|| resolve(&frame.path, root, &directories))
                    .clone();
                scratch
                    .add_stack_line(&StackLine {
                        profile: profile_number,
                        file,
                        function: frame.function,
                        line: frame.line,
                        bytes: frame.bytes,
                        kind: kind_code(frame.kind),
                        input: id,
                        seq: u32::try_from(seq).expect("fewer than 2^32 lines"),
                    })
                    .map_err(storage)?;
            }
        }
        Ok(())
    }

    /// The inputs with the number of their lines that no function took; after
    /// the last file is stored. `profiles` are the profiles' ids.
    pub(crate) fn inputs(
        &self,
        scratch: &Scratch,
        profiles: &[String],
    ) -> Result<Vec<EvidenceInput>, AnalyzeError> {
        scratch
            .stack_inputs()?
            .into_iter()
            .map(|input| {
                Ok(EvidenceInput {
                    id: input.id,
                    kind: EvidenceKind::StackUsage,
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
}

fn read(profile: &str, file: &Path) -> Result<(Vec<u8>, Vec<Frame>), Failure> {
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
    let frames = lcm_evidence::parse(text).map_err(
        |SuError {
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
    Ok((bytes, frames))
}

/// The analyzed file a line's path names, root-relative: the path itself when it is
/// absolute, otherwise the path from each working directory of the profile's compile
/// commands, resolved the way a compile command's file is (`root_relative`). One
/// existing file under the root is a file; none or several is no file.
pub(crate) fn resolve(path: &str, root: &Path, directories: &BTreeSet<PathBuf>) -> Option<String> {
    let path = Path::new(path);
    let candidates: Vec<PathBuf> = if path.is_absolute() {
        vec![path.to_path_buf()]
    } else {
        directories
            .iter()
            .map(|directory| normalize(&directory.join(path)))
            .collect()
    };
    let found: BTreeSet<String> = candidates
        .iter()
        .filter_map(|candidate| root_relative(root, candidate).ok())
        .collect();
    let mut found = found.into_iter();
    match (found.next(), found.next()) {
        (Some(only), None) => Some(only),
        _ => None,
    }
}

/// What the values of a file's functions need of each: its Clang names by profile
/// and its head, the lines from where it starts to where its body's `{` is.
pub(crate) struct StackProbe {
    /// (profile id, name): a header function has several names, a profile
    /// that does not compile it none.
    pub(crate) names: Vec<(String, String)>,
    pub(crate) head: (u32, u32),
}

impl StackEvidence {
    /// Give the functions of the file stored at `path` their
    /// `STACK_ALLOCATION_ESTIMATE` in each profile they have an `E_COMPLEXITY` in.
    /// `probes` are the functions' probes.
    pub(crate) fn add_values(
        &self,
        scratch: &Scratch,
        profiles: &[String],
        path: &str,
        functions: &mut [FunctionSnapshot],
        probes: &[StackProbe],
    ) -> Result<(), AnalyzeError> {
        // Per function and profile number: the lines it took, as (input, line).
        let mut taken: Vec<Vec<Vec<(u32, Frame)>>> = functions
            .iter()
            .map(|_| profiles.iter().map(|_| Vec::new()).collect())
            .collect();
        for (number, profile) in profiles.iter().enumerate() {
            if !self.is_configured(number) {
                continue;
            }
            let profile_number = u32::try_from(number).expect("fewer than 2^32 profiles");
            let lines = scratch.stack_lines_of(profile_number, path)?;
            if lines.is_empty() {
                continue;
            }
            let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
            for (index, probe) in probes.iter().enumerate() {
                for (id, name) in &probe.names {
                    let named = by_name.entry(name).or_default();
                    if id == profile && !named.contains(&index) {
                        named.push(index);
                    }
                }
            }
            for line in lines {
                let named: &[usize] = by_name
                    .get(line.function.as_str())
                    .map_or(&[], Vec::as_slice);
                let heads: Vec<(u32, u32)> = named.iter().map(|&at| probes[at].head).collect();
                let Some(chosen) = lcm_evidence::pick_function(&heads, line.line) else {
                    continue;
                };
                scratch.mark_stack_line(&line)?;
                taken[named[chosen]][number].push((
                    line.input,
                    Frame {
                        path: String::new(),
                        line: line.line,
                        function: line.function,
                        bytes: line.bytes,
                        kind: kind_of(line.kind),
                    },
                ));
            }
        }
        for (function, taken) in functions.iter_mut().zip(&taken) {
            for (number, profile) in profiles.iter().enumerate() {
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
                let made = value(
                    &function.id,
                    profile,
                    effective,
                    !self.is_configured(number),
                    &taken[number],
                )?;
                function.values.push(made);
            }
        }
        Ok(())
    }

    fn is_configured(&self, profile: usize) -> bool {
        self.configured.get(profile).copied().unwrap_or(false)
    }
}

/// Why the lines a function took differ: one input alone, the evidence of one
/// unit that reads the function several times (ADR-083), or the inputs of the
/// units (ADR-074).
fn differing(lines: &[(u32, Frame)]) -> UnavailableReason {
    let mut by_input: BTreeMap<u32, Vec<&Frame>> = BTreeMap::new();
    for (input, frame) in lines {
        by_input.entry(*input).or_default().push(frame);
    }
    let within_one = by_input
        .values()
        .any(|frames| matches!(lcm_evidence::reading(frames), StackReading::Differ));
    if within_one {
        UnavailableReason::InclusionDependent
    } else {
        UnavailableReason::TranslationUnitDependent
    }
}

/// One function's value in one profile. `unconfigured`: the profile has no
/// `stack_usage` at all. `lines` are the lines the function took in the profile,
/// as (input id, line).
fn value(
    id: &str,
    profile: &str,
    effective: (Availability, Option<UnavailableReason>),
    unconfigured: bool,
    lines: &[(u32, Frame)],
) -> Result<MetricValue, AnalyzeError> {
    let make = |reading: Reading| {
        build_metric(
            METRIC,
            Scope::Ext,
            EntityKind::Function,
            id,
            Some(profile),
            reading,
        )
    };
    // The function is not compiled in the profile, or its E is not known: the
    // estimate says the same, and no line is evidence of it.
    if let (availability, Some(reason)) = effective
        && availability != Availability::Available
    {
        return make(Reading::unavailable(availability, reason));
    }
    if unconfigured || lines.is_empty() {
        return make(Reading::unavailable(
            Availability::NotAvailable,
            UnavailableReason::MissingEvidence,
        ));
    }
    let frames: Vec<&Frame> = lines.iter().map(|(_, frame)| frame).collect();
    let reading = match lcm_evidence::reading(&frames) {
        StackReading::Bytes(bytes) => Reading::available(bytes.into()),
        StackReading::Unbounded => Reading::unknown(UnavailableReason::UnboundedDynamicStack),
        StackReading::Differ => Reading::unknown(differing(lines)),
    };
    let mut made = make(reading)?;
    made.estimated = true;
    made.evidence_inputs = lines
        .iter()
        .map(|(input, _)| *input)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    Ok(made)
}
