//! ADR-085: the file-scope variables defined in one file, with what each
//! profile says of them. Their values are known once every unit has been
//! analyzed ([`crate::symbol_deps`]).

use std::collections::{BTreeMap, BTreeSet};

use lcm_core::{
    Availability, Diagnostic, SourceRange, UnavailableReason, VariableProfile, VariableSnapshot,
};
use lcm_cpp_bridge::VariableDefinition;
use serde::{Deserialize, Serialize};

use crate::analyze::{
    AnalyzeError, Built, Dependent, ProfileRun, RECEIVED, UnitPaths, dependent, json_id,
    profile_unavailable, withheld,
};
use crate::fingerprints::combined;
use crate::headers::{Agreement, Verdict};

/// What the units of one profile gave one variable defined in a header.
#[derive(Default)]
pub(crate) struct VariableUse {
    /// The first unit's.
    pub(crate) position: [u32; 2],
    pub(crate) internal: Agreement<bool>,
    is_const: Agreement<bool>,
    is_volatile: Agreement<bool>,
    kept: Agreement<bool>,
    /// ADR-095: the first by bytes of the macros that make its name.
    macro_name: Option<String>,
    /// ADR-119: the distinct fingerprints the units gave it.
    compiled: BTreeSet<String>,
}

impl VariableUse {
    /// The unit with input ordinal `ordinal` gave `variable`.
    pub(crate) fn observe(
        uses: &mut BTreeMap<String, Self>,
        ordinal: usize,
        variable: &VariableDefinition,
    ) {
        let found = uses.entry(variable.name.clone()).or_insert_with(|| Self {
            position: variable.position,
            ..Self::default()
        });
        found.internal.value(ordinal, variable.internal_linkage);
        found.is_const.value(ordinal, variable.is_const);
        found.is_volatile.value(ordinal, variable.is_volatile);
        found.kept.value(ordinal, variable.kept);
        found.macro_name = found
            .macro_name
            .take()
            .into_iter()
            .chain(variable.macro_name.clone())
            .min();
        found.compiled.extend(variable.compiled.iter().cloned());
    }
}

/// What a profile's values of a variable are decided with, besides its uses.
#[derive(Clone, Copy, Serialize, Deserialize)]
pub(crate) enum VariableState {
    /// The profile has no definition of it.
    Undefined(Availability, UnavailableReason),
    /// Whether the definition has internal linkage; `None`: the units that
    /// read the header differ.
    Defined { internal: Option<bool> },
}

/// The variables defined in the file in some profile, by position, then name,
/// each with its state in every profile (as `runs`).
pub(crate) fn variables(
    relative: &str,
    runs: &[ProfileRun],
    units: &UnitPaths,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Vec<(VariableSnapshot, Vec<VariableState>)>, AnalyzeError> {
    // By name: the position in the first profile, and by profile.
    let mut found: BTreeMap<String, ([u32; 2], Vec<Option<VariableProfile>>)> = BTreeMap::new();
    let mut add = |at: usize, name: &str, position, profile| {
        found
            .entry(name.to_owned())
            .or_insert_with(|| (position, vec![None; runs.len()]))
            .1[at] = Some(profile);
    };
    for (at, run) in runs.iter().enumerate() {
        match &run.built {
            Built::Missing => {}
            Built::Unit { profile, .. } => {
                if withheld(profile).is_some() {
                    continue;
                }
                for one in profile.variable_definitions.as_ref().expect(RECEIVED) {
                    add(
                        at,
                        &one.name,
                        one.position,
                        VariableProfile {
                            build_profile_id: run.id.to_owned(),
                            internal_linkage: Some(one.internal_linkage),
                            is_const: Some(one.is_const),
                            is_volatile: Some(one.is_volatile),
                            kept: Some(one.kept),
                            macro_name: one.macro_name.clone(),
                            copied: Some(false),
                            compiled_sha256: Some(combined(
                                &one.compiled.iter().cloned().collect(),
                            )),
                        },
                    );
                }
            }
            Built::Header(header) => {
                for (name, one) in &header.variable_uses {
                    let mut agreed = |what: &str, agreement: &Agreement<bool>| {
                        let values = match agreement.verdict(None) {
                            Verdict::Agreed(value) => return Some(*value),
                            Verdict::Dependent(values) => values,
                            Verdict::Unavailable(_) | Verdict::NotApplicable => {
                                unreachable!("a unit gave the variable")
                            }
                        };
                        let texts: Vec<(String, Vec<u32>)> = values
                            .iter()
                            .map(|(value, units)| {
                                (format!("{what} {value} of {name}"), units.clone())
                            })
                            .collect();
                        let at = Dependent {
                            path: relative,
                            units,
                            profile_id: run.id,
                            source_range: Some(SourceRange {
                                start: one.position,
                                end: one.position,
                            }),
                        };
                        diagnostics.push(dependent(at, &texts, String::clone));
                        None
                    };
                    let internal_linkage = agreed("internal_linkage", &one.internal);
                    let profile = VariableProfile {
                        build_profile_id: run.id.to_owned(),
                        internal_linkage,
                        is_const: agreed("const", &one.is_const),
                        is_volatile: agreed("volatile", &one.is_volatile),
                        kept: agreed("kept", &one.kept),
                        macro_name: one.macro_name.clone(),
                        copied: internal_linkage
                            .map(|internal| internal && one.internal.given() >= 2),
                        compiled_sha256: header.withheld.is_none().then(|| combined(&one.compiled)),
                    };
                    add(at, name, one.position, profile);
                }
            }
        }
    }
    let mut variables = found
        .into_iter()
        .map(|(name, (position, profiles))| {
            let states = runs
                .iter()
                .zip(&profiles)
                .map(|(run, profile)| match profile {
                    Some(profile) => VariableState::Defined {
                        internal: profile.internal_linkage,
                    },
                    None => {
                        let (availability, reason) = profile_unavailable(run).unwrap_or((
                            Availability::NotApplicable,
                            UnavailableReason::NotApplicable,
                        ));
                        VariableState::Undefined(availability, reason)
                    }
                })
                .collect();
            let snapshot = VariableSnapshot {
                id: json_id(&(relative, &name))?,
                name,
                position,
                profiles: profiles.into_iter().flatten().collect(),
                values: Vec::new(),
            };
            Ok((snapshot, states))
        })
        .collect::<Result<Vec<_>, AnalyzeError>>()?;
    variables.sort_by(|(a, _), (b, _)| (a.position, &a.name).cmp(&(b.position, &b.name)));
    Ok(variables)
}
