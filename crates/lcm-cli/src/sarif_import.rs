//! ADR-076: the findings of external tools, from their SARIF logs. Every result is known
//! before the first unit: the results go to the analysis's work tables, each with the
//! file its path resolves to. When a file is stored, its findings are made then, from the
//! results of that file, the file's lines (the tools count columns in UTF-16 code units
//! or code points, `lcm` in bytes) and its functions. Nothing of the findings is kept
//! here; after the last file the work tables say how many results of each input made no
//! finding.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use lcm_core::{
    EvidenceInput, EvidenceKind, FindingRecord, FindingSeverity, FunctionSnapshot, RuleRef,
    RuleStandard, Suppression,
};
use lcm_evidence::{ColumnKind, Level, Lines, PlacePath, SarifError};
use lcm_storage::{SarifInput, SarifResult, Scratch};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::analyze::{AnalyzeError, root_relative};
use crate::compile_commands::Profile;
use crate::config::Rules;
use crate::failure::Failure;
use crate::stack_usage::resolve;

/// What the findings of an input's results need of it.
struct InputInfo {
    standard: RuleStandard,
    /// `tool.driver.version`.
    edition: String,
    column_kind: ColumnKind,
}

/// What is known of the SARIF inputs besides the work tables.
#[derive(Default)]
pub(crate) struct SarifEvidence {
    /// By profile number: the profile has `sarif` (even with no log).
    configured: Vec<bool>,
    /// By input ID.
    inputs: HashMap<u32, InputInfo>,
    rules: Rules,
}

fn invalid(profile: &str, path: &Path, message: String, error: Option<&SarifError>) -> Failure {
    let position = error.and_then(|error| error.position);
    Failure::input(
        "invalid_evidence",
        message,
        json!({
            "build_profile_id": profile,
            "path": path.to_string_lossy(),
            "line": position.map(|(line, _)| line),
            "column": position.map(|(_, column)| column),
            "at": error.and_then(|error| error.at.as_deref()),
        }),
    )
}

fn level_code(level: Level) -> i64 {
    match level {
        Level::Error => 0,
        Level::Warning => 1,
        Level::Note => 2,
    }
}

fn severity(code: i64) -> FindingSeverity {
    match code {
        0 => FindingSeverity::Error,
        1 => FindingSeverity::Warning,
        _ => FindingSeverity::Note,
    }
}

impl SarifEvidence {
    pub(crate) fn new(profiles: usize, rules: Rules) -> Self {
        Self {
            configured: vec![false; profiles],
            inputs: HashMap::new(),
            rules,
        }
    }

    /// Read every `*.sarif` below the directories of the profile numbered `number`
    /// into `scratch`; the inputs get the IDs from `next_input` on. A file that cannot
    /// be read, is not SARIF 2.1.0 or lacks what ADR-076 needs is an `invalid_evidence`
    /// input error, naming the file and where in it.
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
        self.configured[number] = !profile.sarif.is_empty();
        let profile_number = u32::try_from(number).expect("fewer than 2^32 profiles");
        let directories = profile.directories();
        let mut files: Vec<(String, String, PathBuf)> = Vec::new();
        for (standard, directory) in &profile.sarif {
            let found = lcm_evidence::sarif_files(directory).map_err(|err| {
                invalid(
                    &profile.id,
                    directory,
                    format!("cannot read {}: {err}", directory.display()),
                    None,
                )
            })?;
            for file in found {
                let path = root_relative(root, &file)
                    .unwrap_or_else(|_| file.to_string_lossy().replace('\\', "/"));
                files.push((path, standard.clone(), file));
            }
        }
        // The IDs follow the order of the paths the snapshot records.
        files.sort();
        files.dedup();
        // What a path resolves to is the same for every result of it.
        let mut resolved: HashMap<String, Option<String>> = HashMap::new();
        for (path, standard, file) in files {
            let (sha256, runs) = read(&profile.id, &file)?;
            for (run_number, run) in runs.into_iter().enumerate() {
                let id = *next_input;
                *next_input += 1;
                let standard_name = RuleStandard::named(&standard);
                scratch
                    .add_sarif_input(&SarifInput {
                        id,
                        profile: profile_number,
                        path: path.clone(),
                        sha256: sha256.clone(),
                        standard: standard.clone(),
                        run: u32::try_from(run_number).expect("fewer than 2^32 runs"),
                        tool: run.tool,
                        version: run.version.clone(),
                        other_kinds: run.other_kinds,
                        unplaced: run.unplaced,
                        unmatched: 0,
                    })
                    .map_err(storage)?;
                self.inputs.insert(
                    id,
                    InputInfo {
                        standard: standard_name,
                        edition: run.version,
                        column_kind: run.column_kind,
                    },
                );
                for (seq, item) in run.items.into_iter().enumerate() {
                    let (PlacePath::Absolute(target) | PlacePath::Relative(target)) =
                        item.place.path;
                    let file = resolved
                        .entry(target.clone())
                        .or_insert_with(|| resolve(&target, root, &directories))
                        .clone();
                    scratch
                        .add_sarif_result(&SarifResult {
                            profile: profile_number,
                            file,
                            input: id,
                            seq: u32::try_from(seq).expect("fewer than 2^32 results"),
                            line: item.place.line,
                            column: item.place.column,
                            rule_id: item.rule_id,
                            message: item.message,
                            level: level_code(item.level),
                            suppression: item.suppression,
                        })
                        .map_err(storage)?;
                }
            }
        }
        Ok(())
    }

    /// The inputs with the number of their results that made no finding; after the last
    /// file is stored. `profiles` are the profiles' ids.
    pub(crate) fn inputs(
        &self,
        scratch: &Scratch,
        profiles: &[String],
    ) -> Result<Vec<EvidenceInput>, AnalyzeError> {
        scratch
            .sarif_inputs()?
            .into_iter()
            .map(|input| {
                Ok(EvidenceInput {
                    id: input.id,
                    kind: EvidenceKind::Sarif,
                    build_profile_id: profiles.get(input.profile as usize).cloned().ok_or_else(
                        || AnalyzeError::Scratch("an evidence input of no profile".into()),
                    )?,
                    path: input.path,
                    sha256: input.sha256,
                    tool: Some(input.tool),
                    tool_version: Some(input.version),
                    standard: Some(input.standard),
                    run: Some(input.run),
                    other_kinds: Some(input.other_kinds),
                    unmatched: input.unmatched,
                })
            })
            .collect()
    }
}

/// The SHA-256 of a log and its runs.
fn read(profile: &str, file: &Path) -> Result<(String, Vec<lcm_evidence::Run>), Failure> {
    let bytes = std::fs::read(file).map_err(|err| {
        invalid(
            profile,
            file,
            format!("cannot read {}: {err}", file.display()),
            None,
        )
    })?;
    let text = std::str::from_utf8(&bytes).map_err(|_| {
        invalid(
            profile,
            file,
            format!("{} is not UTF-8 text", file.display()),
            None,
        )
    })?;
    let runs = lcm_evidence::parse_sarif(text).map_err(|error| {
        let place = match (&error.position, &error.at) {
            (Some((line, column)), _) => format!(":{line}:{column}"),
            (None, Some(at)) => format!(" at {at}"),
            (None, None) => String::new(),
        };
        invalid(
            profile,
            file,
            format!("{}{place}: {}", file.display(), error.message),
            Some(&error),
        )
    })?;
    Ok((format!("sha256:{:x}", Sha256::digest(&bytes)), runs))
}

/// What is the same for the results that are one finding: the standard, the place, the rule and the message.
type Identity = (RuleStandard, [u32; 2], String, String);

/// The results of one identity: how many each input has, and what the first has.
struct Group {
    /// The input of the first result (the smallest ID).
    input: u32,
    edition: String,
    level: i64,
    suppression: Option<Option<String>>,
    counts: BTreeMap<u32, usize>,
}

impl SarifEvidence {
    /// The findings of the file stored at `path` with `functions`, in each profile that has
    /// `sarif`; the results of the file they are made of are marked in `scratch`. `root`
    /// is where the file is read from, for its lines.
    pub(crate) fn findings_of(
        &self,
        scratch: &Scratch,
        profiles: &[String],
        root: Option<&Path>,
        path: &str,
        functions: &[FunctionSnapshot],
    ) -> Result<Vec<FindingRecord>, AnalyzeError> {
        let mut made = Vec::new();
        let mut source: Option<Vec<u8>> = None;
        for (number, profile) in profiles.iter().enumerate() {
            if !self.configured.get(number).copied().unwrap_or(false) {
                continue;
            }
            let profile_number = u32::try_from(number).expect("fewer than 2^32 profiles");
            let results = scratch.sarif_results_of(profile_number, path)?;
            if results.is_empty() {
                continue;
            }
            if source.is_none() {
                let file = root.map(|root| root.join(path)).ok_or_else(|| {
                    AnalyzeError::Analysis(format!("{path}: no root to read from"))
                })?;
                source = Some(std::fs::read(&file).map_err(|err| {
                    AnalyzeError::Analysis(format!(
                        "cannot read {} for its lines: {err}",
                        file.display()
                    ))
                })?);
            }
            let lines = Lines::new(source.as_deref().unwrap_or_default());
            let mut groups: BTreeMap<Identity, Group> = BTreeMap::new();
            for result in &results {
                let info = self.inputs.get(&result.input).ok_or_else(|| {
                    AnalyzeError::Scratch("a SARIF result of an unknown input".into())
                })?;
                // A line or column outside the file: the tool saw another version of it.
                let Some(line) = lines.line(result.line) else {
                    continue;
                };
                let Some(column) = lcm_evidence::byte_column(line, result.column, info.column_kind)
                else {
                    continue;
                };
                scratch.mark_sarif_result(result)?;
                let group = groups
                    .entry((
                        info.standard.clone(),
                        [result.line, column],
                        result.rule_id.clone(),
                        result.message.clone(),
                    ))
                    .or_insert_with(|| Group {
                        input: result.input,
                        edition: info.edition.clone(),
                        level: result.level,
                        suppression: result.suppression.clone(),
                        counts: BTreeMap::new(),
                    });
                *group.counts.entry(result.input).or_default() += 1;
            }
            for ((standard, position, rule_id, message), group) in groups {
                let suppression = match self.rules.exclusion_of(&standard, &rule_id, path) {
                    Some((index, exclusion)) => Some(Suppression {
                        reason: Some(exclusion.reason.clone()),
                        exclusion: Some(u32::try_from(index).expect("fewer than 2^32 exclusions")),
                    }),
                    None => group.suppression.map(|justification| Suppression {
                        reason: justification,
                        exclusion: None,
                    }),
                };
                let record = FindingRecord {
                    build_profile_id: profile.clone(),
                    rule: RuleRef {
                        standard,
                        edition: group.edition,
                        rule_id,
                    },
                    severity: severity(group.level),
                    path: path.to_owned(),
                    position,
                    macro_name: None,
                    function_id: containing(functions, profile, position),
                    message,
                    suppression,
                    evidence_input: Some(group.input),
                };
                // One input's own count stays; several inputs agree on the largest.
                let count = group.counts.values().copied().max().unwrap_or(0);
                made.extend(std::iter::repeat_n(record, count));
            }
        }
        Ok(made)
    }
}

/// The function of the profile whose record range holds `position`; the innermost one
/// when several do.
fn containing(functions: &[FunctionSnapshot], profile: &str, position: [u32; 2]) -> Option<String> {
    functions
        .iter()
        .filter(|function| {
            function
                .translation_units
                .iter()
                .any(|units| units.build_profile_id == profile)
                && function.source_range.start <= position
                && position <= function.source_range.end
        })
        .fold(None::<&FunctionSnapshot>, |best, function| match best {
            Some(best) if best.source_range.start >= function.source_range.start => Some(best),
            _ => Some(function),
        })
        .map(|function| function.id.clone())
}
