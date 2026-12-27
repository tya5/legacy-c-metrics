//! ADR-039: COGNITIVE_COMPLEXITY (`LCM-COG-v1`) in S and E. Expected values
//! are hand-derived in `tests/fixtures/c/cognitive/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

fn fixtures(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c")
        .join(name)
}

/// A compile database that builds each file once with `flags`.
fn database(tree: &Fixture, name: &str, project: &Path, files: &[&str], flags: &[&str]) -> String {
    let entries: Vec<Value> = files
        .iter()
        .map(|file| {
            let mut arguments = vec!["clang"];
            arguments.extend_from_slice(flags);
            arguments.extend(["-c", file]);
            json!({
                "directory": project.to_str().unwrap(),
                "file": file,
                "arguments": arguments,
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

/// `lcm analyze` of the files of one project, in profiles `p` (plain) and `q`
/// (`-DA`) when `profiles` is set.
fn analyze(project: &Path, files: &[&str], profiles: bool) -> Value {
    let cache_tree = capture_fixture::Fixture::new();
    let tree = Fixture::new();
    let mut command = Command::new(env!("CARGO_BIN_EXE_lcm"));
    command
        .args(["analyze", "--cache-dir", cache_tree.0.to_str().unwrap()])
        .args(["--root", project.to_str().unwrap()]);
    if profiles {
        for (name, flags) in [("p", &[][..]), ("q", &["-DA"][..])] {
            let path = database(&tree, name, project, files, flags);
            command.args(["--compile-commands", &format!("{name}={path}")]);
        }
    }
    let output = command
        .args(files.iter().map(|file| project.join(file)))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

fn value<'a>(function: &'a Value, metric: &str, scope: &str, profile: Option<&str>) -> &'a Value {
    let mut found = function["values"].as_array().unwrap().iter().filter(|v| {
        v["metric_id"] == metric
            && v["scope"] == scope
            && v["build_profile_id"] == profile.map_or(Value::Null, Value::from)
    });
    let value = found
        .next()
        .unwrap_or_else(|| panic!("no {metric} {scope}"));
    assert!(found.next().is_none(), "duplicate {metric} {scope}");
    value
}

/// The count, or the unavailable reason.
fn cell(function: &Value, metric: &str, scope: &str, profile: Option<&str>) -> String {
    let value = value(function, metric, scope, profile);
    if value["availability"] == "available" {
        value["value"].to_string()
    } else {
        value["unavailable_reason"].as_str().unwrap().to_owned()
    }
}

/// `(file, function, S, E in p, E in q)` of every function.
fn rows(envelope: &Value) -> Vec<[String; 5]> {
    let mut rows = Vec::new();
    for file in envelope["result"]["files"].as_array().unwrap() {
        for function in file["functions"].as_array().unwrap() {
            rows.push([
                file["path"].as_str().unwrap().to_owned(),
                function["name"].as_str().unwrap().to_owned(),
                cell(function, "COGNITIVE_COMPLEXITY", "S", None),
                cell(function, "COGNITIVE_COMPLEXITY", "E", Some("p")),
                cell(function, "COGNITIVE_COMPLEXITY", "E", Some("q")),
            ]);
        }
    }
    rows
}

const UNPROVEN: &str = "unproven_source_structure";

fn expected(rows: &[(&str, &str, &str, &str, &str)]) -> Vec<[String; 5]> {
    rows.iter()
        .map(|row| [row.0, row.1, row.2, row.3, row.4].map(str::to_owned))
        .collect()
}

/// 契約: ADR-039。マクロも`#if`もない関数では、SとEの値は同じで、手導出の値（規範例は12、
/// else if連鎖の深さ、`&&`/`||`の列、`for`の見出しの各節・`return`・宣言の式）と一致する。
#[test]
fn points_are_the_hand_derived_values_and_s_equals_e() {
    let envelope = analyze(&fixtures("cognitive"), &["points.c"], true);
    assert_eq!(envelope["status"], "complete");
    let rows = rows(&envelope);
    for [_, name, s, p, q] in &rows {
        assert_eq!((s, q), (p, p), "{name}: S, E in p and E in q agree");
    }
    assert_eq!(
        rows,
        expected(&[
            ("points.c", "example", "12", "12", "12"),
            ("points.c", "chain", "11", "11", "11"),
            ("points.c", "all_and", "1", "1", "1"),
            ("points.c", "mixed", "2", "2", "2"),
            ("points.c", "three", "3", "3", "3"),
            ("points.c", "negated", "1", "1", "1"),
            ("points.c", "clauses", "4", "4", "4"),
            ("points.c", "exprs", "5", "5", "5"),
            ("points.c", "headers", "5", "5", "5"),
            ("points.c", "others", "6", "6", "6"),
            ("points.c", "free_of_points", "1", "1", "1"),
            ("points.c", "labelled", "4", "4", "4"),
        ])
    );
    for function in envelope["result"]["files"][0]["functions"]
        .as_array()
        .unwrap()
    {
        assert_eq!(
            value(function, "COGNITIVE_COMPLEXITY", "S", None)["formula_version"],
            "LCM-COG-v1"
        );
    }
}

/// 契約: ADR-039。Sは全アームを一度ずつ数え、Eは構成ごとに選ばれたアームだけを数える。
/// 同じトークンの点が組合せによって違えば、その関数のSは`unproven_source_structure`で、
/// ほかのS値は残る。マクロが隠す構造はEだけが数え、`NAME(args) { … }`はSでは点も深さも持たない。
#[test]
fn arms_and_macros_separate_s_from_e() {
    let envelope = analyze(
        &fixtures("cognitive"),
        &["arms.c", "arms_depth.c", "dropped_depth.c", "macros.c"],
        true,
    );
    assert_eq!(
        rows(&envelope),
        expected(&[
            ("arms.c", "structure_arm", "1", "0", "1"),
            ("arms.c", "operator_arm", "2", "1", "2"),
            ("arms.c", "disagree", UNPROVEN, "1", "1"),
            ("arms.c", "both_arms", "2", "1", "1"),
            ("arms.c", "else_arm", "3", "2", "2"),
            ("arms_depth.c", "depth_varies", "3", "1", "3"),
            ("dropped_depth.c", "dropped", "4", "3", "3"),
            ("macros.c", "block", "3", "5", "5"),
            ("macros.c", "hidden", "1", "2", "2"),
        ])
    );
    // The disagreement is local: S_COMPLEXITY is known, and one located
    // warning names the token.
    let files = envelope["result"]["files"].as_array().unwrap();
    let disagree = &files[0]["functions"][2];
    assert_eq!(cell(disagree, "S_COMPLEXITY", "S", None), "3");
    let warnings: Vec<_> = envelope["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["code"] == "source_cognitive_varying_points")
        .map(|d| {
            (
                d["path"].as_str().unwrap(),
                d["source_range"]["start"].clone(),
            )
        })
        .collect();
    assert_eq!(warnings, [("arms.c", json!([29, 10]))]);
    // ADR-018: only the combinations that remain decide a value: the deepest
    // of them (`depth_varies`), never one that is dropped (`dropped`, Issue #74).
    for (file, nesting, statements) in [(1, "2", "4"), (2, "2", "5")] {
        let function = &files[file]["functions"][0];
        assert_eq!(cell(function, "NESTING_DEPTH", "S", None), nesting);
        assert_eq!(cell(function, "STATEMENT_COUNT", "S", None), statements);
    }
}

/// 契約: ADR-039。`S_COMPLEXITY`が利用不可の関数のSは、同じ可用性と理由。
#[test]
fn s_is_unavailable_with_s_complexity() {
    let envelope = analyze(
        &fixtures("source_complexity"),
        &["unknown.c", "choices.c"],
        false,
    );
    let mut unavailable = 0;
    for file in envelope["result"]["files"].as_array().unwrap() {
        for function in file["functions"].as_array().unwrap() {
            let s = value(function, "S_COMPLEXITY", "S", None);
            let cognitive = value(function, "COGNITIVE_COMPLEXITY", "S", None);
            assert_eq!(cognitive["availability"], s["availability"]);
            assert_eq!(cognitive["unavailable_reason"], s["unavailable_reason"]);
            unavailable += usize::from(s["availability"] != "available");
        }
    }
    assert_eq!(unavailable, 5);
}

/// 契約: ADR-039とADR-024。`E_COMPLEXITY`が利用不可の関数のEは、同じ可用性と理由
/// （解決できない構造、翻訳単位で値が違うヘッダーの関数）。
#[test]
fn e_is_unavailable_with_e_complexity() {
    let cache_tree = capture_fixture::Fixture::new();
    let project = fixtures("statements");
    let tree = Fixture::new();
    let p = database(&tree, "p", &project, &["a.c", "b.c"], &["-Iinclude"]);
    let output = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(["analyze", "--cache-dir", cache_tree.0.to_str().unwrap()])
        .args(["--root", project.to_str().unwrap()])
        .args(["--compile-commands", &format!("p={p}")])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
    let mut reasons = Vec::new();
    for file in envelope["result"]["files"].as_array().unwrap() {
        for function in file["functions"].as_array().unwrap() {
            let e = value(function, "E_COMPLEXITY", "E", Some("p"));
            let cognitive = value(function, "COGNITIVE_COMPLEXITY", "E", Some("p"));
            assert_eq!(cognitive["availability"], e["availability"]);
            assert_eq!(cognitive["unavailable_reason"], e["unavailable_reason"]);
            if e["availability"] != "available" {
                reasons.push(e["unavailable_reason"].as_str().unwrap().to_owned());
            }
        }
    }
    reasons.sort();
    assert_eq!(
        reasons,
        [
            "translation_unit_dependent",
            "unresolved_effective_structure"
        ]
    );
}
