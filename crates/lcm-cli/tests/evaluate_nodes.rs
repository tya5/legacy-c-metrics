//! ADR-090: every kind of C node has an evaluation rule (Issue #92). Expected
//! values are hand-derived in `tests/fixtures/c/evaluate_nodes/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::Path;
use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

#[test]
fn functions_with_newly_decided_nodes_have_e_values() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/evaluate_nodes");
    let tree = Fixture::new();
    let database = tree.write(
        "db/compile_commands.json",
        serde_json::to_string(&json!([{
            "directory": project.to_str().unwrap(),
            "file": "a.c",
            "arguments": ["clang", "-std=gnu11", "-c", "a.c"],
        }]))
        .unwrap()
        .as_bytes(),
    );
    let out = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args([
            "analyze",
            "--cache-dir",
            tree.0.join("cache").to_str().unwrap(),
            "--root",
            project.to_str().unwrap(),
            "--compile-commands",
            &format!("p={}", database.display()),
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let snapshot: Value = serde_json::from_slice(&out.stdout).unwrap();
    let functions = snapshot["result"]["files"][0]["functions"]
        .as_array()
        .unwrap();
    let value = |function: &Value, metric: &str| -> (String, Value) {
        let value = function["values"]
            .as_array()
            .unwrap()
            .iter()
            .find(|value| value["metric_id"] == metric && value["scope"] == "E")
            .unwrap();
        (
            value["availability"].as_str().unwrap().to_owned(),
            value["value"].clone(),
        )
    };
    let found: Vec<(String, (String, Value))> = functions
        .iter()
        .map(|function| {
            (
                function["name"].as_str().unwrap().to_owned(),
                value(function, "E_COMPLEXITY"),
            )
        })
        .collect();
    let expected: Vec<(String, (String, Value))> = [
        ("plain", 2),
        ("typeof_decl", 2),
        ("typeof_type", 2),
        ("typeof_cast", 2),
        ("max_macro", 3),
        ("auto_type", 2),
        ("atomic_load", 2),
        ("func_name", 2),
        ("compatible", 2),
        ("chosen", 2),
        ("atomic_type", 2),
        ("complex_type", 2),
        ("typeof_plain", 1),
        ("typeof_sized", 2),
        ("elements", 2),
        ("sized", 1),
    ]
    .iter()
    .map(|(name, e)| (name.to_string(), ("available".to_owned(), json!(e))))
    .collect();
    assert_eq!(found, expected);
    let sized = functions.iter().find(|f| f["name"] == "sized").unwrap();
    assert_eq!(
        value(sized, "EXIT_POINT_COUNT"),
        ("available".to_owned(), json!(2))
    );
}
