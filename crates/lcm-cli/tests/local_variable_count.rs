//! ADR-049: LOCAL_VARIABLE_COUNT of a function in E, per build profile.
//! Expected values are hand-derived in `tests/fixtures/c/locals/README.md`.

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
        .join("tests/fixtures/c/locals")
}

/// The function's values of `LOCAL_VARIABLE_COUNT` as (profile, number or reason).
fn cells(function: &Value) -> Vec<(Value, String)> {
    function["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["metric_id"] == "LOCAL_VARIABLE_COUNT")
        .map(|value| {
            assert_eq!(value["scope"], "E");
            let shown = if value["availability"] == "available" {
                value["value"].to_string()
            } else {
                value["unavailable_reason"].as_str().unwrap().to_owned()
            };
            (value["build_profile_id"].clone(), shown)
        })
        .collect()
}

/// 契約: ADR-049。関数の`LOCAL_VARIABLE_COUNT`は、`STATEMENT_COUNT`のEと同じ走査で出会う
/// 宣言文が定義するブロックスコープの変数の数（宣言子ごと、staticを含み、externの宣言・関数の
/// 宣言・typedef・タグ・列挙子・仮引数を除く、文式とfor初期化とマクロ由来を含む）で、
/// 構成ごとのEだけに値を持つ（構成のない値はない）。
#[test]
fn local_variables_per_function_and_profile() {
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

    let functions: Vec<(String, Vec<(Value, String)>)> =
        envelope["result"]["files"][0]["functions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|function| {
                (
                    function["name"].as_str().unwrap().to_owned(),
                    cells(function),
                )
            })
            .collect();
    let expected = [
        ("plain", "5", "5"),
        ("statics", "5", "5"),
        ("loops", "6", "6"),
        ("stmtexpr", "4", "4"),
        ("vla", "2", "2"),
        ("hidden", "4", "4"),
        ("arm", "2", "3"),
        ("declonly", "0", "0"),
    ]
    .map(|(name, p, q)| {
        (
            name.to_owned(),
            vec![(json!("p"), p.to_owned()), (json!("q"), q.to_owned())],
        )
    });
    assert_eq!(functions, expected);
}
