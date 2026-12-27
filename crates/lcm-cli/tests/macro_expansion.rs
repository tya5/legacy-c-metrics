//! ADR-029: the expansion values of the macro definitions per profile.
//! Expected values are hand-derived in
//! `tests/fixtures/c/macro_expansion/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

/// The fixture project, by a plain absolute path: on Windows a canonical
/// (`\\?\`) directory would not resolve the units' `/`-separated includes.
fn project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/macro_expansion")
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

/// One value in short: the count, `numerator/denominator`, or the reason.
fn cell(definition: &Value, metric: &str, profile: &str) -> String {
    let found: Vec<_> = definition["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["metric_id"] == metric && v["build_profile_id"] == profile)
        .collect();
    assert_eq!(found.len(), 1, "{metric} {profile}");
    let value = found[0];
    assert_eq!(value["scope"], "M");
    assert_eq!(value["entity_kind"], "macro");
    if value["availability"] != "available" {
        return value["unavailable_reason"].as_str().unwrap().to_owned();
    }
    if value["denominator"].is_null() {
        value["value"].to_string()
    } else {
        format!("{}/{}", value["numerator"], value["denominator"])
    }
}

const NULL: &str = "not_applicable";
const TUD: &str = "translation_unit_dependent";
const MISSING: &str = "missing_build_profile";

/// 契約: ADR-029 と補足。構成ごとに定義へ`M_EXPANSION_TOKENS`（ソース呼び出しの最終
/// トークン数の和）、`M_SOURCE_EXPANSION_RATIO`（書かれたトークン数の和に対する比、
/// 分子と分母を保存）、`M_EXPANSION_DEPTH`（ネストの最大）、`M_CONTROL_CONTRIBUTION`
/// （`MACRO_TRACE_COVERAGE`の分子と同じ点の数）を付ける。ソース呼び出しは置換リストと
/// `#if`の式の外に書かれた呼び出しで、実引数の中の呼び出しを含む。同じ位置の展開が
/// 違えば translation_unit_dependent。ソース呼び出しがなければ 0、0、null。
#[test]
fn expansion_values_per_definition_and_profile() {
    let cache_tree = capture_fixture::Fixture::new();
    let tree = Fixture::new();
    let p = database(&tree, "p", &["a.c", "b.c"]);
    let q = database(&tree, "q", &["b.c"]);
    let out = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args([
            "analyze",
            "--cache-dir",
            cache_tree.0.to_str().unwrap(),
            "--root",
            project().to_str().unwrap(),
        ])
        .args(["--compile-commands", &format!("p={p}")])
        .args(["--compile-commands", &format!("q={q}")])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    let mut actual = Vec::new();
    for file in json["result"]["files"].as_array().unwrap() {
        let path = file["path"].as_str().unwrap();
        for definition in file["macros"].as_array().unwrap() {
            let name = definition["name"].as_str().unwrap();
            for profile in ["p", "q"] {
                actual.push(
                    [
                        format!("{path} {name}"),
                        profile.to_owned(),
                        cell(definition, "M_EXPANSION_TOKENS", profile),
                        cell(definition, "M_SOURCE_EXPANSION_RATIO", profile),
                        cell(definition, "M_EXPANSION_DEPTH", profile),
                        cell(definition, "M_CONTROL_CONTRIBUTION", profile),
                        cell(definition, "MACRO_TRACE_COVERAGE", profile),
                    ]
                    .join(" | "),
                );
            }
        }
    }
    // (definition, profile, tokens, ratio, depth, control, coverage)
    let expected = [
        ("a.c BASE", "p", "0", NULL, "0", "0", NULL),
        ("a.c BASE", "q", MISSING, MISSING, MISSING, MISSING, MISSING),
        ("b.c BASE", "p", "0", NULL, "0", "0", NULL),
        ("b.c BASE", "q", "0", NULL, "0", "0", NULL),
        ("include/e.h TEST", "p", "7", "7/4", "1", "1", "1/1"),
        (
            "include/e.h TEST",
            "q",
            MISSING,
            MISSING,
            MISSING,
            MISSING,
            MISSING,
        ),
        ("include/e.h WRAP", "p", "9", "9/4", "2", "0", NULL),
        (
            "include/e.h WRAP",
            "q",
            MISSING,
            MISSING,
            MISSING,
            MISSING,
            MISSING,
        ),
        ("include/e.h NOTHING", "p", "0", NULL, "0", "0", NULL),
        (
            "include/e.h NOTHING",
            "q",
            MISSING,
            MISSING,
            MISSING,
            MISSING,
            MISSING,
        ),
        ("include/e.h LAST", "p", "0", NULL, "0", "0", NULL),
        (
            "include/e.h LAST",
            "q",
            MISSING,
            MISSING,
            MISSING,
            MISSING,
            MISSING,
        ),
        ("include/m.h M_H", "p", "0", NULL, "0", "0", NULL),
        ("include/m.h M_H", "q", "0", NULL, "0", "0", NULL),
        ("include/m.h ONE", "p", "6", "6/5", "1", "0", NULL),
        ("include/m.h ONE", "q", "1", "1/1", "1", "0", NULL),
        ("include/m.h ADD", "p", "9", "9/6", "2", "0", NULL),
        ("include/m.h ADD", "q", "0", NULL, "0", "0", NULL),
        ("include/m.h EMPTY", "p", "0", "0/1", "1", "0", NULL),
        ("include/m.h EMPTY", "q", "0", NULL, "0", "0", NULL),
        ("include/m.h STR", "p", "2", "2/9", "1", "0", NULL),
        ("include/m.h STR", "q", "0", NULL, "0", "0", NULL),
        ("include/m.h CAT", "p", "2", "2/12", "1", "0", NULL),
        ("include/m.h CAT", "q", "0", NULL, "0", "0", NULL),
        ("include/m.h PAIR", "p", "3", "3/4", "2", "0", NULL),
        ("include/m.h PAIR", "q", "0", NULL, "0", "0", NULL),
        ("include/m.h NEG", "p", "17", "17/11", "3", "0", NULL),
        ("include/m.h NEG", "q", "0", NULL, "0", "0", NULL),
        ("include/m.h B", "p", "1", "1/1", "2", "0", NULL),
        ("include/m.h B", "q", "0", NULL, "0", "0", NULL),
        ("include/m.h LEVEL", "p", "0", NULL, "0", "0", NULL),
        ("include/m.h LEVEL", "q", "0", NULL, "0", "0", NULL),
        ("include/m.h UNUSED", "p", "0", NULL, "0", "0", NULL),
        ("include/m.h UNUSED", "q", "0", NULL, "0", "0", NULL),
        ("include/m.h CHECK", "p", "23", "23/14", "1", "3", "3/3"),
        ("include/m.h CHECK", "q", "16", "16/10", "1", "2", "2/2"),
        ("include/m.h SIZE", "p", TUD, TUD, TUD, "0", NULL),
        ("include/m.h SIZE", "q", "9", "9/1", "2", "0", NULL),
        ("include/m.h ID", "p", TUD, TUD, TUD, "0", NULL),
        ("include/m.h ID", "q", "0", NULL, "0", "0", NULL),
        ("include/m.h APPLY", "p", "5", "5/4", "2", "0", NULL),
        ("include/m.h APPLY", "q", "0", NULL, "0", "0", NULL),
    ]
    .map(|row| [row.0, row.1, row.2, row.3, row.4, row.5, row.6].join(" | "));
    assert_eq!(actual, expected);
}
