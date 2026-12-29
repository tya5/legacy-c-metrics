//! ADR-062: the type dependency graph of the record entities per profile:
//! `TYPE_FAN_OUT`, `TYPE_FAN_IN` (record) and `TYPE_CYCLE_COUNT` (file).
//! Expected values are hand-derived in `tests/fixtures/c/type_graph/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

fn project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/type_graph/project")
}

/// A compilation database of `files`, each with the include directory
/// outside the root.
fn database(tree: &Fixture, name: &str, files: &[&str]) -> String {
    let entries: Vec<Value> = files
        .iter()
        .map(|file| {
            json!({
                "directory": project().to_str().unwrap(),
                "file": file,
                "arguments": ["clang", "-c", "-I../outside", file],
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

/// The value of `metric` in `profile` among `values`: the number or the
/// reason.
fn cell(values: &Value, metric: &str, profile: &str, entity: &str) -> String {
    let found: Vec<_> = values
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["metric_id"] == metric && v["build_profile_id"] == profile)
        .collect();
    let [value] = found.as_slice() else {
        panic!("{metric} {profile}: {found:?}");
    };
    assert_eq!(value["scope"], "I", "{metric}");
    assert_eq!(value["entity_kind"], entity, "{metric}");
    if value["availability"] == "available" {
        value["value"].to_string()
    } else {
        value["unavailable_reason"].as_str().unwrap().to_owned()
    }
}

/// 契約: ADR-062と補足。recordのmemberの正準型を配列・ポインタでたどった先の定義が
/// recordエンティティなら辺（自分への辺を含む、typedef越し、関数型で止める、root外・
/// 不透明な型・マクロの中の定義は辺にしない、匿名の入れ子の暗黙のfieldは辺）。
/// `TYPE_FAN_OUT`は行き先の数で可用性は`TYPE_MEMBER_COUNT`のE。ヘッダーのrecordの行き先は
/// 翻訳単位ごとのmemberの行き先の和集合で（定義の見えない翻訳単位は辺を否定しない）、
/// 同じmemberが翻訳単位で別のrecordエンティティに解決されるときだけ
/// `translation_unit_dependent`。`TYPE_FAN_IN`・`TYPE_CYCLE_COUNT`は構成の
/// グラフから求め、行き先を欠き得るrecordがあれば構成のすべてが
/// `incomplete_dependency_graph`。`lcm report`は値を持つ単位（`TYPE_CYCLE_COUNT`は`file`、
/// `TYPE_FAN_OUT`・`TYPE_FAN_IN`は`record`）で保存した値の行を出し、それより粗い単位は
/// `unsupported_aggregation`（ADR-094）。
#[test]
fn type_dependency_graph_per_profile() {
    let tree = Fixture::new();
    let p = database(&tree, "p", &["main.c", "a.c", "b.c", "task.c", "user.c"]);
    let q = database(&tree, "q", &["main.c", "a.c", "task.c", "user.c"]);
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
    let mut records = Vec::new();
    let mut files = Vec::new();
    for file in json["result"]["files"].as_array().unwrap() {
        let path = file["path"].as_str().unwrap();
        for profile in ["p", "q"] {
            files.push(format!(
                "{path} {profile} | {}",
                cell(&file["values"], "TYPE_CYCLE_COUNT", profile, "file")
            ));
        }
        for record in file["records"].as_array().unwrap() {
            let name = match record["name"].as_str() {
                Some(name) => name.to_owned(),
                None => format!("anon@{}", record["source_range"]["start"][0]),
            };
            for profile in ["p", "q"] {
                let cells: Vec<String> = ["TYPE_FAN_OUT", "TYPE_FAN_IN"]
                    .iter()
                    .map(|metric| cell(&record["values"], metric, profile, "record"))
                    .collect();
                records.push(format!("{path} {name} {profile} | {}", cells.join(", ")));
            }
        }
    }
    let incomplete = "incomplete_dependency_graph";
    let missing = "missing_build_profile";
    let dependent = "translation_unit_dependent";
    // Clang's Microsoft extensions (on by default for the Windows target) make
    // a tagged nested definition without a declarator an anonymous member: a
    // field of `outer`, so an edge to `tagged`.
    let (outer, tagged) = if cfg!(windows) {
        (("3", "3, 0"), "0, 1")
    } else {
        (("2", "2, 0"), "0, 0")
    };
    // (file, record, FAN_OUT in p, FAN_OUT and FAN_IN in q).
    let expected_records = [
        ("a.c", "detail", "0", "0, 1"),
        ("a.c", "list", "1", "1, 0"),
        ("main.c", "anon@50", "0", "0, 1"),
        ("main.c", "anon@53", "0", "0, 1"),
        ("main.c", "circle", "1", "1, 0"),
        ("main.c", "holder", "0", "0, 0"),
        ("main.c", "left", "1", "1, 1"),
        ("main.c", "node", "1", "1, 0"),
        ("main.c", "outer", outer.0, outer.1),
        ("main.c", "owner", "0", "0, 0"),
        ("main.c", "point", "0", "0, 2"),
        ("main.c", "ops", "0", "0, 0"),
        ("main.c", "rect", "1", "1, 0"),
        ("main.c", "right", "2", "2, 1"),
        ("main.c", "tagged", "0", tagged),
        ("main.c", "wrap", "0", "0, 0"),
        ("shared.h", "item", dependent, "2, 1"),
        ("handle.h", "status", "1", "1, 1"),
        ("task.c", "task", "1", "1, 1"),
    ];
    let mut expected: Vec<String> = expected_records
        .iter()
        .flat_map(|(file, record, p, q)| {
            [
                format!("{file} {record} p | {p}, {incomplete}"),
                format!("{file} {record} q | {q}"),
            ]
        })
        .collect();
    expected.push(format!("b.c queue p | 1, {incomplete}"));
    expected.push(format!("b.c queue q | {missing}, {missing}"));
    expected.push(format!("b.c detail p | 0, {incomplete}"));
    expected.push(format!("b.c detail q | {missing}, {missing}"));
    expected.sort();
    records.sort();
    assert_eq!(records, expected);
    files.sort();
    let mut expected = vec![
        format!("a.c p | {incomplete}"),
        "a.c q | 0".to_owned(),
        format!("b.c p | {incomplete}"),
        format!("b.c q | {missing}"),
        format!("handle.h p | {incomplete}"),
        "handle.h q | 1".to_owned(),
        format!("main.c p | {incomplete}"),
        "main.c q | 2".to_owned(),
        format!("shared.h p | {incomplete}"),
        "shared.h q | 1".to_owned(),
        format!("task.c p | {incomplete}"),
        "task.c q | 1".to_owned(),
        format!("user.c p | {incomplete}"),
        "user.c q | 0".to_owned(),
    ];
    expected.sort();
    assert_eq!(files, expected);

    // ADR-017: `lcm report --group-by file` reads TYPE_CYCLE_COUNT back as
    // each file's row.
    let out = lcm(&[
        "report",
        "--db",
        db.to_str().unwrap(),
        "--group-by",
        "file",
        "--metric",
        "TYPE_CYCLE_COUNT",
    ]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    let mut rows: Vec<String> = report["result"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            format!(
                "{} {} | {}",
                row["group"]["path"].as_str().unwrap(),
                row["group"]["build_profile_id"].as_str().unwrap(),
                if row["availability"] == "available" {
                    row["stats"]["sum"].to_string()
                } else {
                    row["unavailable_reason"].as_str().unwrap().to_owned()
                }
            )
        })
        .collect();
    rows.sort();
    let mut expected = vec![
        format!("a.c p | {incomplete}"),
        "a.c q | 0".to_owned(),
        format!("b.c p | {incomplete}"),
        "b.c q | missing_build_profile".to_owned(),
        format!("handle.h p | {incomplete}"),
        "handle.h q | 1".to_owned(),
        format!("main.c p | {incomplete}"),
        "main.c q | 2".to_owned(),
        format!("shared.h p | {incomplete}"),
        "shared.h q | 1".to_owned(),
        format!("task.c p | {incomplete}"),
        "task.c q | 1".to_owned(),
        format!("user.c p | {incomplete}"),
        "user.c q | 0".to_owned(),
    ];
    expected.sort();
    assert_eq!(rows, expected);

    // ADR-062: a coarser group needs a group graph; the record values are
    // not aggregated in any group.
    for (metric, group) in [("TYPE_CYCLE_COUNT", "directory"), ("TYPE_FAN_OUT", "file")] {
        let out = lcm(&[
            "report",
            "--db",
            db.to_str().unwrap(),
            "--group-by",
            group,
            "--metric",
            metric,
        ]);
        assert_eq!(out.status.code(), Some(10), "{metric} {group}: {out:?}");
        let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            envelope["error"]["code"], "unsupported_aggregation",
            "{metric} {group}"
        );
    }
    // ADR-094: a record row is the record's stored value (the table above).
    for (column, metric) in ["TYPE_FAN_OUT", "TYPE_FAN_IN"].into_iter().enumerate() {
        let out = lcm(&[
            "report",
            "--db",
            db.to_str().unwrap(),
            "--group-by",
            "record",
            "--metric",
            metric,
        ]);
        let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
        let mut rows: Vec<String> = envelope["result"]["rows"]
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
        let mut expected: Vec<String> = records
            .iter()
            .map(|record| {
                let (entity, cells) = record.split_once(" | ").unwrap();
                let parts: Vec<&str> = entity.split(' ').collect();
                let cell = cells.split(", ").nth(column).unwrap();
                format!("{} {} | {cell}", parts[0], parts[2])
            })
            .collect();
        rows.sort();
        expected.sort();
        assert_eq!(rows, expected, "{metric}");
    }
}
