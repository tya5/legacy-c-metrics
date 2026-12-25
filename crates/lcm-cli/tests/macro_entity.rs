//! ADR-026: the macro definitions of the analyzed files and their values.
//! Expected values are hand-derived in `tests/fixtures/c/macros/README.md`.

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
        .join("tests/fixtures/c/macros/project")
}

/// A database whose entries are `(file, argv)` compiled in the project.
fn database(tree: &Fixture, name: &str, entries: &[(&str, &[&str])]) -> String {
    let entries: Vec<Value> = entries
        .iter()
        .map(|(file, argv)| {
            json!({"directory": project().to_str().unwrap(), "file": file, "arguments": argv})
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

const MAIN: &[&str] = &[
    "clang",
    "-DCMD=1",
    "-Iinclude",
    "-I../outside",
    "-c",
    "main.c",
];
const WIDE: &[&str] = &[
    "clang",
    "-DWIDE",
    "-DCMD=1",
    "-Iinclude",
    "-I../outside",
    "-c",
    "main.c",
];
const BROKEN: &[&str] = &[
    "clang",
    "-DBROKEN",
    "-DCMD=1",
    "-Iinclude",
    "-I../outside",
    "-c",
    "main.c",
];

fn wide(tree: &Fixture) -> String {
    database(
        tree,
        "wide",
        &[
            ("main.c", WIDE),
            ("one.c", &["clang", "-c", "one.c"]),
            ("two.c", &["clang", "-c", "two.c"]),
        ],
    )
}

fn lcm(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap()
}

fn analyze(args: &[&str]) -> Value {
    let root = project();
    let mut all = vec!["analyze", "--root", root.to_str().unwrap()];
    all.extend(args);
    let out = lcm(&all);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn file<'a>(json: &'a Value, path: &str) -> &'a Value {
    json["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == path)
        .unwrap_or_else(|| panic!("{path} is missing"))
}

/// A value in short: the count, `numerator/denominator`, or
/// `availability/reason`.
fn cell(value: &Value) -> String {
    if value["availability"] != "available" {
        return format!(
            "{}/{}",
            value["availability"].as_str().unwrap(),
            value["unavailable_reason"].as_str().unwrap()
        );
    }
    match (&value["numerator"], &value["denominator"]) {
        (Value::Null, Value::Null) => value["value"].to_string(),
        (numerator, denominator) => format!("{numerator}/{denominator}"),
    }
}

/// A definition's values: `M_PARAMETER_COUNT`, then per profile in input
/// order `M_REFERENCE_COUNT`, `M_UNRESOLVED_EXPANSION_COUNT`,
/// `MACRO_TRACE_COVERAGE`. Its other values are the ADR-029 ones, once per
/// profile (their values are the contract of `macro_expansion.rs`).
fn cells(definition: &Value, profiles: &[&str]) -> Vec<String> {
    let values = definition["values"].as_array().unwrap();
    for value in values {
        assert_eq!(value["scope"], "M");
        assert_eq!(value["entity_kind"], "macro");
        assert_eq!(value["entity_id"], definition["id"]);
    }
    let of = |metric: &str, profile: Option<&str>| {
        let found: Vec<_> = values
            .iter()
            .filter(|v| v["metric_id"] == metric && v["build_profile_id"] == json!(profile))
            .collect();
        assert_eq!(
            found.len(),
            1,
            "{metric} {profile:?} of {}",
            definition["id"]
        );
        cell(found[0])
    };
    let mut cells = vec![of("M_PARAMETER_COUNT", None)];
    for profile in profiles {
        for metric in [
            "M_REFERENCE_COUNT",
            "M_UNRESOLVED_EXPANSION_COUNT",
            "MACRO_TRACE_COVERAGE",
        ] {
            cells.push(of(metric, Some(profile)));
        }
    }
    for profile in profiles {
        for metric in [
            "M_EXPANSION_TOKENS",
            "M_SOURCE_EXPANSION_RATIO",
            "M_EXPANSION_DEPTH",
            "M_CONTROL_CONTRIBUTION",
        ] {
            of(metric, Some(profile));
        }
    }
    assert_eq!(
        values.len(),
        cells.len() + 4 * profiles.len(),
        "{}",
        definition["id"]
    );
    cells
}

const NA: &str = "not_applicable/not_applicable";
const MISSING: &str = "not_available/missing_build_profile";
const FAILED: &str = "not_available/frontend_error";
const DEPENDENT: &str = "unknown/translation_unit_dependent";

/// (path, name token [line, col], name, kind, source range end, values as
/// `cells` gives them for the profiles wide, narrow, broken).
type Expected = (
    &'static str,
    [u32; 2],
    &'static str,
    &'static str,
    [u32; 2],
    [&'static str; 10],
);

/// 契約: ADR-026。解析対象ファイルの`#define`がそれぞれ定義エンティティになり、
/// 全アーム・同名の再定義を含む。`M_PARAMETER_COUNT`は構成なし（`...`と`name...`は1つ）。
/// 構成ごとの`M_REFERENCE_COUNT`は書かれた呼び出し位置の異なる数で、`#if`式の展開を含み、
/// `defined`・`#ifdef`・`#ifndef`・`#undef`を含まず、別マクロの置換リストの参照は書かれた
/// 位置で1回、複数の翻訳単位の同じ位置も1回。どの構成の定義が有効かは構成ごとに変わる。
/// `--root`の外・コマンドラインの定義はエンティティにならず、`--root`の外に書かれた参照は
/// 数えない。可否は missing_build_profile / not_applicable / 最初の翻訳単位の理由。
/// `MACRO_TRACE_COVERAGE`は置換リストに綴られたE点と帰属した未解決点の比率で、
/// 関数の寄与が翻訳単位で違えば unknown/translation_unit_dependent。
#[test]
fn macro_definitions_carry_their_values_per_profile() {
    let tree = Fixture::new();
    let wide = wide(&tree);
    let narrow = database(&tree, "narrow", &[("main.c", MAIN)]);
    let broken = database(&tree, "broken", &[("main.c", BROKEN)]);
    let json = analyze(&[
        "--compile-commands",
        &format!("wide={wide}"),
        "--compile-commands",
        &format!("narrow={narrow}"),
        "--compile-commands",
        &format!("broken={broken}"),
    ]);
    let profiles = ["wide", "narrow", "broken"];
    let expected: [Expected; 12] = [
        (
            "main.c",
            [1, 9],
            "LEVEL",
            "object_like",
            [1, 15],
            [NA, "1", "0", NA, "1", "0", NA, FAILED, FAILED, FAILED],
        ),
        (
            "main.c",
            [16, 9],
            "LOCAL",
            "function_like",
            [16, 45],
            [
                "1", "1", "0", "2/2", "1", "0", "2/2", FAILED, FAILED, FAILED,
            ],
        ),
        (
            "two.c",
            [1, 9],
            "TWO",
            "object_like",
            [1, 11],
            [
                NA, "0", "0", NA, MISSING, MISSING, MISSING, MISSING, MISSING, MISSING,
            ],
        ),
        (
            "include/limits.h",
            [2, 9],
            "LIMITS_H",
            "object_like",
            [2, 16],
            [NA, "0", "0", NA, "0", "0", NA, FAILED, FAILED, FAILED],
        ),
        (
            "include/limits.h",
            [5, 9],
            "WIDTH",
            "object_like",
            [5, 16],
            [NA, "2", "0", NA, NA, NA, NA, FAILED, FAILED, FAILED],
        ),
        (
            "include/limits.h",
            [7, 9],
            "WIDTH",
            "object_like",
            [7, 16],
            [NA, NA, NA, NA, "2", "0", NA, FAILED, FAILED, FAILED],
        ),
        (
            "include/limits.h",
            [10, 9],
            "INNER",
            "function_like",
            [10, 30],
            [
                "1", "1", "0", "2/2", "1", "0", "2/2", FAILED, FAILED, FAILED,
            ],
        ),
        (
            "include/limits.h",
            [11, 9],
            "OUTER",
            "function_like",
            [11, 25],
            ["1", "2", "0", NA, "2", "0", NA, FAILED, FAILED, FAILED],
        ),
        (
            "include/limits.h",
            [12, 9],
            "LOG",
            "function_like",
            [12, 46],
            ["2", "1", "0", NA, "1", "0", NA, FAILED, FAILED, FAILED],
        ),
        (
            "include/limits.h",
            [13, 9],
            "NAMED",
            "function_like",
            [13, 35],
            ["1", "1", "0", NA, "1", "0", NA, FAILED, FAILED, FAILED],
        ),
        (
            "include/limits.h",
            [14, 9],
            "UNUSED_MACRO",
            "object_like",
            [14, 22],
            [NA, "0", "0", NA, "0", "0", NA, FAILED, FAILED, FAILED],
        ),
        (
            "shared.h",
            [1, 9],
            "D",
            "function_like",
            [1, 26],
            [
                "1", "4", "0", DEPENDENT, MISSING, MISSING, MISSING, MISSING, MISSING, MISSING,
            ],
        ),
    ];
    let mut actual = Vec::new();
    for file in json["result"]["files"].as_array().unwrap() {
        let path = file["path"].as_str().unwrap();
        let definitions = file["macros"].as_array().unwrap();
        // The same set as M_DEFINITION_COUNT.
        let count = file["values"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["metric_id"] == "M_DEFINITION_COUNT")
            .unwrap();
        assert_eq!(count["value"], definitions.len(), "{path}");
        for definition in definitions {
            // The ID is (path, the name token's [line, col]), compact.
            let id = definition["id"].as_str().unwrap();
            let (at, position): (String, [u32; 2]) = serde_json::from_str(id).unwrap();
            assert_eq!(at, path);
            assert_eq!(id, serde_json::to_string(&(path, position)).unwrap());
            // Every definition here starts its line.
            assert_eq!(definition["source_range"]["start"], json!([position[0], 1]));
            let end: [u32; 2] =
                serde_json::from_value(definition["source_range"]["end"].clone()).unwrap();
            actual.push((
                path.to_owned(),
                position,
                definition["name"].as_str().unwrap().to_owned(),
                definition["kind"].as_str().unwrap().to_owned(),
                end,
                cells(definition, &profiles),
            ));
        }
    }
    let expected: Vec<_> = expected
        .iter()
        .map(|(path, position, name, kind, end, cells)| {
            (
                (*path).to_owned(),
                *position,
                (*name).to_owned(),
                (*kind).to_owned(),
                *end,
                cells
                    .iter()
                    .map(|cell| (*cell).to_owned())
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    assert_eq!(actual, expected);
    // one.c defines nothing; nothing outside the root or on the command line
    // (OUTSIDE_FLAG, CMD, WIDE) is a definition.
    assert_eq!(file(&json, "one.c")["macros"], json!([]));
}

/// 契約: ADR-026 補足。`exclude`したファイルは解析対象ではないので、そこに書かれた参照は
/// 数えない（`LEVEL`の参照は`include/limits.h`にだけ書かれている）。
#[test]
fn references_written_in_excluded_files_are_not_counted() {
    let tree = Fixture::new();
    let wide = wide(&tree);
    let config = tree.write("lcm.toml", b"[analysis]\nexclude = [\"include/**\"]\n");
    let json = analyze(&[
        "--config",
        config.to_str().unwrap(),
        "--compile-commands",
        &format!("wide={wide}"),
    ]);
    assert_eq!(json["result"]["excluded_file_count"], 1);
    let paths: Vec<_> = json["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, ["main.c", "one.c", "two.c", "shared.h"]);
    let main = file(&json, "main.c");
    let level = &main["macros"][0];
    assert_eq!(level["name"], "LEVEL");
    assert_eq!(cells(level, &["wide"]), [NA, "0", "0", NA]);
    let local = &main["macros"][1];
    assert_eq!(local["name"], "LOCAL");
    assert_eq!(cells(local, &["wide"]), ["1", "1", "0", "2/2"]);
}

/// 契約: ADR-026・ADR-029（Issue #62）。`lcm report`はマクロ定義の値を集計しない。
/// ファイルの値の集計は定義の同名の値を含まず（定義ごとの`M_UNRESOLVED_EXPANSION_COUNT`は
/// 数えない）、定義にだけ値がある指標（ADR-029の4指標を含む）は未対応の集計。
#[test]
fn report_does_not_aggregate_macro_definition_values() {
    let tree = Fixture::new();
    let wide = wide(&tree);
    let narrow = database(&tree, "narrow", &[("main.c", MAIN)]);
    let db = tree.0.join("m.sqlite");
    analyze(&[
        "--db",
        db.to_str().unwrap(),
        "--compile-commands",
        &format!("wide={wide}"),
        "--compile-commands",
        &format!("narrow={narrow}"),
    ]);
    let db = db.to_str().unwrap();
    let out = lcm(&[
        "report",
        "--db",
        db,
        "--group-by",
        "repository",
        "--metric",
        "M_UNRESOLVED_EXPANSION_COUNT",
    ]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    let rows: Vec<_> = report["result"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["group"]["build_profile_id"]
                    .as_str()
                    .unwrap()
                    .to_owned(),
                row["evidence"]["measured_count"].as_i64().unwrap(),
                row["evidence"]["excluded_count"].as_i64().unwrap(),
                row["stats"]["sum"].clone(),
            )
        })
        .collect();
    // Five files; narrow reads main.c and include/limits.h only.
    assert_eq!(
        rows,
        [
            ("wide".to_owned(), 5, 0, json!(0)),
            ("narrow".to_owned(), 2, 3, json!(0)),
        ]
    );
    for metric in [
        "M_REFERENCE_COUNT",
        "M_PARAMETER_COUNT",
        "M_EXPANSION_TOKENS",
        "M_SOURCE_EXPANSION_RATIO",
        "M_EXPANSION_DEPTH",
        "M_CONTROL_CONTRIBUTION",
    ] {
        let out = lcm(&[
            "report",
            "--db",
            db,
            "--group-by",
            "file",
            "--metric",
            metric,
        ]);
        assert_eq!(out.status.code(), Some(10), "{metric}: {out:?}");
        let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            envelope["error"]["code"], "unsupported_aggregation",
            "{metric}"
        );
        assert_eq!(
            envelope["error"]["details"],
            json!({"option": "metric", "value": metric}),
            "{metric}"
        );
    }
}
