//! ADR-030: STATEMENT_COUNT (E) per function and the statement and
//! expression contributions of the macro definitions per profile. Expected
//! values are hand-derived in `tests/fixtures/c/statements/README.md`.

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
        .join("tests/fixtures/c/statements")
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
fn cell(entity: &Value, metric: &str, profile: &str, scope: &str) -> String {
    let found: Vec<_> = entity["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["metric_id"] == metric && v["build_profile_id"] == profile)
        .collect();
    assert_eq!(found.len(), 1, "{metric} {profile}");
    let value = found[0];
    assert_eq!(value["scope"], scope, "{metric}");
    if value["availability"] != "available" {
        return value["unavailable_reason"].as_str().unwrap().to_owned();
    }
    value["value"].to_string()
}

const TUD: &str = "translation_unit_dependent";
const MISSING: &str = "missing_build_profile";
const UNRESOLVED: &str = "unresolved_effective_structure";

/// 契約: ADR-030と補足。E の`STATEMENT_COUNT`は関数の展開後ASTの文（複合文・空文・
/// ラベル・case・default を除き、文の位置の式は式文、宣言は1つで1、for の初期化の宣言も
/// 1、式の初期化は0）。マクロ定義の`M_STATEMENT_CONTRIBUTION`は最初のトークンの、
/// `M_EXPRESSION_CONTRIBUTION`は演算子のトークンのspellingがその置換リストにある数で、
/// 実引数に書いた演算子はソースのもの。関数のEが使える翻訳単位から関数ごとに一度数え、
/// 翻訳単位で違えば translation_unit_dependent。ファイルの文数は`lcm report`の和。
#[test]
fn statements_and_contributions_per_profile() {
    let cache_tree = capture_fixture::Fixture::new();
    let tree = Fixture::new();
    let p = database(&tree, "p", &["a.c", "b.c"]);
    let q = database(&tree, "q", &["b.c"]);
    let db = tree.0.join("s.sqlite");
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
    let mut macros = Vec::new();
    for file in json["result"]["files"].as_array().unwrap() {
        let path = file["path"].as_str().unwrap();
        for function in file["functions"].as_array().unwrap() {
            let name = function["name"].as_str().unwrap();
            let [p, q] = ["p", "q"].map(|profile| cell(function, "STATEMENT_COUNT", profile, "E"));
            functions.push(format!("{path} {name} | {p} | {q}"));
        }
        for definition in file["macros"].as_array().unwrap() {
            let name = definition["name"].as_str().unwrap();
            for profile in ["p", "q"] {
                let statements = cell(definition, "M_STATEMENT_CONTRIBUTION", profile, "M");
                let expressions = cell(definition, "M_EXPRESSION_CONTRIBUTION", profile, "M");
                macros.push(format!(
                    "{path} {name} | {profile} | {statements} | {expressions}"
                ));
            }
        }
    }
    // (function, p, q)
    let expected_functions = [
        ("a.c kinds", "12", MISSING),
        ("a.c loops", "9", MISSING),
        ("a.c guarded", "7", MISSING),
        ("a.c odd", UNRESOLVED, MISSING),
        ("b.c g", "3", "3"),
        ("include/s.h scaled", "1", "1"),
        ("include/s.h stepped", TUD, "2"),
    ]
    .map(|row| [row.0, row.1, row.2].join(" | "));
    assert_eq!(functions, expected_functions);
    // (definition, profile, statements, expressions)
    let expected_macros = [
        ("a.c SCALE", "p", "0", "0"),
        ("a.c SCALE", "q", MISSING, MISSING),
        ("a.c STEP", "p", "0", TUD),
        ("a.c STEP", "q", MISSING, MISSING),
        ("b.c SCALE", "p", "0", "0"),
        ("b.c SCALE", "q", "0", "0"),
        ("b.c STEP", "p", "0", TUD),
        ("b.c STEP", "q", "0", "1"),
        ("include/s.h CHECK", "p", "6", "0"),
        ("include/s.h CHECK", "q", "2", "0"),
        ("include/s.h TWICE", "p", "0", TUD),
        ("include/s.h TWICE", "q", "0", "1"),
        ("include/s.h INC", "p", "0", "1"),
        ("include/s.h INC", "q", "0", "0"),
        ("include/s.h PICK", "p", "0", "7"),
        ("include/s.h PICK", "q", "0", "0"),
        ("include/s.h COUNT", "p", "0", "1"),
        ("include/s.h COUNT", "q", "0", "0"),
        ("include/s.h UNUSED", "p", "0", "0"),
        ("include/s.h UNUSED", "q", "0", "0"),
    ]
    .map(|row| [row.0, row.1, row.2, row.3].join(" | "));
    assert_eq!(macros, expected_macros);

    // A file's statements are the sum of its functions' (unique_source_additive),
    // for S without a profile and for E per profile; an unknown function leaves
    // the sum unknown.
    let out = lcm(&[
        "report",
        "--db",
        db.to_str().unwrap(),
        "--group-by",
        "file",
        "--metric",
        "STATEMENT_COUNT",
    ]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    let rows: Vec<_> = report["result"]["rows"]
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
            "a.c S - | 25 | null",
            "a.c E p | null | \"unresolved_effective_structure\"",
            "a.c E q | null | \"not_applicable\"",
            "b.c S - | 1 | null",
            "b.c E p | 3 | null",
            "b.c E q | 3 | null",
            "include/s.h S - | 3 | null",
            "include/s.h E p | null | \"translation_unit_dependent\"",
            "include/s.h E q | 3 | null",
        ]
    );
}

/// The S-side fixture: no build profile, read without expansion.
fn source_project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/statements_source")
}

/// The functions of `statements_source/statements.c` with their S value, and
/// their E value under profile `p` when a compile database is given.
fn source_functions(profile: Option<&str>) -> Vec<(String, String, Option<String>)> {
    let cache_tree = capture_fixture::Fixture::new();
    let mut command = Command::new(env!("CARGO_BIN_EXE_lcm"));
    command
        .args(["analyze", "--cache-dir", cache_tree.0.to_str().unwrap()])
        .args(["--root", source_project().to_str().unwrap()]);
    let tree = Fixture::new();
    if profile.is_some() {
        let database = tree.write(
            "p/compile_commands.json",
            json!([{
                "directory": source_project().to_str().unwrap(),
                "file": "statements.c",
                "arguments": ["clang", "-c", "statements.c"],
            }])
            .to_string()
            .as_bytes(),
        );
        command.args([
            "--compile-commands",
            &format!("p={}", database.to_str().unwrap()),
        ]);
    }
    let output = command
        .arg(source_project().join("statements.c"))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
    envelope["result"]["files"][0]["functions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|function| {
            let values = function["values"].as_array().unwrap();
            let of = |scope: &str| {
                let mut matching = values
                    .iter()
                    .filter(|v| v["metric_id"] == "STATEMENT_COUNT" && v["scope"] == scope);
                let value = matching.next();
                assert!(matching.next().is_none());
                value.map(|v| {
                    if v["availability"] == "available" {
                        v["value"].to_string()
                    } else {
                        v["unavailable_reason"].as_str().unwrap().to_owned()
                    }
                })
            };
            let s = values
                .iter()
                .find(|v| v["metric_id"] == "STATEMENT_COUNT" && v["scope"] == "S")
                .expect("S STATEMENT_COUNT");
            assert_eq!(s["build_profile_id"], Value::Null);
            assert_eq!(s["formula_version"], "STATEMENT_COUNT/v1");
            (
                function["name"].as_str().unwrap().to_owned(),
                of("S").unwrap(),
                of("E"),
            )
        })
        .collect()
}

/// 契約: ADR-030のS。構成なしで、展開前のトークンから全条件アームの記述を数える。
/// 文式は追わず、その関数だけがunknown。手導出は`statements_source/README.md`。
#[test]
fn source_statement_count_matches_the_hand_derivation() {
    let expected = [
        ("declarations", "8"),
        ("control", "15"),
        ("loops", "24"),
        ("blocks", "2"),
        ("empty", "0"),
        ("machine", "2"),
        ("macros", "4"),
        ("arms", "5"),
        ("partial", "3"),
        ("roles", "2"),
        ("unknown", "unproven_source_structure"),
        ("kept", "1"),
    ];
    let actual: Vec<_> = source_functions(None)
        .into_iter()
        .map(|(name, s, e)| {
            assert_eq!(e, None, "{name}: no profile, no E");
            (name, s)
        })
        .collect();
    let expected: Vec<_> = expected
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    assert_eq!(actual, expected);
}

/// 契約: ADR-030の補足。マクロのないコードでは、SとEの`STATEMENT_COUNT`は同じ値。
/// マクロや条件アームのある関数は、SがすべてのアームとマクロのままEと離れてよい。
#[test]
fn source_and_effective_statement_counts_agree_without_macros() {
    let functions = source_functions(Some("p"));
    let mut checked = Vec::new();
    for (name, s, e) in &functions {
        if [
            "declarations",
            "control",
            "loops",
            "blocks",
            "empty",
            "machine",
        ]
        .contains(&name.as_str())
        {
            assert_eq!(Some(s), e.as_ref(), "{name}");
            checked.push(name.as_str());
        }
    }
    assert_eq!(checked.len(), 6);
}
