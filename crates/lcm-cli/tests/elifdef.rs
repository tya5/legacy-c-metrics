//! ADR-034: `#elifdef` and `#elifndef` are `#elif` arms in the S/P scan and
//! in the selected arms of a profile. Expected values are hand-derived in
//! `tests/fixtures/c/elifdef/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

/// The fixture project, by a plain absolute path: on Windows a canonical
/// (`\\?\`) directory would not resolve the units' `/`-separated includes.
fn project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/elifdef")
}

fn database(tree: &Fixture, name: &str, files: &[&str]) -> String {
    let entries: Vec<Value> = files
        .iter()
        .map(|file| {
            json!({
                "directory": project().to_str().unwrap(),
                "file": file,
                "arguments": ["clang", "-Iinclude", "-c", file],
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

fn lcm(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap()
}

/// One value in short: the count or the reason.
fn cell(entity: &Value, metric: &str, profile: Option<&str>) -> String {
    let found: Vec<_> = entity["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["metric_id"] == metric && v["build_profile_id"].as_str() == profile)
        .collect();
    assert_eq!(found.len(), 1, "{metric} {profile:?}");
    let value = found[0];
    if value["availability"] != "available" {
        return value["unavailable_reason"].as_str().unwrap().to_owned();
    }
    value["value"].to_string()
}

const MISSING: &str = "missing_build_profile";
const NA: &str = "not_applicable";

/// 契約: ADR-034。`#elifdef X`は`#elif defined(X)`、`#elifndef X`は
/// `#elif !defined(X)`として読む。`PP_ELIF_COUNT`に1件ずつ、`P_COMPLEXITY`に1点
/// （演算子0）、`PP_BRANCH_COUNT`には数えず、Xは`PP_DEPENDENCY_COUNT`の名前。
/// アームと`PP_ACTIVE_BRANCH_COUNT`は`#elif`と同じで、ヘッダのS/Pは構成によらず
/// 一致し（ADR-024）、`unsupported_pp_conditional`にはならない。
#[test]
fn elifdef_arms_in_source_and_profiles() {
    let cache_tree = capture_fixture::Fixture::new();
    let tree = Fixture::new();
    let p = database(&tree, "p", &["a.c"]);
    let q = database(&tree, "q", &["b.c", "c.c"]);
    let out = lcm(&[
        "analyze",
        "--cache-dir",
        cache_tree.0.to_str().unwrap(),
        "--root",
        project().to_str().unwrap(),
        "--compile-commands",
        &format!("p={p}"),
        "--compile-commands",
        &format!("q={q}"),
    ]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["status"], "complete");
    assert_eq!(json["diagnostics"], json!([]));
    let mut files = Vec::new();
    let mut functions = Vec::new();
    for file in json["result"]["files"].as_array().unwrap() {
        let path = file["path"].as_str().unwrap();
        assert_eq!(file["analysis_status"], "complete", "{path}");
        let mut row = vec![path.to_owned()];
        for metric in [
            "PP_BRANCH_COUNT",
            "PP_ELIF_COUNT",
            "PP_DEPTH",
            "P_COMPLEXITY",
            "PP_DEPENDENCY_COUNT",
        ] {
            row.push(cell(file, metric, None));
        }
        for profile in ["p", "q"] {
            row.push(cell(file, "PP_ACTIVE_BRANCH_COUNT", Some(profile)));
        }
        files.push(row.join(" | "));
        for function in file["functions"].as_array().unwrap() {
            let line = &function["source_range"]["start"][0];
            let [p, q] = ["p", "q"].map(|profile| cell(function, "E_COMPLEXITY", Some(profile)));
            functions.push(format!("{path} {} {line} | {p} | {q}", function["name"]));
        }
    }
    // (file, branches, elifs, depth, P_COMPLEXITY, dependencies, active p, q)
    assert_eq!(
        files,
        [
            "a.c | 0 | 0 | 0 | 1 | 0 | 0 | missing_build_profile",
            "b.c | 0 | 0 | 0 | 1 | 0 | missing_build_profile | 0",
            "c.c | 0 | 0 | 0 | 1 | 0 | missing_build_profile | 0",
            "include/mode.h | 1 | 2 | 1 | 4 | 3 | 1 | 2",
        ]
    );
    let expected_functions = [
        ("a.c \"a\" 4", "1", MISSING),
        ("b.c \"b\" 3", MISSING, "1"),
        ("c.c \"c\" 4", MISSING, "1"),
        ("include/mode.h \"mode\" 2", NA, NA),
        ("include/mode.h \"mode\" 4", "1", NA),
        ("include/mode.h \"mode\" 6", NA, "1"),
        ("include/mode.h \"mode\" 8", NA, "1"),
    ]
    .map(|row| [row.0, row.1, row.2].join(" | "));
    assert_eq!(functions, expected_functions);
}
