//! ADR-068: interrupt handlers. A function is one in a profile when Clang
//! accepted an interrupt handler attribute for the profile's target or its
//! Clang name matches an `isr_names` pattern; every such reason is recorded
//! as evidence.

use std::collections::BTreeSet;

use lcm_core::{
    Availability, EntityKind, FunctionSnapshot, IsrEvidence, IsrEvidenceKind, MetricValue, Scope,
    UnavailableReason,
};

use lcm_cpp_bridge::Interrupt;

use crate::analyze::{AnalyzeError, build_metric};
use crate::config::NamePattern;
use crate::source_metrics::Reading;

/// What a profile says about a function being a handler, whatever its E
/// (ADR-068 supplement).
pub(crate) enum Judgement<'a> {
    /// The profile compiled no definition of it.
    None,
    /// ADR-024: the units of the profile that read its header disagree, or
    /// ADR-083: the times one unit reads it do.
    Dependent(UnavailableReason),
    /// What Clang says about the definition.
    Judged(&'a Interrupt),
}

/// The function's `ISR_COMPLEXITY` in `profile_id`, pushed to `values` after
/// its `E_COMPLEXITY`, and the evidence when it is a handler: a handler's is
/// the reading of its `E_COMPLEXITY`, available or not. `names` are the
/// function's Clang names in the profile.
pub(crate) fn push_complexity(
    values: &mut Vec<MetricValue>,
    evidence: &mut Vec<IsrEvidence>,
    entity_id: &str,
    profile_id: &str,
    judgement: Judgement,
    names: &[&str],
    patterns: &BTreeSet<NamePattern>,
) -> Result<(), AnalyzeError> {
    let e = values
        .iter()
        .find(|value| {
            value.metric_id == "E_COMPLEXITY"
                && value.build_profile_id.as_deref() == Some(profile_id)
        })
        .ok_or_else(|| AnalyzeError::Analysis("ISR_COMPLEXITY without E_COMPLEXITY".into()))?;
    let e = Reading {
        value: e.value.clone(),
        availability: e.availability,
        reason: e.unavailable_reason,
        numerator: e.numerator,
        denominator: e.denominator,
    };
    let reading = match judgement {
        Judgement::None => e,
        Judgement::Dependent(reason) => Reading::unknown(reason),
        Judgement::Judged(interrupt) if interrupt.ignored_attribute => {
            Reading::unknown(UnavailableReason::UnsupportedLanguageExtension)
        }
        Judgement::Judged(interrupt) => {
            let found: BTreeSet<IsrEvidence> = interrupt
                .attributes
                .iter()
                .map(|detail| (IsrEvidenceKind::Attribute, detail.clone()))
                .chain(
                    patterns
                        .iter()
                        .filter(|pattern| names.iter().any(|name| pattern.matches(name)))
                        .map(|pattern| (IsrEvidenceKind::Name, pattern.as_str().to_owned())),
                )
                .map(|(kind, detail)| IsrEvidence {
                    build_profile_id: profile_id.to_owned(),
                    kind,
                    detail,
                })
                .collect();
            if found.is_empty() {
                Reading::unavailable(
                    Availability::NotApplicable,
                    UnavailableReason::NotApplicable,
                )
            } else {
                evidence.extend(found);
                e
            }
        }
    };
    values.push(build_metric(
        "ISR_COMPLEXITY",
        Scope::E,
        EntityKind::Function,
        entity_id,
        Some(profile_id),
        reading,
    )?);
    Ok(())
}

/// `ISR_COUNT` of a file in `profile_id` over its function records, where
/// the profile analyzed or read the file: the handlers among them. Whatever
/// their E, it is unknown only for the reason of a function whose judgement is
/// (an attribute warning, units that disagree) or whose compilation is
/// (`unmatched_function`, as for `FUNCTION_COUNT`).
pub(crate) fn count(
    profile_id: &str,
    functions: &[FunctionSnapshot],
) -> Result<Reading, AnalyzeError> {
    let mut handlers = 0;
    for function in functions {
        if function
            .isr_evidence
            .iter()
            .any(|evidence| evidence.build_profile_id == profile_id)
        {
            handlers += 1;
            continue;
        }
        // A record of another profile only (ADR-016) has no value here.
        let Some(judged) = function.values.iter().find(|value| {
            value.metric_id == "ISR_COMPLEXITY"
                && value.build_profile_id.as_deref() == Some(profile_id)
        }) else {
            continue;
        };
        match (judged.availability, judged.unavailable_reason) {
            (Availability::NotApplicable, _)
            | (Availability::NotAvailable, Some(UnavailableReason::MissingBuildProfile)) => {}
            (
                Availability::Unknown,
                Some(
                    reason @ (UnavailableReason::UnsupportedLanguageExtension
                    | UnavailableReason::TranslationUnitDependent
                    | UnavailableReason::InclusionDependent
                    | UnavailableReason::UnmatchedFunction),
                ),
            ) => return Ok(Reading::unknown(reason)),
            other => {
                return Err(AnalyzeError::Analysis(format!(
                    "a function's ISR judgement is {other:?}"
                )));
            }
        }
    }
    Ok(Reading::available(handlers.into()))
}
