//! ADR-066: `RECURSIVE_CALL_COUNT`, read from the strongly connected
//! components of each profile's call graph. Expected values are hand-derived
//! in `tests/fixtures/c/recursion/README.md`.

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
        .join("tests/fixtures/c/recursion")
}

/// A compilation database of `files`.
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

fn lcm(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap()
}

/// Each function's `RECURSIVE_CALL_COUNT` per profile: the number or the reason.
fn table(json: &Value) -> Vec<String> {
    let mut rows = Vec::new();
    for file in json["result"]["files"].as_array().unwrap() {
        let path = file["path"].as_str().unwrap();
        for function in file["functions"].as_array().unwrap() {
            let name = function["name"].as_str().unwrap();
            for value in function["values"].as_array().unwrap() {
                if value["metric_id"] != "RECURSIVE_CALL_COUNT" {
                    continue;
                }
                assert_eq!(value["scope"], "I");
                assert_eq!(value["entity_kind"], "function");
                rows.push(format!(
                    "{path} {name} {} | {}",
                    value["build_profile_id"].as_str().unwrap(),
                    if value["availability"] == "available" {
                        value["value"].to_string()
                    } else {
                        value["unavailable_reason"].as_str().unwrap().to_owned()
                    }
                ));
            }
        }
    }
    rows
}

/// 契約: ADR-066。構成ごとの呼び出しグラフ（`function`の辺だけ。関数ポインタを通す呼び出しと
/// 外部の関数は入らない）で、関数から同じ強連結成分（自分を含む）への辺の数の和。直接再帰は
/// 自己呼び出しの数、間接再帰は成分の中への呼び出しの数で、成分の外への呼び出しと成分に
/// 入らない関数は数えない。可用性はE_COMPLEXITYの利用不可、構成の不完全な翻訳単位
/// （`incomplete_call_graph`）、`ambiguous`の辺をすべての定義への辺にして値が変わる関数
/// （`ambiguous_call_target`）の順。
#[test]
fn recursive_call_count_per_profile() {
    let cache_tree = Fixture::new();
    let tree = Fixture::new();
    let p = database(&tree, "p", &["a.c", "b.c", "c.c"]);
    let q = database(&tree, "q", &["a.c", "b.c", "c.c", "lost.c"]);
    let db = tree.0.join("c.sqlite");
    let out = lcm(&[
        "analyze",
        "--cache-dir",
        cache_tree.0.to_str().unwrap(),
        "--root",
        project().to_str().unwrap(),
        "--db",
        db.to_str().unwrap(),
        "--compile-commands",
        &format!("p={p}"),
        "--compile-commands",
        &format!("q={q}"),
    ]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    let mut expected: Vec<String> = Vec::new();
    for (file, name, p_value) in [
        ("a.c", "leaf", "0"),
        ("a.c", "direct", "2"),
        ("a.c", "ping", "1"),
        ("a.c", "pong", "1"),
        ("a.c", "pung", "1"),
        ("a.c", "entry", "0"),
        ("a.c", "countdown", "1"),
        ("a.c", "use_countdown", "0"),
        ("a.c", "via_pointer", "0"),
        ("a.c", "apply", "0"),
        ("a.c", "fp_rec", "0"),
        ("a.c", "chosen", "unresolved_effective_structure"),
        ("a.c", "amb", "ambiguous_call_target"),
        ("a.c", "twin", "0"),
        ("b.c", "amb", "0"),
        ("b.c", "twin", "0"),
        ("c.c", "loop_c", "ambiguous_call_target"),
        ("c.c", "solo_c", "0"),
    ] {
        let q_value = if p_value == "unresolved_effective_structure" {
            p_value
        } else {
            "incomplete_call_graph"
        };
        expected.push(format!("{file} {name} p | {p_value}"));
        expected.push(format!("{file} {name} q | {q_value}"));
    }
    expected.push("lost.c lost p | missing_build_profile".to_owned());
    expected.push("lost.c lost q | missing_header".to_owned());
    let mut found = table(&json);
    found.sort();
    expected.sort();
    assert_eq!(found, expected);

    // ADR-017: `lcm report` aggregates the stored values as a function
    // distribution: (file profile | sum or reason).
    let out = lcm(&[
        "report",
        "--db",
        db.to_str().unwrap(),
        "--group-by",
        "file",
        "--metric",
        "RECURSIVE_CALL_COUNT",
    ]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    let mut rows: Vec<String> = report["result"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            format!(
                "{} {} | {}",
                row["group"]["path"].as_str().unwrap(),
                row["group"]["build_profile_id"].as_str().unwrap(),
                if row["availability"] == "available" {
                    row["stats"]["sum"].to_string()
                } else {
                    row["unavailable_reason"].as_str().unwrap().to_owned()
                }
            )
        })
        .collect();
    rows.sort();
    for row in [
        "b.c p | 0",
        "b.c q | incomplete_call_graph",
        "c.c p | ambiguous_call_target",
        "lost.c p | not_applicable",
        "lost.c q | missing_header",
    ] {
        assert!(rows.iter().any(|found| found == row), "{row}: {rows:?}");
    }
}
