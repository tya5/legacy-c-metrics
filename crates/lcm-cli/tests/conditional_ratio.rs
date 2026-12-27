//! PP_CONDITIONAL_RATIO (ADR-047) through `lcm analyze` without a profile. Every
//! value is derived by hand in `tests/fixtures/c/conditional_ratio/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::PathBuf;
use std::process::Command;

use serde_json::{Value, json};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/c")
}

/// file, SLOC lines in an arm, SLOC lines.
const CASES: [(&str, i64, i64); 11] = [
    ("arms.c", 5, 12),
    ("continued.c", 3, 7),
    ("guarded.h", 1, 7),
    ("guarded_if.h", 0, 4),
    ("guard_else.h", 2, 5),
    ("not_guard.h", 1, 3),
    ("tail_after_endif.h", 2, 5),
    ("if0.c", 2, 5),
    ("no_arms.c", 0, 2),
    ("unclosed.c", 1, 3),
    ("comment_only.c", 0, 0),
];

/// ADR-047: the lines of each fixture in an arm, the include guard excepted;
/// the counts are stored with the value (ADR-040) and a file without SLOC has
/// no ratio.
#[test]
fn the_conditional_ratio_counts_the_lines_inside_arms_but_not_the_include_guard() {
    let cache_tree = capture_fixture::Fixture::new();
    let output = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .current_dir(fixtures())
        .args(["analyze", "--cache-dir", cache_tree.0.to_str().unwrap()])
        .args(CASES.map(|(name, ..)| format!("conditional_ratio/{name}")))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
    let files = envelope["result"]["files"].as_array().unwrap();
    assert_eq!(files.len(), CASES.len());
    for (file, (name, numerator, sloc)) in files.iter().zip(CASES) {
        assert_eq!(file["path"], format!("conditional_ratio/{name}"));
        let values: Vec<_> = file["values"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|value| value["metric_id"] == "PP_CONDITIONAL_RATIO")
            .collect();
        assert_eq!(values.len(), 1, "{name}");
        let value = values[0];
        let (number, availability, reason) = if sloc == 0 {
            (Value::Null, "not_applicable", json!("not_applicable"))
        } else {
            (
                json!(numerator as f64 / sloc as f64),
                "available",
                Value::Null,
            )
        };
        assert_eq!(value["value"], number, "{name}");
        assert_eq!(value["availability"], availability, "{name}");
        assert_eq!(value["unavailable_reason"], reason, "{name}");
        assert_eq!(value["scope"], "P", "{name}");
        assert_eq!(value["numerator"], numerator, "{name}");
        assert_eq!(value["denominator"], sloc, "{name}");
    }
}
