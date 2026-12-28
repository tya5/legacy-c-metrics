use lcm_core::{Availability, EntityKind, MetricValue, Scope, UnavailableReason};

use super::statistics;

fn value(id: &str, scope: Scope, cell: Cell) -> MetricValue {
    let (value, availability, reason) = cell;
    MetricValue {
        metric_id: id.into(),
        scope,
        entity_kind: EntityKind::Function,
        entity_id: "f".into(),
        build_profile_id: Some("p".into()),
        value: value.map(Into::into),
        numerator: None,
        denominator: None,
        formula_version: "LCM-BC-v1".into(),
        availability,
        unavailable_reason: reason,
        estimated: false,
        measured: false,
        evidence_inputs: Vec::new(),
    }
}

/// (value, availability, reason) of one E or D cell.
type Cell = (Option<i64>, Availability, Option<UnavailableReason>);

fn known(n: i64) -> Cell {
    (Some(n), Availability::Available, None)
}

fn missing(availability: Availability, reason: UnavailableReason) -> Cell {
    (None, availability, Some(reason))
}

const NOT_APPLICABLE: fn() -> Cell = || {
    missing(
        Availability::NotApplicable,
        UnavailableReason::NotApplicable,
    )
};

/// (name, profiles as (E, D), the seven expected statistics)
type Case = (&'static str, Vec<(Cell, Cell)>, [f64; 7]);

const NO_ENTRY: fn() -> Cell = || {
    missing(
        Availability::NotAvailable,
        UnavailableReason::MissingBuildProfile,
    )
};

/// What each of the seven statistics is: a number, or why it is not.
type Outcome = Result<f64, (Availability, UnavailableReason)>;

fn run(profiles: &[(Cell, Cell)]) -> Vec<(String, Outcome)> {
    let mut values = Vec::new();
    for (e, _) in profiles {
        values.push(value("E_COMPLEXITY", Scope::E, *e));
    }
    for (_, d) in profiles {
        values.push(value("D_COMPLEXITY", Scope::D, *d));
    }
    statistics(&values)
        .into_iter()
        .map(|(id, _, reading)| {
            let outcome = match reading.value {
                Some(number) => Ok(number.as_f64().unwrap()),
                None => Err((reading.availability, reading.reason.unwrap())),
            };
            (id.to_owned(), outcome)
        })
        .collect()
}

/// FR-030 / カタログ §11 (profile statistic): E_MAX, E_MIN, E_AVERAGE, E_RANGE,
/// E_CONFIG_COUNT, D_POSITIVE_COUNT, D_NEGATIVE_COUNT over the profiles in which
/// the function is compiled.
#[test]
fn statistics_cover_exactly_the_profiles_that_compile_the_function() {
    // (profiles as (E, D), expected [max, min, average, range, config count, D>0, D<0])
    let cases: [Case; 5] = [
        // check.c: E 3 and 2, D +1 and 0.
        (
            "two configurations",
            vec![(known(3), known(1)), (known(2), known(0))],
            [3.0, 2.0, 2.5, 1.0, 2.0, 1.0, 0.0],
        ),
        // update.c: both configurations agree.
        (
            "agreeing configurations",
            vec![(known(3), known(-1)), (known(3), known(-1))],
            [3.0, 3.0, 3.0, 0.0, 1.0, 0.0, 2.0],
        ),
        // arms.c: the function is not compiled in the second one.
        (
            "excluded in one",
            vec![(known(2), known(0)), (NOT_APPLICABLE(), NOT_APPLICABLE())],
            [2.0, 2.0, 2.0, 0.0, 1.0, 0.0, 0.0],
        ),
        // A file the second profile's database does not list is not built there.
        (
            "no entry in one",
            vec![(known(3), known(1)), (NO_ENTRY(), NO_ENTRY())],
            [3.0, 3.0, 3.0, 0.0, 1.0, 1.0, 0.0],
        ),
        (
            "three configurations",
            vec![
                (known(1), known(-1)),
                (known(4), known(2)),
                (known(1), known(-1)),
            ],
            [4.0, 1.0, 2.0, 3.0, 2.0, 1.0, 2.0],
        ),
    ];
    for (name, profiles, expected) in cases {
        let actual: Vec<f64> = run(&profiles)
            .into_iter()
            .map(|(id, outcome)| outcome.unwrap_or_else(|why| panic!("{name}: {id}: {why:?}")))
            .collect();
        assert_eq!(actual, expected, "{name}");
    }
}

/// ADR-006: no profile left is not_applicable; an unavailable E in any remaining
/// profile makes all seven unavailable with the first such profile's reason (never a
/// subset); D follows the same rule on its own.
#[test]
fn unavailable_inputs_are_never_averaged_over() {
    use Availability::{NotApplicable, NotAvailable, Unknown};
    use UnavailableReason as R;
    let header = missing(NotAvailable, R::MissingHeader);
    let all_none = |e: Vec<(Cell, Cell)>, expected: (Availability, R)| {
        for (id, outcome) in run(&e) {
            assert_eq!(outcome, Err(expected), "{id}");
        }
    };
    all_none(
        vec![(NOT_APPLICABLE(), NOT_APPLICABLE())],
        (NotApplicable, R::NotApplicable),
    );
    // No database lists the file: nothing is built, so nothing to span.
    all_none(
        vec![(NO_ENTRY(), NO_ENTRY()), (NO_ENTRY(), NO_ENTRY())],
        (NotApplicable, R::NotApplicable),
    );
    // A profile with an entry that failed still decides, whatever the others say.
    all_none(
        vec![
            (NO_ENTRY(), NO_ENTRY()),
            (header, header),
            (known(2), known(0)),
        ],
        (NotAvailable, R::MissingHeader),
    );
    all_none(
        vec![
            (known(3), known(1)),
            (header, header),
            (missing(Unknown, R::UnmatchedFunction), header),
        ],
        (NotAvailable, R::MissingHeader),
    );
    all_none(
        vec![
            (missing(Unknown, R::UnmatchedFunction), header),
            (header, header),
        ],
        (Unknown, R::UnmatchedFunction),
    );

    // E is known everywhere but S was unproven in one: D, and only D, is unknown.
    let unproven = missing(Unknown, R::UnprovenSourceStructure);
    let results = run(&[(known(3), known(1)), (known(2), unproven)]);
    for (id, outcome) in &results[..5] {
        assert!(outcome.is_ok(), "{id}");
    }
    for (id, outcome) in &results[5..] {
        assert_eq!(*outcome, Err((Unknown, R::UnprovenSourceStructure)), "{id}");
    }
}
