//! Source-only readings that are derived from engine measurements: the file
//! statistics over function values (ADR-004) and the directive ratio. Empty
//! sets and zero denominators are `not_applicable`, never 0 and never unknown
//! (ADR-004, ADR-006).

use lcm_core::{Availability, UnavailableReason};
use lcm_cpp_bridge::Measurement;
use serde_json::Number;

/// What a metric value record states about its measurement.
#[derive(Clone)]
pub(crate) struct Reading {
    pub(crate) value: Option<Number>,
    pub(crate) availability: Availability,
    pub(crate) reason: Option<UnavailableReason>,
    pub(crate) numerator: Option<i64>,
    pub(crate) denominator: Option<i64>,
}

impl From<Measurement> for Reading {
    fn from(measurement: Measurement) -> Self {
        match measurement {
            Measurement::Available { value } => Self::available(value.into()),
            Measurement::Unknown { reason } => Self::unavailable(Availability::Unknown, reason),
        }
    }
}

impl Reading {
    pub(crate) fn available(value: Number) -> Self {
        Self {
            value: Some(value),
            availability: Availability::Available,
            reason: None,
            numerator: None,
            denominator: None,
        }
    }

    /// An aggregate whose input set is not established.
    pub(crate) fn unknown(reason: UnavailableReason) -> Self {
        Self::unavailable(Availability::Unknown, reason)
    }

    pub(crate) fn unavailable(availability: Availability, reason: UnavailableReason) -> Self {
        Self {
            value: None,
            availability,
            reason: Some(reason),
            numerator: None,
            denominator: None,
        }
    }

    pub(crate) fn empty() -> Self {
        Self::unavailable(
            Availability::NotApplicable,
            UnavailableReason::NotApplicable,
        )
    }

    fn real(value: f64) -> Self {
        Self::available(Number::from_f64(value).expect("a finite mean or ratio"))
    }
}

/// The inputs' values, or the reason of the first unknown input in source
/// order: an aggregate over an unproven value is unproven for the same reason.
fn values(inputs: &[Measurement]) -> Result<Vec<i64>, UnavailableReason> {
    inputs
        .iter()
        .map(|input| match input {
            Measurement::Available { value } => Ok(*value),
            Measurement::Unknown { reason } => Err(*reason),
        })
        .collect()
}

fn aggregate(inputs: &[Measurement], over: impl FnOnce(Vec<i64>) -> Reading) -> Reading {
    match values(inputs) {
        Ok(values) => over(values),
        Err(reason) => Reading::unavailable(Availability::Unknown, reason),
    }
}

/// S_TOTAL: a sum, 0 for no functions.
pub(crate) fn total(inputs: &[Measurement]) -> Reading {
    aggregate(inputs, |values| {
        Reading::available(values.iter().sum::<i64>().into())
    })
}

/// S_MAX, MAX_FUNCTION_LOC.
pub(crate) fn maximum(inputs: &[Measurement]) -> Reading {
    aggregate(inputs, |values| match values.into_iter().max() {
        Some(max) => Reading::available(max.into()),
        None => Reading::empty(),
    })
}

/// S_AVERAGE, AVG_FUNCTION_LOC: arithmetic mean in double precision.
pub(crate) fn average(inputs: &[Measurement]) -> Reading {
    aggregate(inputs, |values| {
        if values.is_empty() {
            return Reading::empty();
        }
        Reading::real(values.iter().sum::<i64>() as f64 / values.len() as f64)
    })
}

/// PP_DIRECTIVE_DENSITY and PP_CONDITIONAL_RATIO over the file's SLOC, and
/// STATIC_FUNCTION_RATIO over its functions: the counts are kept for
/// recomputation (catalog §11).
pub(crate) fn ratio(numerator: i64, denominator: i64) -> Reading {
    let mut reading = if denominator == 0 {
        Reading::empty()
    } else {
        Reading::real(numerator as f64 / denominator as f64)
    };
    reading.numerator = Some(numerator);
    reading.denominator = Some(denominator);
    reading
}

/// ADR-052: N * log2(n); none without a vocabulary.
fn halstead(length: i64, vocabulary: i64) -> Option<f64> {
    (vocabulary > 0).then(|| length as f64 * (vocabulary as f64).log2())
}

/// HALSTEAD_VOLUME (ADR-052): the volume of the function's range, known where
/// its S_COMPLEXITY is; the value is not rounded.
pub(crate) fn halstead_volume(length: i64, vocabulary: i64, s_complexity: &Measurement) -> Reading {
    match s_complexity {
        Measurement::Unknown { reason } => Reading::unknown(*reason),
        Measurement::Available { .. } => {
            halstead(length, vocabulary).map_or_else(Reading::empty, Reading::real)
        }
    }
}

/// MAINTAINABILITY_INDEX_V1 (ADR-052) of the volume, S_COMPLEXITY and the SLOC
/// lines of the function's range; the value is not rounded.
pub(crate) fn maintainability_index(
    length: i64,
    vocabulary: i64,
    s_complexity: &Measurement,
    sloc: i64,
) -> Reading {
    match s_complexity {
        Measurement::Unknown { reason } => Reading::unknown(*reason),
        Measurement::Available { value: complexity } => match halstead(length, vocabulary) {
            Some(volume) if volume > 0.0 && sloc > 0 => Reading::real(
                (100.0
                    * (171.0
                        - 5.2 * volume.ln()
                        - 0.23 * *complexity as f64
                        - 16.2 * (sloc as f64).ln())
                    / 171.0)
                    .clamp(0.0, 100.0),
            ),
            _ => Reading::empty(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(values: &[i64]) -> Vec<Measurement> {
        values
            .iter()
            .map(|&value| Measurement::Available { value })
            .collect()
    }

    fn unproven() -> Measurement {
        Measurement::Unknown {
            reason: UnavailableReason::UnprovenSourceStructure,
        }
    }

    fn number(reading: &Reading) -> f64 {
        reading.value.as_ref().unwrap().as_f64().unwrap()
    }

    /// ADR-004 統計: sumは空集合で0、mean/maxは空集合でnull、平均は倍精度。
    #[test]
    fn statistics_over_known_and_empty_inputs() {
        let inputs = known(&[2, 3, 4, 10]);
        assert_eq!(total(&inputs).value, Some(19.into()));
        assert_eq!(maximum(&inputs).value, Some(10.into()));
        assert_eq!(number(&average(&inputs)), 4.75);
        assert_eq!(total(&[]).value, Some(0.into()));
        for empty in [maximum(&[]), average(&[])] {
            assert_eq!(empty.value, None);
            assert_eq!(empty.availability, Availability::NotApplicable);
            assert_eq!(empty.reason, Some(UnavailableReason::NotApplicable));
        }
    }

    /// ADR-004/006: 未確定の入力を飛ばさず、同じ理由のunknownにする。
    #[test]
    fn one_unknown_input_makes_every_aggregate_unknown() {
        let mut inputs = known(&[2, 3]);
        inputs.insert(1, unproven());
        for reading in [total(&inputs), maximum(&inputs), average(&inputs)] {
            assert_eq!(reading.value, None);
            assert_eq!(reading.availability, Availability::Unknown);
            assert_eq!(
                reading.reason,
                Some(UnavailableReason::UnprovenSourceStructure)
            );
        }
    }

    /// ADR-004/カタログ §11: 比率は分子分母を保持し、分母0はnull。
    #[test]
    fn ratio_keeps_its_counts_and_nulls_a_zero_denominator() {
        let quarter = ratio(1, 4);
        assert_eq!(number(&quarter), 0.25);
        assert_eq!((quarter.numerator, quarter.denominator), (Some(1), Some(4)));
        let none = ratio(0, 0);
        assert_eq!(none.value, None);
        assert_eq!(none.availability, Availability::NotApplicable);
        assert_eq!((none.numerator, none.denominator), (Some(0), Some(0)));
    }
}
