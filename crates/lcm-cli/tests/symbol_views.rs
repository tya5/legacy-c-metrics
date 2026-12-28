//! ADR-055: a header that several units observe the same way is one view, and
//! a file that is a unit is decided by its own unit, not by the units that
//! read it. Expected values are hand-derived in
//! `tests/fixtures/c/symbol_views/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

const METRICS: [&str; 3] = ["EXTERNAL_SYMBOL_COUNT", "DATA_COUPLING", "CONTROL_COUPLING"];

fn project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/symbol_views")
}

fn database(tree: &Fixture, files: &[&str]) -> String {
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
        "p/compile_commands.json",
        serde_json::to_string(&entries).unwrap().as_bytes(),
    )
    .to_str()
    .unwrap()
    .to_owned()
}

fn cell(file: &Value, metric: &str) -> String {
    let found: Vec<_> = file["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["metric_id"] == metric && v["build_profile_id"] == "p")
        .collect();
    let [value] = found.as_slice() else {
        panic!("{metric}: {found:?}");
    };
    if value["availability"] == "available" {
        value["value"].to_string()
    } else {
        value["unavailable_reason"].as_str().unwrap().to_owned()
    }
}

#[test]
fn a_view_seen_by_several_units_is_one_and_a_unit_decides_its_own_file() {
    let tree = Fixture::new();
    let p = database(&tree, &["def.c", "s1.c", "s2.c", "inc.c", "user.c"]);
    let out = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(["analyze", "--no-cache", "--root"])
        .arg(project())
        .args(["--compile-commands", &format!("p={p}")])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    let mut values: Vec<String> = json["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| {
            let cells: Vec<String> = METRICS.iter().map(|metric| cell(file, metric)).collect();
            format!("{} | {}", file["path"].as_str().unwrap(), cells.join(", "))
        })
        .collect();
    values.sort();
    assert_eq!(
        values,
        [
            "def.c | 0, 0, 0",
            "inc.c | 0, 0, 0",
            "s1.c | 0, 0, 0",
            "s2.c | 0, 0, 0",
            "sv.h | 1, 1, 0",
            "user.c | 1, 0, 0",
        ]
    );
}
