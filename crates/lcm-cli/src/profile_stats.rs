//! Cross-profile statistics of one function (`--profile-stats`,
//! catalog §11 "profile statistic", FR-030). They are computed only on explicit
//! request and only over the profiles in which the function is compiled; they
//! never cover a subset of those profiles, and never an estimate.

use lcm_core::{Availability, MetricValue, Scope, UnavailableReason};
use lcm_cpp_bridge::Measurement;

use crate::source_metrics::{self, Reading};

/// The seven statistics of a function, from its `E_COMPLEXITY` and
/// `D_COMPLEXITY` values (one of each per profile, in profile order).
///
/// - A profile where the function is not compiled is left out: E is
///   `not_applicable` (a skipped arm), or the profile's database has no entry
///   for the file (`missing_build_profile`; the database itself says the file is
///   not built in that configuration). None left: all seven are
///   `not_applicable`. A profile that has an entry but whose E is unavailable
///   is not left out.
/// - If E is unavailable in any remaining profile, all seven take the
///   availability and reason of the first such profile.
/// - `D_POSITIVE_COUNT` and `D_NEGATIVE_COUNT` follow the same rule for D. A
///   function without D (an `effective_only` function, ADR-020) has neither.
pub(crate) fn statistics(values: &[MetricValue]) -> Vec<(&'static str, Scope, Reading)> {
    let d: Vec<&MetricValue> = of(values, "D_COMPLEXITY").collect();
    // Each profile's E with its D, when the function has D.
    let set: Vec<(&MetricValue, Option<&MetricValue>)> = of(values, "E_COMPLEXITY")
        .enumerate()
        .map(|(profile, e)| (e, d.get(profile).copied()))
        .filter(|(e, _)| {
            e.availability != Availability::NotApplicable
                && e.unavailable_reason != Some(UnavailableReason::MissingBuildProfile)
        })
        .collect();
    let e_readings: Vec<Reading> = if set.is_empty() {
        (0..5).map(|_| Reading::empty()).collect()
    } else if let Some((e, _)) = set
        .iter()
        .find(|(e, _)| e.availability != Availability::Available)
    {
        (0..5)
            .map(|_| unavailable(e.availability, e.unavailable_reason))
            .collect()
    } else {
        let totals: Vec<i64> = set.iter().map(|(e, _)| number(e)).collect();
        let (max, min) = (totals.iter().max().unwrap(), totals.iter().min().unwrap());
        let measurements: Vec<Measurement> = totals
            .iter()
            .map(|&value| Measurement::Available { value })
            .collect();
        let mut distinct = totals.clone();
        distinct.sort_unstable();
        distinct.dedup();
        vec![
            Reading::available((*max).into()),
            Reading::available((*min).into()),
            source_metrics::average(&measurements),
            Reading::available((max - min).into()),
            Reading::available((distinct.len() as i64).into()),
        ]
    };

    let d_counts = |keep: fn(i64) -> bool| -> Reading {
        if set.is_empty() {
            return Reading::empty();
        }
        // E is available in every profile of the set here, or E decided it above.
        if let Some((e, _)) = set
            .iter()
            .find(|(e, _)| e.availability != Availability::Available)
        {
            return unavailable(e.availability, e.unavailable_reason);
        }
        if let Some(d) = set
            .iter()
            .map(|(_, d)| d_of(*d))
            .find(|d| d.availability != Availability::Available)
        {
            return unavailable(d.availability, d.unavailable_reason);
        }
        let count = set.iter().filter(|(_, d)| keep(number(d_of(*d)))).count();
        Reading::available((count as i64).into())
    };

    let mut readings = e_readings.into_iter();
    let mut next = || readings.next().expect("five E statistics");
    let mut statistics = vec![
        ("E_MAX", Scope::E, next()),
        ("E_MIN", Scope::E, next()),
        ("E_AVERAGE", Scope::E, next()),
        ("E_RANGE", Scope::D, next()),
        ("E_CONFIG_COUNT", Scope::D, next()),
    ];
    if !d.is_empty() {
        statistics.push(("D_POSITIVE_COUNT", Scope::D, d_counts(|d| d > 0)));
        statistics.push(("D_NEGATIVE_COUNT", Scope::D, d_counts(|d| d < 0)));
    }
    statistics
}

/// The values of one metric, in profile order.
fn of<'a>(
    values: &'a [MetricValue],
    metric_id: &'static str,
) -> impl Iterator<Item = &'a MetricValue> {
    values.iter().filter(move |v| v.metric_id == metric_id)
}

fn unavailable(availability: Availability, reason: Option<UnavailableReason>) -> Reading {
    Reading::unavailable(
        availability,
        reason.unwrap_or(UnavailableReason::NotApplicable),
    )
}

/// The D value of a profile of a function that has D.
fn d_of(d: Option<&MetricValue>) -> &MetricValue {
    d.expect("a function with D has it in every profile")
}

/// The value of an available whole-number metric.
fn number(value: &MetricValue) -> i64 {
    value
        .value
        .as_ref()
        .and_then(|n| n.as_i64())
        .expect("an available E/D value is a whole number")
}

#[cfg(test)]
#[path = "profile_stats_tests.rs"]
mod tests;
