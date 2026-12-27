//! ADR-063: PP_VARIANT_COUNT of a file in E, per build profile. Expected
//! values are hand-derived in `tests/fixtures/c/variants/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

fn project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/variants")
}

/// The compilation database entries of one profile: (file, extra arguments).
type Entries<'a> = &'a [(&'a str, &'a [&'a str])];

fn run(command: &str, extra: &[&str], profiles: &[(&str, Entries)]) -> (Fixture, Output) {
    let root = project();
    let cache = Fixture::new();
    let tree = Fixture::new();
    let mut args = vec![
        command.to_owned(),
        "--cache-dir".to_owned(),
        cache.0.to_str().unwrap().to_owned(),
        "--root".to_owned(),
        root.to_str().unwrap().to_owned(),
    ];
    let mut files = Vec::new();
    for (name, entries) in profiles {
        let entries: Vec<Value> = entries
            .iter()
            .map(|(file, flags)| {
                let mut arguments = vec!["clang"];
                arguments.extend_from_slice(flags);
                arguments.extend(["-c", file]);
                files.push(root.join(file).to_str().unwrap().to_owned());
                json!({
                    "directory": root.to_str().unwrap(),
                    "file": file,
                    "arguments": arguments,
                })
            })
            .collect();
        let database = tree.write(
            &format!("{name}/compile_commands.json"),
            serde_json::to_string(&entries).unwrap().as_bytes(),
        );
        args.push("--compile-commands".to_owned());
        args.push(format!("{name}={}", database.display()));
    }
    args.extend(extra.iter().map(|argument| (*argument).to_owned()));
    files.sort();
    files.dedup();
    args.extend(files);
    let output = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(&args)
        .output()
        .unwrap();
    (cache, output)
}

const P: Entries = &[
    ("a.c", &["-DMODE_A"]),
    ("b.c", &["-DMODE_A", "-DEXTRA"]),
    ("c.c", &[]),
];
const Q: Entries = &[("a.c", &["-DMODE_A"]), ("broken.c", &[])];

/// 契約: ADR-063。ファイルの`PP_VARIANT_COUNT`は、その構成でファイルを読んだ翻訳単位ごとの
/// 選ばれたアームの集合（同じ翻訳単位で何度読んでも和集合）の異なる数。条件グループのない
/// ファイルと1つの翻訳単位だけが読むファイルは1。可用性は`PP_ACTIVE_BRANCH_COUNT`と同じ。
#[test]
fn variants_per_file_and_profile() {
    let (_cache, output) = run("analyze", &[], &[("p", P), ("q", Q)]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    let mut found: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for file in json["result"]["files"].as_array().unwrap() {
        let path = file["path"].as_str().unwrap().to_owned();
        for profile in ["p", "q"] {
            let cells: Vec<_> = file["values"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|v| {
                    v["metric_id"] == "PP_VARIANT_COUNT" && v["build_profile_id"] == profile
                })
                .collect();
            let [value] = cells.as_slice() else {
                panic!("{path} {profile}: {cells:?}");
            };
            assert_eq!(value["scope"], "E");
            assert_eq!(value["entity_kind"], "file");
            found
                .entry(path.clone())
                .or_default()
                .push(if value["availability"] == "available" {
                    value["value"].to_string()
                } else {
                    value["unavailable_reason"].as_str().unwrap().to_owned()
                });
        }
        assert!(
            file["values"]
                .as_array()
                .unwrap()
                .iter()
                .all(|v| v["metric_id"] != "PP_VARIANT_COUNT"
                    || v["build_profile_id"] != Value::Null),
            "no value without a profile: {path}"
        );
    }
    let expected: BTreeMap<String, Vec<String>> = [
        ("a.c", "1", "1"),
        ("b.c", "1", "missing_build_profile"),
        ("broken.c", "missing_build_profile", "missing_header"),
        ("c.c", "1", "missing_build_profile"),
        ("guard.h", "1", "1"),
        ("hidden.h", "1", "1"),
        ("nested.h", "3", "1"),
        ("only_b.h", "1", "missing_build_profile"),
        ("pair.h", "2", "1"),
        ("same.h", "1", "1"),
        ("shape.h", "2", "missing_header"),
        ("twice.h", "1", "1"),
    ]
    .map(|(path, p, q)| (path.to_owned(), vec![p.to_owned(), q.to_owned()]))
    .into_iter()
    .collect();
    assert_eq!(found, expected);
}

/// 契約: ADR-063。`lcm report`は`--group-by file`の行だけを出し、ほかのグループは
/// `unsupported_aggregation`（翻訳単位ごとの集合は保存しない）。
#[test]
fn report_gives_file_rows_only() {
    let db = Fixture::new();
    let store = db.0.join("s.sqlite");
    let (_cache, output) = run("analyze", &["--db", store.to_str().unwrap()], &[("p", P)]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let report = |group: &str| -> Output {
        Command::new(env!("CARGO_BIN_EXE_lcm"))
            .args(["report", "--db", store.to_str().unwrap()])
            .args(["--group-by", group, "--metric", "PP_VARIANT_COUNT"])
            .output()
            .unwrap()
    };
    let by_file = report("file");
    assert_eq!(by_file.status.code(), Some(0), "{by_file:?}");
    let report_json: Value = serde_json::from_slice(&by_file.stdout).unwrap();
    let rows: BTreeMap<String, String> = report_json["result"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["group"]["path"].as_str().unwrap().to_owned(),
                row["stats"]["sum"].to_string(),
            )
        })
        .collect();
    assert_eq!(rows["nested.h"], "3");
    assert_eq!(rows["pair.h"], "2");
    assert_eq!(rows["same.h"], "1");
    let by_directory = report("directory");
    assert_eq!(by_directory.status.code(), Some(10), "{by_directory:?}");
    let envelope: Value = serde_json::from_slice(&by_directory.stdout).unwrap();
    assert_eq!(envelope["error"]["code"], "unsupported_aggregation");
}
