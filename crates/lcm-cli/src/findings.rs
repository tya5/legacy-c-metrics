//! ADR-069: the findings of the rules (`lcm:banned-api` and the Clang
//! warnings of the set) of each file, per profile. A finding names its
//! containing function by ID, known once the file is stored, and a header's
//! findings come from every unit that read it (ADR-024), so they are written
//! once every unit has been analyzed. Whether a file was checked follows its
//! `FUNCTION_COUNT` in E; a file that was not is never read as having none.
//! What the units observed is in the work tables (ADR-072): the ledger keeps
//! the rules and the decision of which findings count.

use std::collections::BTreeMap;

use lcm_core::{
    Availability, FindingRecord, FindingSeverity, FindingsAvailability, MetricValue, RuleRef,
    RuleStandard, Suppression, UnavailableReason,
};
use lcm_cpp_bridge::ProfileResult;
use lcm_storage::{FindingRow, Scratch};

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

/// A rule as `lcm.toml` writes it, `standard:rule_id`: the standard and the rule's
/// ID. A rule of `lcm` or `clang` must be registered; the standard of an imported tool
/// (ADR-076) is a name (`config::standard_name`) with any rule ID, which is checked
/// against the analysis, or the snapshot, that the rule is used with.
pub(crate) fn parse_rule(text: &str) -> Result<(RuleStandard, String), String> {
    let (standard, rule_id) = text
        .split_once(':')
        .ok_or_else(|| "must be `standard:rule_id`, for example `lcm:banned-api`".to_owned())?;
    let (standard, known) = match standard {
        "lcm" => (RuleStandard::lcm(), rule_id == BANNED_API),
        "clang" => (RuleStandard::clang(), CLANG_RULES.contains(&rule_id)),
        named => {
            crate::config::standard_name(named).map_err(|_| {
                format!(
                    "the standard `{named}` is not `lcm`, `clang` or the name of an imported standard"
                )
            })?;
            (RuleStandard::named(named), !rule_id.is_empty())
        }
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

/// The code the work tables hold a rule's standard as.
fn standard_code(standard: &RuleStandard) -> u8 {
    match standard.as_str() {
        "lcm" => 0,
        _ => 1,
    }
}

/// The standard a code of [`standard_code`] stands for.
fn standard_of(code: u8) -> Result<RuleStandard, AnalyzeError> {
    match code {
        0 => Ok(RuleStandard::lcm()),
        1 => Ok(RuleStandard::clang()),
        _ => Err(AnalyzeError::Analysis(
            "the work tables hold an unknown rule standard".into(),
        )),
    }
}

/// The findings the units of each profile observed in the analyzed files,
/// whose observations are in the work tables.
pub(crate) struct FindingLedger {
    profiles: Vec<String>,
    rules: Rules,
    /// The Clang version the findings of the `clang` rules come from.
    clang_version: String,
}

/// The findings and what was checked of one stored file.
pub(crate) struct FileFindings {
    pub(crate) ordinal: usize,
    pub(crate) findings: Vec<FindingRecord>,
    pub(crate) availability: Vec<FindingsAvailability>,
}

impl FindingLedger {
    pub(crate) fn new(profiles: Vec<String>, rules: Rules) -> Self {
        Self {
            profiles,
            rules,
            clang_version: String::new(),
        }
    }

    /// The findings one unit of profile number `profile` observed. `files` are
    /// its analyzed files as ledger numbers (its own file, then its headers;
    /// `None`: excluded, ADR-023).
    pub(crate) fn observe_unit(
        &mut self,
        scratch: &Scratch,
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
        let profile = u32::try_from(profile).expect("fewer than 2^32 profiles");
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
                                standard: RuleStandard::lcm(),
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
                            standard: RuleStandard::clang(),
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
            let rows: Option<Vec<FindingRow>> = found.map(|found| {
                found
                    .into_iter()
                    .map(|(found, count)| FindingRow {
                        standard: standard_code(&found.standard),
                        rule_id: found.rule_id,
                        position: found.position,
                        macro_name: found.macro_name,
                        function: found.function.map(|key| key.encode()),
                        message: found.message,
                        count: i64::try_from(count).expect("a count fits in 63 bits"),
                    })
                    .collect()
            });
            scratch.finding_observe(profile, file, at == 0, rows.as_deref())?;
        }
        if count != files.len() {
            return Err(AnalyzeError::Analysis(
                "the unit's files and its results differ in number".into(),
            ));
        }
        Ok(())
    }

    /// The file numbered `number` is stored with `values` and the findings of the external
    /// tools' results in it, `imported` (ADR-076): what the tools found is not what `lcm`
    /// examined, so they are kept whether or not the units checked the file.
    pub(crate) fn stored(
        &mut self,
        scratch: &Scratch,
        number: u32,
        values: &[MetricValue],
        clang_version: &str,
        imported: &[FindingRecord],
    ) -> Result<(), AnalyzeError> {
        if self.profiles.is_empty() {
            return Ok(());
        }
        if self.clang_version.is_empty() {
            clang_version.clone_into(&mut self.clang_version);
        }
        // `FUNCTION_COUNT` in E by profile number.
        let counted: Vec<Option<(Availability, Option<UnavailableReason>)>> = self
            .profiles
            .iter()
            .map(|profile| function_count_e(values, profile))
            .collect();
        let counted =
            serde_json::to_vec(&counted).map_err(|err| AnalyzeError::Analysis(err.to_string()))?;
        let imported =
            serde_json::to_vec(imported).map_err(|err| AnalyzeError::Analysis(err.to_string()))?;
        scratch.finding_store(number, &counted, &imported)?;
        Ok(())
    }

    /// Hand the findings of every stored file to `emit`, one file at a time
    /// (ADR-015: output records are never held); `emit` gives false to stop,
    /// and then this gives `Ok(false)`.
    pub(crate) fn into_values(
        self,
        scratch: &Scratch,
        emit: &mut dyn FnMut(FileFindings) -> bool,
    ) -> Result<bool, AnalyzeError> {
        for file in scratch.finding_stored()? {
            let (ordinal, path) = scratch.stored_file(file)?;
            let counted: Vec<Option<(Availability, Option<UnavailableReason>)>> =
                serde_json::from_slice(&scratch.finding_counted(file)?)
                    .map_err(|err| AnalyzeError::Analysis(err.to_string()))?;
            let mut findings = Vec::new();
            let mut availability = Vec::new();
            for (number, profile) in self.profiles.iter().enumerate() {
                let Some((checked, reason)) = counted[number] else {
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
                let profile_number = u32::try_from(number).expect("fewer than 2^32 profiles");
                let decided = scratch
                    .finding_decided(profile_number, file)?
                    .ok_or_else(|| {
                        AnalyzeError::Analysis(format!(
                            "{path}: FUNCTION_COUNT is known without the findings of a unit"
                        ))
                    })?;
                for found in decided {
                    let function_id = match (&found.row.function, found.function_id) {
                        (None, _) => None,
                        (Some(_), Some(id)) => Some(id),
                        (Some(_), None) => {
                            return Err(AnalyzeError::Analysis(format!(
                                "{path}: a finding names a function that was not stored"
                            )));
                        }
                    };
                    let row = found.row;
                    let standard = standard_of(row.standard)?;
                    let suppression = self.rules.exclusion_of(&standard, &row.rule_id, &path).map(
                        |(index, exclusion)| Suppression {
                            reason: Some(exclusion.reason.clone()),
                            exclusion: Some(
                                u32::try_from(index).expect("fewer than 2^32 exclusions"),
                            ),
                        },
                    );
                    for _ in 0..row.count {
                        findings.push(FindingRecord {
                            build_profile_id: profile.clone(),
                            rule: RuleRef {
                                standard: standard.clone(),
                                edition: if standard == RuleStandard::lcm() {
                                    LCM_EDITION.to_owned()
                                } else {
                                    self.clang_version.clone()
                                },
                                rule_id: row.rule_id.clone(),
                            },
                            severity: FindingSeverity::Warning,
                            path: path.clone(),
                            position: row.position,
                            macro_name: row.macro_name.clone(),
                            function_id: function_id.clone(),
                            message: row.message.clone(),
                            suppression: suppression.clone(),
                            evidence_input: None,
                        });
                    }
                }
            }
            let imported: Vec<FindingRecord> =
                serde_json::from_slice(&scratch.finding_imported(file)?)
                    .map_err(|err| AnalyzeError::Analysis(err.to_string()))?;
            findings.extend(imported);
            // The order SQLite reads them back in (ADR-069).
            findings.sort_by(|a, b| {
                (
                    &a.build_profile_id,
                    a.position,
                    &a.rule.standard,
                    &a.rule.rule_id,
                    &a.message,
                    &a.macro_name,
                    &a.function_id,
                )
                    .cmp(&(
                        &b.build_profile_id,
                        b.position,
                        &b.rule.standard,
                        &b.rule.rule_id,
                        &b.message,
                        &b.macro_name,
                        &b.function_id,
                    ))
            });
            availability.sort_by(|a, b| a.build_profile_id.cmp(&b.build_profile_id));
            if !emit(FileFindings {
                ordinal,
                findings,
                availability,
            }) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}
