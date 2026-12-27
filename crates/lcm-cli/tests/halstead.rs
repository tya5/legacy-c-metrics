//! ADR-052: HALSTEAD_VOLUME (S) and MAINTAINABILITY_INDEX (C) per function.
//! N, n, BC and SLOC are hand-derived in `tests/fixtures/c/halstead/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c")
}

fn analyze(root: &Path, file: &str) -> Value {
    let cache_tree = capture_fixture::Fixture::new();
    let output = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .current_dir(root)
        .args(["analyze", "--cache-dir", cache_tree.0.to_str().unwrap()])
        .arg(file)
        .output()
        .unwrap();
    serde_json::from_slice(&output.stdout).unwrap()
}

fn metric<'a>(function: &'a Value, id: &str) -> &'a Value {
    let mut found = function["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|value| value["metric_id"] == id);
    let value = found.next().expect("missing metric");
    assert!(found.next().is_none(), "duplicate {id}");
    value
}

/// 契約: ADR-052。演算子・オペランドの数（N, n）から`Volume = N log2 n`、
/// それとBC・SLOCから`MAINTAINABILITY_INDEX_V1`。値は丸めない。
#[test]
fn volume_and_index_follow_the_hand_derived_counts() {
    let envelope = analyze(&fixtures().join("halstead"), "k.c");
    assert_eq!(envelope["status"], "complete", "{envelope}");
    // (name, N, n, BC, SLOC)
    let expected = [
        ("empty", 2.0, 2.0, 1.0, 1.0),
        ("ptr", 9.0, 5.0, 1.0, 4.0),
        ("paren", 13.0, 8.0, 2.0, 6.0),
        ("pick", 7.0, 5.0, 2.0, 4.0),
        ("suffix", 5.0, 5.0, 1.0, 1.0),
        ("arms", 9.0, 6.0, 1.0, 8.0),
        ("macro", 8.0, 6.0, 1.0, 4.0),
        ("member", 17.0, 13.0, 1.0, 4.0),
        ("lits", 16.0, 8.0, 3.0, 4.0),
        ("widen", 4.0, 3.0, 1.0, 1.0),
    ];
    let functions = envelope["result"]["files"][0]["functions"]
        .as_array()
        .unwrap();
    assert_eq!(functions.len(), expected.len());
    for (function, (name, n_total, n_distinct, bc, sloc)) in functions.iter().zip(expected) {
        assert_eq!(function["name"], name);
        let volume = n_total * f64::log2(n_distinct);
        let index = (100.0 * (171.0 - 5.2 * volume.ln() - 0.23 * bc - 16.2 * f64::ln(sloc))
            / 171.0)
            .clamp(0.0, 100.0);
        for (id, scope, want, version) in [
            ("HALSTEAD_VOLUME", "S", volume, "HALSTEAD_VOLUME/v1"),
            (
                "MAINTAINABILITY_INDEX",
                "C",
                index,
                "MAINTAINABILITY_INDEX_V1",
            ),
        ] {
            let value = metric(function, id);
            assert_eq!(value["scope"], scope, "{name} {id}");
            assert_eq!(value["entity_kind"], "function");
            assert_eq!(value["build_profile_id"], Value::Null);
            assert_eq!(value["availability"], "available", "{name} {id}");
            assert_eq!(value["formula_version"], version);
            let got = value["value"].as_f64().unwrap();
            assert!(
                (got - want).abs() <= 1e-9 * want.abs().max(1.0),
                "{name} {id}: {got} != {want}"
            );
        }
    }
}

/// 契約: ADR-052。`S_COMPLEXITY`が利用不可の関数では、どちらの値も同じ可用性と理由で
/// 数値を持たない。利用可能な関数では両方が利用可能。
#[test]
fn unavailable_source_complexity_propagates() {
    let envelope = analyze(&fixtures().join("source_complexity"), "unknown.c");
    let functions = envelope["result"]["files"][0]["functions"]
        .as_array()
        .unwrap();
    let mut unavailable = 0;
    for function in functions {
        let s = metric(function, "S_COMPLEXITY");
        for id in ["HALSTEAD_VOLUME", "MAINTAINABILITY_INDEX"] {
            let value = metric(function, id);
            assert_eq!(value["availability"], s["availability"], "{id}");
            assert_eq!(value["unavailable_reason"], s["unavailable_reason"], "{id}");
            assert_eq!(value["value"].is_null(), s["value"].is_null(), "{id}");
        }
        unavailable += usize::from(s["availability"] != "available");
    }
    assert!(unavailable > 0 && unavailable < functions.len());
}
