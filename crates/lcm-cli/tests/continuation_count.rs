//! ADR-043: CONTINUATION_COUNT in S and E, and M_CONTINUATION_CONTRIBUTION of
//! the macro definitions per profile. Expected values are hand-derived in
//! `tests/fixtures/c/continuation/README.md`.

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
        .join("tests/fixtures/c/continuation")
}

fn cell(entity: &Value, metric: &str, profile: Option<&str>) -> String {
    let found: Vec<_> = entity["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| {
            v["metric_id"] == metric
                && v["build_profile_id"] == profile.map_or(Value::Null, Value::from)
        })
        .collect();
    assert_eq!(found.len(), 1, "{metric} {profile:?}");
    let value = found[0];
    if value["availability"] == "available" {
        value["value"].to_string()
    } else {
        value["unavailable_reason"].as_str().unwrap().to_owned()
    }
}

/// 契約: ADR-043。関数の`CONTINUATION_COUNT`は、Sでは書かれた`return`・`break`・`continue`・
/// `goto`（計算型も）の各アーム1回、Eでは構成ごとの展開後ASTの同じ文（マクロ由来も）。
/// マクロ定義の`M_CONTINUATION_CONTRIBUTION`は、そのうちキーワードが置換リストにあるもの。
#[test]
fn continuations_per_function_and_macro() {
    let cache_tree = capture_fixture::Fixture::new();
    let project = project();
    let tree = Fixture::new();
    let mut command = Command::new(env!("CARGO_BIN_EXE_lcm"));
    command
        .args(["analyze", "--cache-dir", cache_tree.0.to_str().unwrap()])
        .args(["--root", project.to_str().unwrap()]);
    for (name, flags) in [("p", &[][..]), ("q", &["-DA"][..])] {
        let mut arguments = vec!["clang"];
        arguments.extend_from_slice(flags);
        arguments.extend(["-c", "k.c"]);
        let database = tree.write(
            &format!("{name}/compile_commands.json"),
            serde_json::to_string(&[json!({
                "directory": project.to_str().unwrap(),
                "file": "k.c",
                "arguments": arguments,
            })])
            .unwrap()
            .as_bytes(),
        );
        command.args([
            "--compile-commands",
            &format!("{name}={}", database.display()),
        ]);
    }
    let output = command.arg(project.join("k.c")).output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();

    let file = &envelope["result"]["files"][0];
    let functions: Vec<[String; 4]> = file["functions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|function| {
            [
                function["name"].as_str().unwrap().to_owned(),
                cell(function, "CONTINUATION_COUNT", None),
                cell(function, "CONTINUATION_COUNT", Some("p")),
                cell(function, "CONTINUATION_COUNT", Some("q")),
            ]
        })
        .collect();
    let expected = [
        ("arms", "2", "1", "1"),
        ("jumps", "4", "4", "4"),
        ("hidden", "1", "3", "3"),
        ("loops", "1", "2", "2"),
        ("computed", "3", "3", "3"),
        ("stmtexpr", "unproven_source_structure", "2", "2"),
        ("arm_macro", "1", "1", "2"),
        ("incr", "1", "1", "1"),
    ]
    .map(|row| [row.0, row.1, row.2, row.3].map(str::to_owned));
    assert_eq!(functions, expected);

    let macros: Vec<[String; 3]> = file["macros"]
        .as_array()
        .unwrap()
        .iter()
        .map(|definition| {
            [
                definition["name"].as_str().unwrap().to_owned(),
                cell(definition, "M_CONTINUATION_CONTRIBUTION", Some("p")),
                cell(definition, "M_CONTINUATION_CONTRIBUTION", Some("q")),
            ]
        })
        .collect();
    let expected = [
        ("CHECK", "1", "2"),
        ("FAIL", "1", "1"),
        ("SKIP_NEG", "1", "1"),
        ("PLAIN", "0", "0"),
    ]
    .map(|row| [row.0, row.1, row.2].map(str::to_owned));
    assert_eq!(macros, expected);
}
