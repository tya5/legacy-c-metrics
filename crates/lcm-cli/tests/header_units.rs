//! ADR-024/058: the E of a header function that several units read, and the
//! units listed for it. Expected values are hand-derived in
//! `tests/fixtures/c/header_units/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

fn project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/header_units")
}

/// A compilation database of `files`, in this order.
fn database(tree: &Fixture, name: &str, files: &[&str]) -> String {
    let entries: Vec<Value> = files
        .iter()
        .map(|file| {
            json!({
                "directory": project().to_str().unwrap(),
                "file": file,
                "arguments": ["clang", "-c", file],
            })
        })
        .collect();
    tree.write(
        &format!("{name}/compile_commands.json"),
        serde_json::to_string(&entries).unwrap().as_bytes(),
    )
    .to_str()
    .unwrap()
    .to_owned()
}

/// `p`: the two units that compile `hw.h`; `x`: the two that fail, in `failed`'s order.
fn analyze(tree: &Fixture, failed: [&str; 2], jobs: &str) -> Output {
    let p = database(tree, "p", &["w1.c", "w2.c"]);
    let x = database(tree, "x", &failed);
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(["analyze", "--no-cache", "--jobs", jobs, "--root"])
        .arg(project())
        .args(["--compile-commands", &format!("p={p}")])
        .args(["--compile-commands", &format!("x={x}")])
        .output()
        .unwrap()
}

/// `hw`, of the envelope of an analysis that succeeded.
fn hw(out: &Output) -> Value {
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    envelope["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == "hw.h")
        .unwrap()["functions"][0]
        .clone()
}

/// `(value, availability, reason)` of `E_COMPLEXITY` in `profile`.
fn effective(function: &Value, profile: &str) -> (Value, String, Value) {
    let value = function["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["metric_id"] == "E_COMPLEXITY" && v["build_profile_id"] == profile)
        .unwrap();
    (
        value["value"].clone(),
        value["availability"].as_str().unwrap().to_owned(),
        value["unavailable_reason"].clone(),
    )
}

/// ADR-024: a header function every unit that read it failed on is unavailable
/// with the reason of the first such unit, in input order.
#[test]
fn the_first_failed_unit_in_input_order_gives_a_header_function_its_reason() {
    for (failed, reason) in [
        (["bad1.c", "bad2.c"], "missing_header"),
        (["bad2.c", "bad1.c"], "frontend_error"),
    ] {
        let tree = Fixture::new();
        let function = hw(&analyze(&tree, failed, "1"));
        assert_eq!(
            effective(&function, "p"),
            (json!(2), "available".to_owned(), Value::Null),
            "{failed:?}"
        );
        assert_eq!(
            effective(&function, "x"),
            (Value::Null, "not_available".to_owned(), json!(reason)),
            "{failed:?}"
        );
    }
}

/// ADR-058: the units that read a header function are listed per profile; the
/// output does not depend on `--jobs`.
#[test]
fn the_units_of_a_header_function_are_listed_per_profile_whatever_the_jobs() {
    let tree = Fixture::new();
    let one = analyze(&tree, ["bad1.c", "bad2.c"], "1");
    let six = analyze(&tree, ["bad1.c", "bad2.c"], "6");
    assert_eq!(one.stdout, six.stdout);
    assert_eq!(
        hw(&one)["translation_units"],
        json!([
            {"build_profile_id": "p", "translation_units": ["w1.c", "w2.c"], "translation_unit_values": null},
            {"build_profile_id": "x", "translation_units": ["bad1.c", "bad2.c"], "translation_unit_values": null},
        ])
    );
}
