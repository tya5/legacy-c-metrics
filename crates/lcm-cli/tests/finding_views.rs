//! ADR-069: the findings of a header that several units observe differently
//! are the largest count of each finding, and a file that is a unit has the
//! findings of its own unit only. Expected values are hand-derived in
//! `tests/fixtures/c/finding_views/README.md`.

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
        .join("tests/fixtures/c/finding_views")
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

/// `line:column macro function` of each finding of `file`, in the stored order.
fn rows(file: &Value) -> Vec<String> {
    file["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|finding| {
            assert_eq!(finding["build_profile_id"], "p");
            assert_eq!(finding["rule"]["rule_id"], "banned-api");
            let function = file["functions"]
                .as_array()
                .unwrap()
                .iter()
                .find(|function| Some(&function["id"]) == finding.get("function_id"))
                .map(|function| function["name"].as_str().unwrap().to_owned());
            format!(
                "{}:{} {} {}",
                finding["position"][0],
                finding["position"][1],
                finding["macro"].as_str().unwrap_or("-"),
                function.as_deref().unwrap_or("-"),
            )
        })
        .collect()
}

#[test]
fn a_header_has_the_largest_count_and_a_unit_decides_its_own_findings() {
    let tree = Fixture::new();
    let p = database(&tree, &["x1.c", "y.c", "x2.c", "u.c", "user.c"]);
    let config = tree.write(
        "lcm.toml",
        b"[rules]\nbanned_apis = [\"gets\"]\n".as_slice(),
    );
    let out = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(["analyze", "--no-cache", "--root"])
        .arg(project())
        .args(["--config"])
        .arg(&config)
        .args(["--compile-commands", &format!("p={p}")])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    let mut found: Vec<(String, Vec<String>)> = json["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| (file["path"].as_str().unwrap().to_owned(), rows(file)))
        .collect();
    found.sort();
    let expected: Vec<(&str, Vec<&str>)> = vec![
        ("h2.h", vec!["9:3 TWO both", "9:3 TWO both"]),
        ("u.c", vec!["6:19 - f"]),
        ("user.c", vec![]),
        ("x1.c", vec![]),
        ("x2.c", vec![]),
        ("y.c", vec![]),
    ];
    let found: Vec<(&str, Vec<&str>)> = found
        .iter()
        .map(|(path, rows)| (path.as_str(), rows.iter().map(String::as_str).collect()))
        .collect();
    assert_eq!(found, expected);
}
