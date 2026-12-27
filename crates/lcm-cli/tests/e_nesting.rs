//! ADR-041: `NESTING_DEPTH` (function) and `FUNCTION_COUNT` (file) in E, per
//! build profile. Expected values are hand-derived in
//! `tests/fixtures/c/nesting/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

/// The fixture project, by a plain absolute path (see `statement_count.rs`).
fn project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/nesting")
}

fn database(tree: &Fixture, name: &str, files: &[&str], defines: &[&str]) -> String {
    let entries: Vec<Value> = files
        .iter()
        .map(|file| {
            let mut arguments = vec!["clang", "-Iinclude"];
            arguments.extend(defines);
            arguments.extend(["-c", file]);
            json!({
                "directory": project().to_str().unwrap(),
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

fn lcm(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap()
}

/// One value in short: the number, the reason, or `-` when there is none.
fn cell(entity: &Value, metric: &str, scope: &str, profile: Option<&str>) -> String {
    let found: Vec<_> = entity["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| {
            v["metric_id"] == metric
                && v["scope"] == scope
                && v["build_profile_id"].as_str() == profile
        })
        .collect();
    match found.as_slice() {
        [] => "-".to_owned(),
        [value] if value["availability"] == "available" => value["value"].to_string(),
        [value] => value["unavailable_reason"].as_str().unwrap().to_owned(),
        _ => panic!("{metric} {scope} {profile:?}: more than one value"),
    }
}

const TUD: &str = "translation_unit_dependent";

/// 契約: ADR-041。Eの`NESTING_DEPTH`は展開後のASTの入れ子（マクロが隠すループも数える、
/// `else if`は同じ深さ、`while`の条件の文式の中の`if`はその本体と同じ深さ）で、可用性は同じ関数・構成の
/// `E_COMPLEXITY`と同じ。Eの`FUNCTION_COUNT`は構成ごとに、その構成でコンパイルされたと
/// 分かる関数の数で、どのunitも読まない構成では`missing_build_profile`、関数がなければ0、Eを差し止めた誤りでは
/// その理由、翻訳単位で違う関数があれば`unknown`。`lcm report`のファイル行も同じ数。
#[test]
fn nesting_and_function_count_in_e() {
    let cache_tree = capture_fixture::Fixture::new();
    let tree = Fixture::new();
    let p = database(&tree, "p", &["a.c", "b.c", "c.c", "d.c"], &[]);
    let q = database(&tree, "q", &["b.c"], &["-DWIDE"]);
    let db = tree.0.join("n.sqlite");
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
    let mut functions = Vec::new();
    let mut files = Vec::new();
    for file in json["result"]["files"].as_array().unwrap() {
        let path = file["path"].as_str().unwrap();
        for function in file["functions"].as_array().unwrap() {
            let name = function["name"].as_str().unwrap();
            let nesting = |scope, profile| cell(function, "NESTING_DEPTH", scope, profile);
            functions.push(format!(
                "{path} {name} | S {} | p {} | q {}",
                nesting("S", None),
                nesting("E", Some("p")),
                nesting("E", Some("q")),
            ));
            // The depth is unavailable exactly when E_COMPLEXITY is, for its reason.
            for profile in ["p", "q"] {
                let complexity = cell(function, "E_COMPLEXITY", "E", Some(profile));
                if complexity.parse::<i64>().is_err() {
                    assert_eq!(nesting("E", Some(profile)), complexity, "{path} {name}");
                }
            }
        }
        let count = |scope, profile| cell(file, "FUNCTION_COUNT", scope, profile);
        files.push(format!(
            "{path} | S {} | p {} | q {}",
            count("S", None),
            count("E", Some("p")),
            count("E", Some("q")),
        ));
    }
    let inner = functions
        .iter()
        .position(|f| f.starts_with("a.c inner "))
        .unwrap();
    // The S depth of `inner` is not part of this contract.
    let inner_s = functions[inner].split(" | ").nth(1).unwrap().to_owned();
    assert_eq!(
        functions,
        [
            "a.c hidden | S 1 | p 2 | q missing_build_profile".to_owned(),
            "a.c chain | S 2 | p 2 | q missing_build_profile".to_owned(),
            format!("a.c inner | {inner_s} | p 2 | q missing_build_profile"),
            "a.c flat | S 0 | p 0 | q missing_build_profile".to_owned(),
            "b.c extra | S 0 | p not_applicable | q 0".to_owned(),
            "b.c base | S 0 | p 0 | q 0".to_owned(),
            "c.c lost | S 0 | p missing_header | q missing_build_profile".to_owned(),
            "include/h.h widened | S 0 | p 0 | q 0".to_owned(),
            "include/h.h shared | S 0 | p 0 | q 0".to_owned(),
            format!("include/h.h twisted | S 0 | p {TUD} | q 0"),
        ]
    );
    assert_eq!(
        files,
        [
            "a.c | S 4 | p 4 | q missing_build_profile".to_owned(),
            "b.c | S 2 | p 1 | q 2".to_owned(),
            "c.c | S 1 | p missing_header | q missing_build_profile".to_owned(),
            "d.c | S 0 | p 0 | q missing_build_profile".to_owned(),
            format!("include/h.h | S 3 | p {TUD} | q 3"),
        ]
    );

    // The report's file rows carry the same counts; an available E count is the
    // number of the profile's function rows that are not `not_applicable`.
    let report = |args: &[&str]| -> Value {
        let mut all = vec!["report", "--db", db.to_str().unwrap()];
        all.extend(args);
        let out = lcm(&all);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let by_file = report(&["--group-by", "file", "--metric", "FUNCTION_COUNT"]);
    let rows: Vec<_> = by_file["result"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            format!(
                "{} {} {} | {} | {}",
                row["group"]["path"].as_str().unwrap(),
                row["group"]["scope"].as_str().unwrap(),
                row["group"]["build_profile_id"].as_str().unwrap_or("-"),
                row["stats"]["sum"],
                row["unavailable_reason"],
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            "a.c S - | 4 | null",
            "a.c E p | 4 | null",
            "a.c E q | null | \"not_applicable\"",
            "b.c S - | 2 | null",
            "b.c E p | 1 | null",
            "b.c E q | 2 | null",
            "c.c S - | 1 | null",
            "c.c E p | null | \"missing_header\"",
            "c.c E q | null | \"not_applicable\"",
            "d.c S - | 0 | null",
            "d.c E p | 0 | null",
            "d.c E q | null | \"not_applicable\"",
            "include/h.h S - | 3 | null",
            "include/h.h E p | null | \"translation_unit_dependent\"",
            "include/h.h E q | 3 | null",
        ]
    );
    let by_function = report(&["--group-by", "function", "--metric", "E_COMPLEXITY"]);
    for (path, profile, count) in [
        ("a.c", "p", 4),
        ("b.c", "p", 1),
        ("b.c", "q", 2),
        ("d.c", "p", 0),
    ] {
        let compiled = by_function["result"]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| {
                row["group"]["path"] == path
                    && row["group"]["build_profile_id"] == profile
                    && row["availability"] != "not_applicable"
            })
            .count();
        assert_eq!(compiled, count, "{path} {profile}");
    }
}
