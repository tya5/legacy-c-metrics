//! ADR-069: the findings of the rules (`lcm:banned-api` and the Clang
//! warnings of the set) of each file, per profile. A finding names its
//! containing function by ID, known once the file is stored, and a header's
//! findings come from every unit that read it (ADR-024), so they are written
//! once every unit has been analyzed. Whether a file was checked follows its
//! `FUNCTION_COUNT` in E; a file that was not is never read as having none.

use std::collections::{BTreeMap, HashMap};

use lcm_core::{
    Availability, FileSnapshot, FindingRecord, FindingSeverity, FindingsAvailability, RuleRef,
    RuleStandard, Suppression, UnavailableReason,
};
use lcm_cpp_bridge::ProfileResult;

use crate::analyze::{AnalyzeError, function_count_e};
use crate::call_graph::{FunctionKey, only_key, unit_functions};
use crate::config::Rules;

/// The `lcm` rule: a call of a function of `[rules] banned_apis`.
const BANNED_API: &str = "banned-api";

/// The edition of the `lcm` rules.
const LCM_EDITION: &str = "1";

/// The Clang warnings the engine enables for every profile (ADR-069); a
/// finding's `rule_id` is its option name.
const CLANG_RULES: [&str; 11] = [
    "-Warray-bounds",
    "-Warray-bounds-pointer-arithmetic",
    "-Wconditional-uninitialized",
    "-Wformat",
    "-Wformat-extra-args",
    "-Wformat-insufficient-args",
    "-Wformat-security",
    "-Wnonnull",
    "-Wnull-dereference",
    "-Wsometimes-uninitialized",
    "-Wuninitialized",
];

/// The name a call is matched to the lists of `lcm.toml` by (ADR-069
/// supplement): `_FORTIFY_SOURCE` headers turn `memcpy` into
/// `__builtin___memcpy_chk`, and `__builtin_memcpy` is `memcpy` too.
pub(crate) fn library_name(callee: &str) -> &str {
    if let Some(name) = callee
        .strip_prefix("__builtin___")
        .and_then(|name| name.strip_suffix("_chk"))
    {
        return name;
    }
    callee.strip_prefix("__builtin_").unwrap_or(callee)
}

/// A rule as `lcm.toml` writes it, `standard:rule_id`: the standard and the
/// rule's ID, if the rule is registered.
pub(crate) fn parse_rule(text: &str) -> Result<(RuleStandard, String), String> {
    let (standard, rule_id) = text
        .split_once(':')
        .ok_or_else(|| "must be `standard:rule_id`, for example `lcm:banned-api`".to_owned())?;
    let (standard, known) = match standard {
        "lcm" => (RuleStandard::Lcm, rule_id == BANNED_API),
        "clang" => (RuleStandard::Clang, CLANG_RULES.contains(&rule_id)),
        _ => return Err(format!("the standard `{standard}` is not `lcm` or `clang`")),
    };
    if known {
        Ok((standard, rule_id.to_owned()))
    } else {
        Err(format!("`{rule_id}` is not a rule of the standard"))
    }
}

/// A finding as a unit reports it, before its function has an ID.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Found {
    standard: RuleStandard,
    rule_id: String,
    position: [u32; 2],
    macro_name: Option<String>,
    function: Option<FunctionKey>,
    message: String,
}

/// What one unit observed of one file: each finding with the number of its
/// occurrences (two calls of one macro expansion are two findings). `None`
/// when an error withheld the unit's E.
struct View(Option<BTreeMap<Found, usize>>);

/// One file in one profile: as its own unit observed it, and as each unit
/// that read it as a header did. A file that is a unit of the profile takes
/// its findings from that unit only (ADR-024).
#[derive(Default)]
struct FileViews {
    own: Option<View>,
    read: Vec<View>,
}

impl FileViews {
    /// The findings of the file, when every deciding unit has some: a finding
    /// that several units report is one, whatever its count in each.
    fn decided(&self) -> Option<BTreeMap<Found, usize>> {
        let views: &[View] = match &self.own {
            Some(own) => std::slice::from_ref(own),
            None => &self.read,
        };
        let mut merged: BTreeMap<Found, usize> = BTreeMap::new();
        for view in views {
            for (found, &count) in view.0.as_ref()? {
                let seen = merged.entry(found.clone()).or_default();
                *seen = (*seen).max(count);
            }
        }
        Some(merged)
    }
}

/// A stored file.
struct Stored {
    ordinal: usize,
    path: String,
    file: u32,
    /// `FUNCTION_COUNT` in E by profile number.
    counted: Vec<Option<(Availability, Option<UnavailableReason>)>>,
    /// The IDs of the file's functions.
    ids: HashMap<FunctionKey, String>,
}

/// The findings the units of each profile observed in the analyzed files.
pub(crate) struct FindingLedger {
    profiles: Vec<String>,
    rules: Rules,
    /// The Clang version the findings of the `clang` rules come from.
    clang_version: String,
    /// By profile, then by file ledger number.
    files: Vec<HashMap<u32, FileViews>>,
    stored: Vec<Stored>,
}

/// The findings and what was checked of one stored file.
pub(crate) struct FileFindings {
    pub(crate) ordinal: usize,
    pub(crate) findings: Vec<FindingRecord>,
    pub(crate) availability: Vec<FindingsAvailability>,
}

impl FindingLedger {
    pub(crate) fn new(profiles: Vec<String>, rules: Rules) -> Self {
        let count = profiles.len();
        Self {
            profiles,
            rules,
            clang_version: String::new(),
            files: (0..count).map(|_| HashMap::new()).collect(),
            stored: Vec::new(),
        }
    }

    /// The findings one unit of profile number `profile` observed. `files` are
    /// its analyzed files as ledger numbers (its own file, then its headers;
    /// `None`: excluded, ADR-023).
    pub(crate) fn observe_unit(
        &mut self,
        profile: usize,
        files: &[Option<u32>],
        result: &ProfileResult,
    ) -> Result<(), AnalyzeError> {
        let unit_files = std::iter::once((
            &result.functions,
            &result.effective_only,
            result.findings.as_ref(),
            true,
        ))
        .chain(result.headers.iter().map(|header| {
            (
                &header.functions,
                &header.effective_only,
                header.findings.as_ref(),
                false,
            )
        }));
        let mut count = 0;
        for (at, (functions, effective_only, clang, main)) in unit_files.enumerate() {
            count += 1;
            // The findings of an excluded file are not recorded.
            let Some(Some(file)) = files.get(at).copied() else {
                continue;
            };
            let found = clang
                .map(|clang| {
                    let mut found: BTreeMap<Found, usize> = BTreeMap::new();
                    for (key, _, calls) in unit_functions(functions, effective_only, main) {
                        for site in calls.sites.iter().filter(|site| {
                            self.rules.banned_apis.contains(library_name(&site.name))
                        }) {
                            let banned = Found {
                                standard: RuleStandard::Lcm,
                                rule_id: BANNED_API.to_owned(),
                                position: site.position,
                                macro_name: site.macro_name.clone(),
                                function: Some(key.clone()),
                                message: format!(
                                    "call of the banned API `{}`",
                                    library_name(&site.name)
                                ),
                            };
                            *found.entry(banned).or_default() += 1;
                        }
                    }
                    for finding in clang {
                        if !CLANG_RULES.contains(&finding.option.as_str()) {
                            return Err(AnalyzeError::Analysis(format!(
                                "the engine reported the unknown rule {}",
                                finding.option
                            )));
                        }
                        let function = match finding.function {
                            None => None,
                            Some(record) if record.file as usize != at => {
                                return Err(AnalyzeError::Analysis(
                                    "a finding names a function of another file".into(),
                                ));
                            }
                            Some(record) if record.effective_only => {
                                let function =
                                    effective_only.get(record.index as usize).ok_or_else(|| {
                                        AnalyzeError::Analysis(
                                            "a finding names no effective_only function".into(),
                                        )
                                    })?;
                                Some(only_key(function, record.index as usize, main))
                            }
                            Some(record) => Some(FunctionKey::Source(record.index)),
                        };
                        let found_here = Found {
                            standard: RuleStandard::Clang,
                            rule_id: finding.option.clone(),
                            position: finding.position,
                            macro_name: finding.macro_name.clone(),
                            function,
                            message: finding.message.clone(),
                        };
                        found.insert(found_here, 1);
                    }
                    Ok(found)
                })
                .transpose()?;
            let view = View(found);
            let entry = self.files[profile].entry(file).or_default();
            if at == 0 {
                entry.own = Some(view);
            } else {
                entry.read.push(view);
            }
        }
        if count != files.len() {
            return Err(AnalyzeError::Analysis(
                "the unit's files and its results differ in number".into(),
            ));
        }
        Ok(())
    }

    /// The file numbered `number` is stored as the `ordinal`th; its functions'
    /// keys are `keys`.
    pub(crate) fn stored(
        &mut self,
        ordinal: usize,
        number: u32,
        file: &FileSnapshot,
        keys: &[FunctionKey],
        clang_version: &str,
    ) {
        if self.profiles.is_empty() {
            return;
        }
        if self.clang_version.is_empty() {
            clang_version.clone_into(&mut self.clang_version);
        }
        let counted = self
            .profiles
            .iter()
            .map(|profile| function_count_e(&file.values, profile))
            .collect();
        self.stored.push(Stored {
            ordinal,
            path: file.path.clone(),
            file: number,
            counted,
            ids: keys
                .iter()
                .cloned()
                .zip(file.functions.iter().map(|function| function.id.clone()))
                .collect(),
        });
    }

    /// Hand the findings of every stored file to `emit`, one file at a time
    /// (ADR-015: output records are never held); `emit` gives false to stop,
    /// and then this gives `Ok(false)`.
    pub(crate) fn into_values(
        self,
        emit: &mut dyn FnMut(FileFindings) -> bool,
    ) -> Result<bool, AnalyzeError> {
        for stored in &self.stored {
            let mut findings = Vec::new();
            let mut availability = Vec::new();
            for (number, profile) in self.profiles.iter().enumerate() {
                let Some((checked, reason)) = stored.counted[number] else {
                    continue;
                };
                availability.push(FindingsAvailability {
                    build_profile_id: profile.clone(),
                    availability: checked,
                    unavailable_reason: reason,
                });
                if checked != Availability::Available {
                    continue;
                }
                let decided = self.files[number]
                    .get(&stored.file)
                    .and_then(FileViews::decided)
                    .ok_or_else(|| {
                        AnalyzeError::Analysis(format!(
                            "{}: FUNCTION_COUNT is known without the findings of a unit",
                            stored.path
                        ))
                    })?;
                for (found, count) in decided {
                    let function_id = match &found.function {
                        None => None,
                        Some(key) => Some(stored.ids.get(key).cloned().ok_or_else(|| {
                            AnalyzeError::Analysis(format!(
                                "{}: a finding names a function that was not stored",
                                stored.path
                            ))
                        })?),
                    };
                    let suppression = self
                        .rules
                        .exclusions
                        .iter()
                        .enumerate()
                        .find(|(_, exclusion)| {
                            exclusion.covers(found.standard, &found.rule_id, &stored.path)
                        })
                        .map(|(index, exclusion)| Suppression {
                            reason: exclusion.reason.clone(),
                            exclusion: u32::try_from(index).expect("fewer than 2^32 exclusions"),
                        });
                    for _ in 0..count {
                        findings.push(FindingRecord {
                            build_profile_id: profile.clone(),
                            rule: RuleRef {
                                standard: found.standard,
                                edition: match found.standard {
                                    RuleStandard::Lcm => LCM_EDITION.to_owned(),
                                    RuleStandard::Clang => self.clang_version.clone(),
                                },
                                rule_id: found.rule_id.clone(),
                            },
                            severity: FindingSeverity::Warning,
                            path: stored.path.clone(),
                            position: found.position,
                            macro_name: found.macro_name.clone(),
                            function_id: function_id.clone(),
                            message: found.message.clone(),
                            suppression: suppression.clone(),
                        });
                    }
                }
            }
            // The order SQLite reads them back in (ADR-069).
            findings.sort_by(|a, b| {
                (
                    &a.build_profile_id,
                    a.position,
                    a.rule.standard,
                    &a.rule.rule_id,
                    &a.message,
                    &a.macro_name,
                    &a.function_id,
                )
                    .cmp(&(
                        &b.build_profile_id,
                        b.position,
                        b.rule.standard,
                        &b.rule.rule_id,
                        &b.message,
                        &b.macro_name,
                        &b.function_id,
                    ))
            });
            availability.sort_by(|a, b| a.build_profile_id.cmp(&b.build_profile_id));
            if !emit(FileFindings {
                ordinal: stored.ordinal,
                findings,
                availability,
            }) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}
