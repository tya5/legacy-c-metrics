//! ADR-035: the include graph of each profile, stored as each file's
//! `includes`, and the five include metrics computed from it. Expected values
//! are hand-derived in `tests/fixtures/c/include_graph/README.md`.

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
        .join("tests/fixtures/c/include_graph")
}

/// A compilation database of `(file, port directory, extra flags)` entries.
fn database(tree: &Fixture, name: &str, entries: &[(&str, &str, &[&str])]) -> String {
    let entries: Vec<Value> = entries
        .iter()
        .map(|(file, port, flags)| {
            let mut arguments = vec!["clang", "-Iinclude", port];
            arguments.extend_from_slice(flags);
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

const METRICS: [&str; 5] = [
    "INCLUDE_COUNT",
    "INCLUDE_FAN_OUT",
    "RECURSIVE_INCLUDE_COUNT",
    "INCLUDE_FAN_IN",
    "CIRCULAR_INCLUDE_COUNT",
];

/// Each file's include values per profile in short (the count or the
/// reason), and its edges.
fn tables(json: &Value, profiles: &[&str]) -> (Vec<String>, Vec<String>) {
    let mut values = Vec::new();
    let mut edges = Vec::new();
    for file in json["result"]["files"].as_array().unwrap() {
        let path = file["path"].as_str().unwrap();
        for profile in profiles {
            let mut row = vec![format!("{path} {profile}")];
            for metric in METRICS {
                let found: Vec<_> = file["values"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|v| v["metric_id"] == metric && v["build_profile_id"] == *profile)
                    .collect();
                assert_eq!(found.len(), 1, "{path} {metric} {profile}");
                let value = found[0];
                assert_eq!(value["scope"], "I");
                row.push(if value["availability"] == "available" {
                    value["value"].to_string()
                } else {
                    value["unavailable_reason"].as_str().unwrap().to_owned()
                });
            }
            values.push(row.join(" | "));
        }
        for edge in file["includes"].as_array().unwrap() {
            edges.push(format!(
                "{path} {} {} -> {} {}",
                edge["build_profile_id"].as_str().unwrap(),
                edge["position"],
                edge["target"].as_str().unwrap(),
                edge["target_kind"].as_str().unwrap(),
            ));
        }
    }
    (values, edges)
}

const MISSING: &str = "missing_build_profile | missing_build_profile | missing_build_profile \
                       | missing_build_profile | missing_build_profile";

/// 契約: ADR-035。処理された`#include`の位置ごとに（構成、位置、解決先）を記録し、
/// 外部ノードは書かれた名前、同じ位置が翻訳単位で別のファイルに解決されれば両方の辺。
/// 値は構成ごとの和のグラフから: guard付きの循環a.h↔b.hと自分へのincludeは循環1、
/// 選ばれないアームのincludeは辺にならず、2つの.cから届くa.hはファンイン3。
/// ADR-094: `file`は保存した値の行、それより粗い単位は`unsupported_aggregation`。
#[test]
fn include_graph_per_profile() {
    let cache_tree = capture_fixture::Fixture::new();
    let tree = Fixture::new();
    let p = database(
        &tree,
        "p",
        &[
            ("main.c", "-Iport/one", &[]),
            ("other.c", "-Iport/two", &[]),
        ],
    );
    let q = database(&tree, "q", &[("main.c", "-Iport/one", &["-DEXTRA"])]);
    let db = tree.0.join("i.sqlite");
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
    assert_eq!(json["status"], "complete");
    assert_eq!(json["diagnostics"], json!([]));
    let (values, edges) = tables(&json, &["p", "q"]);
    // (file profile | count | fan-out | recursive | fan-in | circular)
    let missing = |row: &str| format!("{row} | {MISSING}");
    assert_eq!(
        values,
        [
            "main.c p | 2 | 2 | 6 | 0 | 0".to_owned(),
            "main.c q | 3 | 3 | 6 | 0 | 0".to_owned(),
            "other.c p | 1 | 1 | 5 | 0 | 0".to_owned(),
            missing("other.c q"),
            "include/a.h p | 3 | 4 | 4 | 3 | 1".to_owned(),
            "include/a.h q | 3 | 3 | 3 | 2 | 1".to_owned(),
            "include/b.h p | 1 | 1 | 4 | 1 | 1".to_owned(),
            "include/b.h q | 1 | 1 | 3 | 1 | 1".to_owned(),
            missing("include/extra.h p"),
            "include/extra.h q | 0 | 0 | 0 | 1 | 0".to_owned(),
            "include/self.h p | 1 | 1 | 0 | 2 | 1".to_owned(),
            "include/self.h q | 1 | 1 | 0 | 2 | 1".to_owned(),
            "port/one/port.h p | 0 | 0 | 0 | 1 | 0".to_owned(),
            "port/one/port.h q | 0 | 0 | 0 | 1 | 0".to_owned(),
            "port/two/port.h p | 0 | 0 | 0 | 1 | 0".to_owned(),
            missing("port/two/port.h q"),
        ]
    );
    assert_eq!(
        edges,
        [
            "main.c p [1,1] -> include/a.h file",
            "main.c p [2,1] -> include/self.h file",
            "main.c q [1,1] -> include/a.h file",
            "main.c q [2,1] -> include/self.h file",
            "main.c q [4,1] -> include/extra.h file",
            "other.c p [1,1] -> include/a.h file",
            "include/a.h p [3,1] -> include/b.h file",
            "include/a.h p [4,1] -> <stdint.h> external",
            "include/a.h p [5,1] -> port/one/port.h file",
            "include/a.h p [5,1] -> port/two/port.h file",
            "include/a.h q [3,1] -> include/b.h file",
            "include/a.h q [4,1] -> <stdint.h> external",
            "include/a.h q [5,1] -> port/one/port.h file",
            "include/b.h p [3,1] -> include/a.h file",
            "include/b.h q [3,1] -> include/a.h file",
            "include/self.h p [3,1] -> include/self.h file",
            "include/self.h q [3,1] -> include/self.h file",
        ]
    );
    // ADR-094: a file row is the stored value (the table above), and a
    // directory is coarser than what holds it.
    for (column, metric) in METRICS.into_iter().enumerate() {
        let report = |group: &str| -> Value {
            let out = lcm(&[
                "report",
                "--db",
                db.to_str().unwrap(),
                "--group-by",
                group,
                "--metric",
                metric,
            ]);
            serde_json::from_slice(&out.stdout).unwrap()
        };
        let mut rows: Vec<String> = report("file")["result"]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                format!(
                    "{} {} | {}",
                    row["group"]["path"].as_str().unwrap(),
                    row["group"]["build_profile_id"].as_str().unwrap(),
                    match row["stats"]["sum"].as_i64() {
                        Some(n) => n.to_string(),
                        None => row["unavailable_reason"].as_str().unwrap().to_owned(),
                    }
                )
            })
            .collect();
        let mut expected: Vec<String> = values
            .iter()
            .map(|row| {
                let cells: Vec<&str> = row.split(" | ").collect();
                format!("{} | {}", cells[0], cells[column + 1])
            })
            .collect();
        rows.sort();
        expected.sort();
        assert_eq!(rows, expected, "{metric}");
        assert_eq!(
            report("directory")["error"]["code"],
            "unsupported_aggregation",
            "{metric}"
        );
    }
}

/// 契約: ADR-035の可否。ファイルを読んだ翻訳単位が失敗すれば5つともその理由、
/// 構成の中のどれかが失敗すれば、グラフを使う3つ（再帰・ファンイン・循環）も利用不可で、
/// 理由は自分の単位の失敗ならその理由、ほかは`incomplete_translation_unit`（ADR-115）。
/// 失敗した翻訳単位の辺は記録しない。
#[test]
fn a_failed_unit_leaves_the_graph_values_unavailable() {
    let cache_tree = capture_fixture::Fixture::new();
    let tree = Fixture::new();
    let r = database(
        &tree,
        "r",
        &[
            ("main.c", "-Iport/one", &[]),
            ("broken.c", "-Iport/one", &[]),
        ],
    );
    let out = lcm(&[
        "analyze",
        "--cache-dir",
        cache_tree.0.to_str().unwrap(),
        "--root",
        project().to_str().unwrap(),
        "--compile-commands",
        &format!("r={r}"),
    ]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    let (values, edges) = tables(&json, &["r"]);
    let failed = "missing_header | missing_header | missing_header | missing_header \
                  | missing_header";
    let other = "incomplete_translation_unit | incomplete_translation_unit \
                 | incomplete_translation_unit";
    let read_by_failed = format!("missing_header | missing_header | {other}");
    assert_eq!(
        values,
        [
            format!("main.c r | 2 | 2 | {other}"),
            format!("broken.c r | {failed}"),
            format!("include/a.h r | {read_by_failed}"),
            format!("include/b.h r | {read_by_failed}"),
            format!("include/self.h r | 1 | 1 | {other}"),
            format!("port/one/port.h r | {read_by_failed}"),
        ]
    );
    assert_eq!(
        edges,
        [
            "main.c r [1,1] -> include/a.h file",
            "main.c r [2,1] -> include/self.h file",
            "include/a.h r [3,1] -> include/b.h file",
            "include/a.h r [4,1] -> <stdint.h> external",
            "include/a.h r [5,1] -> port/one/port.h file",
            "include/b.h r [3,1] -> include/a.h file",
            "include/self.h r [3,1] -> include/self.h file",
        ]
    );
}
