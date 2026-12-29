//! ADR-032: the redefinitions and unused definitions of each file and the
//! multiple evaluation and side effects of each macro definition. Expected
//! values are hand-derived in `tests/fixtures/c/macro_quality/README.md`.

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
        .join("tests/fixtures/c/macro_quality")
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

/// One M value in short: the count or the reason. `profile` is `None` for a
/// value without a profile.
fn cell(entity: &Value, metric: &str, profile: Option<&str>) -> String {
    let found: Vec<_> = entity["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["metric_id"] == metric && v["build_profile_id"].as_str() == profile)
        .collect();
    assert_eq!(found.len(), 1, "{metric} {profile:?}");
    let value = found[0];
    assert_eq!(value["scope"], "M", "{metric}");
    if value["availability"] != "available" {
        return value["unavailable_reason"].as_str().unwrap().to_owned();
    }
    value["value"].to_string()
}

const MISSING: &str = "missing_build_profile";
const NA: &str = "not_applicable";
const UNPROVEN: &str = "unproven_source_structure";

/// 契約: ADR-032と補足。`M_MULTIPLE_EVALUATION_COUNT`は置換リストで`#`・`##`の
/// オペランドでない位置に2回以上書かれた仮引数（`__VA_ARGS__`を含む）の数。
/// `M_SIDE_EFFECT_COUNT`はその仮引数への実引数に代入・`++`・`--`・呼び出しの形
/// （キーワードでない識別子の直後の`(`）がある呼び出し位置の数。
/// `M_REDEFINITION_COUNT`は構成のどれかの翻訳単位で`-Wmacro-redefined`の対象に
/// なった`#define`の数（同一の再定義と`#undef`後は数えない）。`M_UNUSED_COUNT`は
/// 構成が飛ばさず、参照がなく、`defined`・`#ifdef`・`#ifndef`・`#elifdef`のどれも
/// 見つけなかった定義の数で、Clangが認めたinclude guardの定義は調べられたものとし、
/// 既定値の形（`#ifndef N`／`#define N`）は参照されなければ未使用。
#[test]
fn macro_quality_per_file_and_definition() {
    let cache_tree = capture_fixture::Fixture::new();
    let tree = Fixture::new();
    let p = database(&tree, "p", &["a.c", "b.c"]);
    let q = database(&tree, "q", &["b.c"]);
    let db = tree.0.join("m.sqlite");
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
    // select.h's `#elifdef` is an #elif arm (ADR-034): every file is complete
    // (the result is partial only for OPEN's unknown multiple evaluation).
    for file in json["result"]["files"].as_array().unwrap() {
        assert_eq!(file["analysis_status"], "complete", "{}", file["path"]);
    }
    let mut files = Vec::new();
    let mut definitions = Vec::new();
    for file in json["result"]["files"].as_array().unwrap() {
        let path = file["path"].as_str().unwrap();
        let [rp, rq, up, uq] = [
            ("M_REDEFINITION_COUNT", "p"),
            ("M_REDEFINITION_COUNT", "q"),
            ("M_UNUSED_COUNT", "p"),
            ("M_UNUSED_COUNT", "q"),
        ]
        .map(|(metric, profile)| cell(file, metric, Some(profile)));
        files.push(format!("{path} | {rp} | {rq} | {up} | {uq}"));
        for definition in file["macros"].as_array().unwrap() {
            let name = definition["name"].as_str().unwrap();
            let multiple = cell(definition, "M_MULTIPLE_EVALUATION_COUNT", None);
            let [sp, sq] =
                ["p", "q"].map(|profile| cell(definition, "M_SIDE_EFFECT_COUNT", Some(profile)));
            definitions.push(format!("{path} {name} | {multiple} | {sp} | {sq}"));
        }
    }
    // (file, redefinitions p, q, unused p, q)
    let expected_files = [
        ("a.c", "2", MISSING, "1", MISSING),
        ("b.c", "0", "0", "0", "0"),
        ("include/conf.h", "1", "0", "0", "0"),
        ("include/guard.h", "0", "0", "1", "1"),
        ("include/select.h", "0", "0", "1", "1"),
    ]
    .map(|row| [row.0, row.1, row.2, row.3, row.4].join(" | "));
    assert_eq!(files, expected_files);
    // (definition, multiple evaluation, side effects p, q)
    let expected_definitions = [
        ("a.c SQ", "1", "3", MISSING),
        ("a.c SHOW", "0", "0", MISSING),
        ("a.c CAT", "0", "0", MISSING),
        ("a.c BOTH", "1", "1", MISSING),
        ("a.c MAX", "2", "1", MISSING),
        ("a.c NEXT", "0", "0", MISSING),
        ("a.c OPEN", UNPROVEN, NA, MISSING),
        ("a.c MODE", NA, "0", MISSING),
        ("a.c LIMIT", NA, "0", MISSING),
        ("a.c LIMIT", NA, "0", MISSING),
        ("a.c LIMIT", NA, "0", MISSING),
        ("a.c LIMIT", NA, "0", MISSING),
        ("a.c LEVEL", NA, "0", MISSING),
        ("a.c FEATURE", NA, "0", MISSING),
        ("a.c OTHER", NA, "0", MISSING),
        ("a.c BUFSIZE_DEFAULT", NA, "0", MISSING),
        ("b.c MODE", NA, "0", "0"),
        ("b.c PICK_B", NA, "0", "0"),
        ("include/conf.h LEVEL", NA, "0", "0"),
        ("include/guard.h GUARD_H", NA, "0", "0"),
        ("include/guard.h MODE", NA, "0", "0"),
        ("include/guard.h SPARE", NA, "0", "0"),
        ("include/select.h PICKED", NA, NA, NA),
        ("include/select.h PICKED", NA, "0", "0"),
    ]
    .map(|row| [row.0, row.1, row.2, row.3].join(" | "));
    assert_eq!(definitions, expected_definitions);

    // ADR-031/032: multiple evaluation and side effects are unique-source
    // additive (the definitions' values summed per file); an unknown value
    // leaves the sum null (ADR-021).
    let report = |metric: &str| -> Value {
        let out = lcm(&[
            "report",
            "--db",
            db.to_str().unwrap(),
            "--group-by",
            "file",
            "--metric",
            metric,
        ]);
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let rows = |envelope: &Value| -> Vec<String> {
        envelope["result"]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                format!(
                    "{} {} | {} | {}",
                    row["group"]["path"].as_str().unwrap(),
                    row["group"]["build_profile_id"],
                    row["stats"]["sum"],
                    row["evidence"]["unknown_count"]
                )
            })
            .collect()
    };
    assert_eq!(
        rows(&report("M_SIDE_EFFECT_COUNT")),
        [
            "a.c \"p\" | 5 | 0",
            "a.c \"q\" | null | 0",
            "b.c \"p\" | 0 | 0",
            "b.c \"q\" | 0 | 0",
            "include/conf.h \"p\" | 0 | 0",
            "include/conf.h \"q\" | 0 | 0",
            "include/guard.h \"p\" | 0 | 0",
            "include/guard.h \"q\" | 0 | 0",
            "include/select.h \"p\" | 0 | 0",
            "include/select.h \"q\" | 0 | 0",
        ]
    );
    // Only a.c has function-like definitions; OPEN is unknown.
    assert_eq!(
        rows(&report("M_MULTIPLE_EVALUATION_COUNT")),
        [
            "a.c null | null | 1",
            "b.c null | null | 0",
            "include/conf.h null | null | 0",
            "include/guard.h null | null | 0",
            "include/select.h null | null | 0",
        ]
    );
    // ADR-094: redefinitions and unused definitions are distinct sets: a file
    // row is the file's stored value (the table above).
    assert_eq!(
        rows(&report("M_UNUSED_COUNT")),
        [
            "a.c \"p\" | 1 | 0",
            "a.c \"q\" | null | 0",
            "b.c \"p\" | 0 | 0",
            "b.c \"q\" | 0 | 0",
            "include/conf.h \"p\" | 0 | 0",
            "include/conf.h \"q\" | 0 | 0",
            "include/guard.h \"p\" | 1 | 0",
            "include/guard.h \"q\" | 1 | 0",
            "include/select.h \"p\" | 1 | 0",
            "include/select.h \"q\" | 1 | 0",
        ]
    );
}
