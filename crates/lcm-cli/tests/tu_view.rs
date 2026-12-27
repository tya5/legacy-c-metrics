//! ADR-058: the translation units that compiled each function, the values of a
//! header function per unit where the units disagree, and `lcm report
//! --group-by translation-unit`. Expected values are hand-derived in
//! `tests/fixtures/c/tu_view/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

/// The fixture project, by a plain absolute path: on Windows a canonical
/// (`\\?\`) directory would not resolve the units' includes.
fn project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/tu_view")
}

/// Analyze the fixture into `tree/t.sqlite`, with profile `p` or source-only;
/// returns the database and the envelope.
fn analyzed(tree: &Fixture, profile: bool) -> (PathBuf, Value) {
    let cache_tree = Fixture::new();
    let db = tree.0.join("t.sqlite");
    let mut command = Command::new(env!("CARGO_BIN_EXE_lcm"));
    command
        .args(["analyze", "--cache-dir", cache_tree.0.to_str().unwrap()])
        .arg("--root")
        .arg(project())
        .args(["--db", db.to_str().unwrap()]);
    if profile {
        let entries: Vec<Value> = ["a.c", "b.c", "c.c"]
            .iter()
            .map(|file| {
                json!({
                    "directory": project().to_str().unwrap(),
                    "file": file,
                    "arguments": ["clang", "-c", file],
                })
            })
            .collect();
        let database = tree.write(
            "p/compile_commands.json",
            serde_json::to_string(&entries).unwrap().as_bytes(),
        );
        command
            .arg("--compile-commands")
            .arg(format!("p={}", database.display()));
    } else {
        for file in ["a.c", "b.c", "c.c"] {
            command.arg(project().join(file));
        }
    }
    let out = command.output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    (db, serde_json::from_slice(&out.stdout).unwrap())
}

fn report_output(db: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(["report", "--db", db.to_str().unwrap()])
        .args(["--group-by", "translation-unit"])
        .args(args)
        .output()
        .unwrap()
}

fn function<'a>(envelope: &'a Value, path: &str, name: &str) -> &'a Value {
    envelope["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == path)
        .unwrap_or_else(|| panic!("{path} is missing"))["functions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|function| function["name"] == name)
        .unwrap_or_else(|| panic!("{name} is missing"))
}

/// `(value, availability)` of `metric` among `values` of profile `p`.
fn cell(values: &Value, metric: &str) -> (Option<i64>, String) {
    let value = values
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["metric_id"] == metric && v["build_profile_id"] == "p")
        .unwrap_or_else(|| panic!("{metric} is missing"));
    (
        value["value"].as_i64(),
        value["availability"].as_str().unwrap().to_owned(),
    )
}

fn available(value: i64) -> (Option<i64>, String) {
    (Some(value), "available".to_owned())
}

/// 契約: ADR-058。構成ごとに、関数をコンパイルした翻訳単位をパスの昇順で持つ。翻訳単位に
/// よって値が違う（translation_unit_dependent）ヘッダーの関数だけ、翻訳単位ごとのE・Dの
/// 値一式を持ち、一致する関数は持たない。値は`tu_view/README.md`で手で導いた。
#[test]
fn functions_keep_the_units_that_compiled_them_and_differing_values_per_unit() {
    let tree = Fixture::new();
    let (_, envelope) = analyzed(&tree, true);

    let varies = function(&envelope, "shared.h", "varies");
    assert_eq!(
        cell(&varies["values"], "E_COMPLEXITY"),
        (None, "unknown".to_owned())
    );
    let units = &varies["translation_units"];
    assert_eq!(units.as_array().unwrap().len(), 1);
    assert_eq!(units[0]["build_profile_id"], "p");
    assert_eq!(units[0]["translation_units"], json!(["a.c", "b.c"]));
    let own = units[0]["translation_unit_values"].as_array().unwrap();
    let seen: Vec<_> = own
        .iter()
        .map(|unit| {
            (
                unit["translation_unit"].as_str().unwrap(),
                cell(&unit["values"], "E_COMPLEXITY"),
                cell(&unit["values"], "E_CONDITIONAL_ACTIVE_COUNT"),
                cell(&unit["values"], "D_COMPLEXITY"),
            )
        })
        .collect();
    assert_eq!(
        seen,
        vec![
            ("a.c", available(3), available(1), available(0)),
            ("b.c", available(2), available(0), available(-1)),
        ]
    );

    let same = function(&envelope, "shared.h", "same");
    assert_eq!(cell(&same["values"], "E_COMPLEXITY"), available(2));
    assert_eq!(
        same["translation_units"],
        json!([{"build_profile_id": "p", "translation_units": ["a.c", "b.c"], "translation_unit_values": null}])
    );
    for (path, name) in [("a.c", "a"), ("b.c", "b"), ("c.c", "c")] {
        assert_eq!(
            function(&envelope, path, name)["translation_units"],
            json!([{"build_profile_id": "p", "translation_units": [path], "translation_unit_values": null}]),
            "{name}"
        );
    }
}

/// 契約: ADR-058。`--group-by translation-unit`のグループは構成ごとの翻訳単位一つで、
/// 主ファイルの関数と、読んだヘッダーの関数のその翻訳単位から見た値を、関数の値の集計と
/// 同じ規則で集計する。その翻訳単位が読まないヘッダーの関数は入らない。
#[test]
fn a_unit_group_holds_its_functions_as_the_unit_sees_them() {
    let tree = Fixture::new();
    let (db, _) = analyzed(&tree, true);
    let out = report_output(
        &db,
        &[
            "--metric",
            "E_COMPLEXITY,D_COMPLEXITY,E_CONDITIONAL_ACTIVE_COUNT",
            "--stats",
            "sum,min,max",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(envelope["result"]["group_by"], "translation_unit");
    let rows: Vec<_> = envelope["result"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            assert_eq!(row["group"]["entity"], "translation_unit");
            assert_eq!(row["group"]["build_profile_id"], "p");
            assert_eq!(row["availability"], "available", "{row}");
            let stat = |name: &str| row["stats"][name].as_i64().unwrap();
            (
                row["metric_id"].as_str().unwrap().to_owned(),
                row["group"]["path"].as_str().unwrap().to_owned(),
                [stat("sum"), stat("min"), stat("max"), stat("entity_count")],
            )
        })
        .collect();
    let expected = |metric: &str, rows: [(&str, [i64; 4]); 3]| {
        rows.map(|(path, stats)| (metric.to_owned(), path.to_owned(), stats))
    };
    let mut want = Vec::new();
    want.extend(expected(
        "E_COMPLEXITY",
        [
            ("a.c", [7, 2, 3, 3]),
            ("b.c", [5, 1, 2, 3]),
            ("c.c", [2, 2, 2, 1]),
        ],
    ));
    want.extend(expected(
        "D_COMPLEXITY",
        [
            ("a.c", [0, 0, 0, 3]),
            ("b.c", [-1, -1, 0, 3]),
            ("c.c", [0, 0, 0, 1]),
        ],
    ));
    want.extend(expected(
        "E_CONDITIONAL_ACTIVE_COUNT",
        [
            ("a.c", [1, 0, 1, 3]),
            ("b.c", [0, 0, 0, 3]),
            ("c.c", [0, 0, 0, 1]),
        ],
    ));
    assert_eq!(rows, want);
}

/// 契約: ADR-058。翻訳単位のグループは関数のE・Dの値だけを扱う。S・P・Iの指標、ヘッダーの
/// 関数の値が全翻訳単位の和集合である`PP_ACTIVE_BRANCH_COUNT`、構成のないスナップショット
/// は`unsupported_aggregation`。
#[test]
fn other_values_and_source_only_snapshots_are_not_aggregated_by_unit() {
    let tree = Fixture::new();
    let (db, _) = analyzed(&tree, true);
    for metric in ["S_COMPLEXITY", "PP_ACTIVE_BRANCH_COUNT", "FUNCTION_COUNT"] {
        let out = report_output(&db, &["--metric", metric]);
        assert_eq!(out.status.code(), Some(10), "{metric}: {out:?}");
        let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            envelope["error"]["code"], "unsupported_aggregation",
            "{metric}"
        );
    }
    let source_only = Fixture::new();
    let (db, _) = analyzed(&source_only, false);
    let out = report_output(&db, &["--metric", "E_COMPLEXITY"]);
    assert_eq!(out.status.code(), Some(10), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(envelope["error"]["code"], "unsupported_aggregation");
}
