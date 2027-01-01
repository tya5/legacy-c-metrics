//! ADR-060: `HEADER_COUPLING` and `MACRO_COUPLING` per file and profile.
//! Expected values are hand-derived in `tests/fixtures/c/coupling/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

const METRICS: [&str; 2] = ["HEADER_COUPLING", "MACRO_COUPLING"];

/// The fixture directory, by a plain absolute path.
fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/coupling")
}

fn project() -> PathBuf {
    fixture().join("project")
}

/// A compilation database of `files`, each with `-DEXTRA=1` and the include
/// directory outside the root.
fn database(tree: &Fixture, name: &str, files: &[&str]) -> String {
    let entries: Vec<Value> = files
        .iter()
        .map(|file| {
            json!({
                "directory": project().to_str().unwrap(),
                "file": file,
                "arguments": ["clang", "-c", "-DEXTRA=1", "-I../outside", file],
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

/// The file's value of `metric` in `profile`: the number or the reason.
fn cell(file: &Value, metric: &str, profile: &str) -> String {
    let found: Vec<_> = file["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["metric_id"] == metric && v["build_profile_id"] == profile)
        .collect();
    let [value] = found.as_slice() else {
        panic!("{metric} {profile}: {found:?}");
    };
    assert_eq!(value["scope"], "I", "{metric}");
    assert_eq!(value["entity_kind"], "file", "{metric}");
    if value["availability"] == "available" {
        value["value"].to_string()
    } else {
        value["unavailable_reason"].as_str().unwrap().to_owned()
    }
}

/// 契約: ADR-060と補足。`HEADER_COUPLING`はその構成でファイルを読んだ翻訳単位（主
/// ファイルの翻訳単位を除く）の数で、どの翻訳単位も読まなければ`missing_build_profile`、
/// それ以外で構成の翻訳単位のどれかが失敗していれば利用不可（`INCLUDE_FAN_IN`と同じ。理由は
/// ADR-115: 自分の単位の失敗ならその理由、ほかは`incomplete_translation_unit`）。
/// `MACRO_COUPLING`はファイルに書かれた位置（`#if`の式・置換リストを含む）で展開された、
/// 別の解析したファイルに定義があるマクロの定義のファイルの異なる数で（`-D`・組み込み・
/// rootの外は数えない）、可用性は`FUNCTION_COUNT`のE、翻訳単位で集合が違うヘッダーは
/// `translation_unit_dependent`。
/// `lcm report`は`--group-by file`の行だけを出す。
#[test]
fn coupling_per_profile() {
    let tree = Fixture::new();
    let p = database(&tree, "p", &["a.c", "b.c", "c.c"]);
    let q = database(&tree, "q", &["a.c", "b.c", "bad.c"]);
    let db = tree.0.join("s.sqlite");
    let out = lcm(&[
        "analyze",
        "--cache-dir",
        tree.0.join("cache").to_str().unwrap(),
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
    let mut values = Vec::new();
    for file in json["result"]["files"].as_array().unwrap() {
        let path = file["path"].as_str().unwrap();
        for profile in ["p", "q"] {
            let cells: Vec<String> = METRICS
                .iter()
                .map(|metric| cell(file, metric, profile))
                .collect();
            values.push(format!("{path} {profile} | {}", cells.join(", ")));
        }
    }
    values.sort();
    let missing = "missing_build_profile";
    let failed = "frontend_error";
    let other = "incomplete_translation_unit";
    let expected = [
        "a.c p | 0, 1".to_owned(),
        format!("a.c q | {other}, 1"),
        "b.c p | 0, 1".to_owned(),
        format!("b.c q | {other}, 1"),
        format!("bad.c p | {missing}, {missing}"),
        format!("bad.c q | {failed}, {failed}"),
        "c.c p | 0, 2".to_owned(),
        format!("c.c q | {missing}, {missing}"),
        "config.h p | 3, 0".to_owned(),
        format!("config.h q | {other}, {failed}"),
        "tagged.h p | 2, translation_unit_dependent".to_owned(),
        format!("tagged.h q | {other}, 1"),
        "util.h p | 2, 1".to_owned(),
        format!("util.h q | {other}, {failed}"),
    ];
    assert_eq!(values, expected);

    // ADR-017: `lcm report --group-by file` reads the stored values back and
    // gives each file's value as its row.
    let mut rows = Vec::new();
    for metric in METRICS {
        let out = lcm(&[
            "report",
            "--db",
            db.to_str().unwrap(),
            "--group-by",
            "file",
            "--metric",
            metric,
        ]);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        for row in report["result"]["rows"].as_array().unwrap() {
            rows.push(format!(
                "{metric} {} {} | {}",
                row["group"]["path"].as_str().unwrap(),
                row["group"]["build_profile_id"].as_str().unwrap(),
                if row["availability"] == "available" {
                    row["stats"]["sum"].to_string()
                } else {
                    row["unavailable_reason"].as_str().unwrap().to_owned()
                }
            ));
        }
    }
    rows.sort();
    let expected: Vec<String> = [
        "HEADER_COUPLING a.c p | 0",
        "HEADER_COUPLING a.c q | incomplete_translation_unit",
        "HEADER_COUPLING b.c p | 0",
        "HEADER_COUPLING b.c q | incomplete_translation_unit",
        "HEADER_COUPLING bad.c p | missing_build_profile",
        "HEADER_COUPLING bad.c q | frontend_error",
        "HEADER_COUPLING c.c p | 0",
        "HEADER_COUPLING c.c q | missing_build_profile",
        "HEADER_COUPLING config.h p | 3",
        "HEADER_COUPLING config.h q | incomplete_translation_unit",
        "HEADER_COUPLING tagged.h p | 2",
        "HEADER_COUPLING tagged.h q | incomplete_translation_unit",
        "HEADER_COUPLING util.h p | 2",
        "HEADER_COUPLING util.h q | incomplete_translation_unit",
        "MACRO_COUPLING a.c p | 1",
        "MACRO_COUPLING a.c q | 1",
        "MACRO_COUPLING b.c p | 1",
        "MACRO_COUPLING b.c q | 1",
        "MACRO_COUPLING bad.c p | missing_build_profile",
        "MACRO_COUPLING bad.c q | frontend_error",
        "MACRO_COUPLING c.c p | 2",
        "MACRO_COUPLING c.c q | missing_build_profile",
        "MACRO_COUPLING config.h p | 0",
        "MACRO_COUPLING config.h q | frontend_error",
        "MACRO_COUPLING tagged.h p | translation_unit_dependent",
        "MACRO_COUPLING tagged.h q | 1",
        "MACRO_COUPLING util.h p | 1",
        "MACRO_COUPLING util.h q | frontend_error",
    ]
    .map(str::to_owned)
    .to_vec();
    assert_eq!(rows, expected);

    // ADR-060: a coarser group needs the group graph, which is not built.
    for metric in METRICS {
        let out = lcm(&[
            "report",
            "--db",
            db.to_str().unwrap(),
            "--group-by",
            "directory",
            "--metric",
            metric,
        ]);
        assert_eq!(out.status.code(), Some(10), "{out:?}");
        let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            envelope["error"]["code"], "unsupported_aggregation",
            "{metric}"
        );
    }
}
