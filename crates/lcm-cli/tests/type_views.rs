//! ADR-062: a file that is a unit has the records of its own unit, not those
//! of the units that read it. Expected values are hand-derived in
//! `tests/fixtures/c/type_views/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

fn project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/type_views")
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

fn cell(values: &Value, metric: &str) -> String {
    let found: Vec<_> = values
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
fn a_unit_decides_the_records_of_its_own_file() {
    let tree = Fixture::new();
    let p = database(&tree, &["inc.c", "user.c"]);
    let out = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(["analyze", "--no-cache", "--root"])
        .arg(project())
        .args(["--compile-commands", &format!("p={p}")])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    let mut found = Vec::new();
    for file in json["result"]["files"].as_array().unwrap() {
        let path = file["path"].as_str().unwrap();
        found.push(format!(
            "{path} | {}",
            cell(&file["values"], "TYPE_CYCLE_COUNT")
        ));
        for record in file["records"].as_array().unwrap() {
            found.push(format!(
                "{path} {} | {}, {}",
                record["name"].as_str().unwrap(),
                cell(&record["values"], "TYPE_FAN_OUT"),
                cell(&record["values"], "TYPE_FAN_IN"),
            ));
        }
    }
    found.sort();
    assert_eq!(
        found,
        [
            "inc.c holder | 1, 0",
            "inc.c other | 0, 0",
            "inc.c target | 0, 1",
            "inc.c | 0",
            "user.c | 0",
        ]
    );
}
