//! M_DEFINITION_COUNT and PP_DEPENDENCY_COUNT through `lcm analyze`. Every
//! expected value is derived by hand in `tests/fixtures/c/source_macros/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::PathBuf;
use std::process::Command;

use serde_json::{Value, json};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/c")
}

enum Expect {
    Int(i64),
    /// `null`, `unknown` with this reason (ADR-006).
    Unknown(&'static str),
}
use Expect::{Int, Unknown};

/// 契約: docs/metric-catalog.md §6。#define数（再定義込み、#undefなし）と条件依存の識別子の異なり数。
#[test]
fn macro_counts_match_the_hand_derivation() {
    let cache_tree = capture_fixture::Fixture::new();
    // file, M_DEFINITION_COUNT, PP_DEPENDENCY_COUNT.
    let cases = [
        ("source_macros/macros.c", Int(8), Int(7)),
        (
            "source_macros/malformed.c",
            Int(1),
            Unknown("ambiguous_source_range"),
        ),
        ("source_macros/none.c", Int(0), Int(0)),
    ];
    for (path, definitions, dependencies) in cases {
        let output = Command::new(env!("CARGO_BIN_EXE_lcm"))
            .current_dir(fixtures())
            .args([
                "analyze",
                "--cache-dir",
                cache_tree.0.to_str().unwrap(),
                path,
            ])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0), "{path}: {output:?}");
        let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
        let file = &envelope["result"]["files"][0];
        for (id, scope, expect) in [
            ("M_DEFINITION_COUNT", "M", definitions),
            ("PP_DEPENDENCY_COUNT", "P", dependencies),
        ] {
            let matching: Vec<_> = file["values"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|value| value["metric_id"] == id)
                .collect();
            assert_eq!(matching.len(), 1, "{path} {id}");
            let value = matching[0];
            let (number, availability, reason) = match expect {
                Int(n) => (json!(n), "available", Value::Null),
                Unknown(reason) => (Value::Null, "unknown", json!(reason)),
            };
            assert_eq!(
                (
                    &value["value"],
                    &value["availability"],
                    &value["unavailable_reason"],
                    &value["scope"],
                    &value["entity_kind"],
                ),
                (
                    &number,
                    &json!(availability),
                    &reason,
                    &json!(scope),
                    &json!("file")
                ),
                "{path} {id}"
            );
        }
    }
}
