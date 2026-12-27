//! ADR-054: struct/union definition entities, their S shape metrics, and their
//! aggregation by `lcm report` and checks by `lcm gate`. The expected values
//! are derived by hand in `tests/fixtures/c/records/README.md`.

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
        .join("tests/fixtures/c/records")
}

fn lcm(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .current_dir(project())
        .args(args)
        .output()
        .unwrap()
}

fn parsed(out: &Output) -> Value {
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn analyze(files: &[&str], extra: &[&str]) -> Value {
    let cache = Fixture::new();
    let mut args = vec!["analyze", "--cache-dir", cache.0.to_str().unwrap()];
    args.extend(extra);
    args.extend(files);
    parsed(&lcm(&args))
}

fn value<'a>(entity: &'a Value, metric: &str) -> &'a Value {
    let found: Vec<_> = entity["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|value| value["metric_id"] == metric)
        .collect();
    assert_eq!(found.len(), 1, "{metric}");
    found[0]
}

/// The value as the test writes it: the number, or the reason it has none.
fn cell(entity: &Value, metric: &str) -> Value {
    let found = value(entity, metric);
    if found["availability"] == "available" {
        found["value"].clone()
    } else {
        json!(format!(
            "{}/{}",
            found["availability"].as_str().unwrap(),
            found["unavailable_reason"].as_str().unwrap()
        ))
    }
}

/// (kind, tag, [line, column] of the keyword, members, `*` max, `[` max)
type Shape = (
    &'static str,
    Option<&'static str>,
    [u32; 2],
    Value,
    Value,
    Value,
);

fn shapes(file: &Value) -> Vec<Shape> {
    file["records"]
        .as_array()
        .unwrap()
        .iter()
        .map(|record| {
            let kind = match record["kind"].as_str().unwrap() {
                "struct" => "struct",
                "union" => "union",
                other => panic!("{other}"),
            };
            let name = record["name"]
                .as_str()
                .map(|name| &*Box::leak(name.to_owned().into_boxed_str()));
            let start = &record["source_range"]["start"];
            (
                kind,
                name,
                [
                    start[0].as_u64().unwrap() as u32,
                    start[1].as_u64().unwrap() as u32,
                ],
                cell(record, "TYPE_MEMBER_COUNT"),
                cell(record, "TYPE_POINTER_INDIRECTION_MAX"),
                cell(record, "TYPE_ARRAY_DIMENSION_MAX"),
            )
        })
        .collect()
}

fn shape(
    kind: &'static str,
    name: Option<&'static str>,
    at: [u32; 2],
    counts: (i64, i64, i64),
) -> Shape {
    (
        kind,
        name,
        at,
        json!(counts.0),
        json!(counts.1),
        json!(counts.2),
    )
}

/// 契約: ADR-054補足。キーワードと`{`の間が識別子と括弧のグループだけなら定義で、裸の識別子が
/// ちょうど一つならそれがタグ、そうでなければnull。宣言子のない入れ子の定義は、裸の識別子が
/// 0個で1 member、1個で0 member、2個以上で外側のrecordが`unknown`。関数の本体は定義にならない。
#[test]
fn macro_words_between_the_keyword_and_the_body_still_make_a_definition() {
    let envelope = analyze(&["heads.c"], &[]);
    let file = &envelope["result"]["files"][0];
    let unknown = || json!("unknown/unproven_source_structure");
    assert_eq!(
        shapes(file),
        vec![
            shape("struct", None, [4, 1], (1, 0, 0)),
            shape("struct", Some("tag2"), [6, 1], (2, 0, 0)),
            shape("struct", Some("PACKED"), [8, 9], (1, 0, 0)),
            shape("struct", None, [10, 1], (1, 0, 0)),
            shape("struct", Some("holder"), [12, 1], (2, 0, 0)),
            shape("struct", None, [14, 5], (1, 0, 0)),
            shape("struct", Some("T"), [15, 5], (1, 0, 0)),
            (
                "struct",
                Some("unsure"),
                [18, 1],
                unknown(),
                unknown(),
                unknown()
            ),
            shape("struct", None, [20, 5], (1, 0, 0)),
        ]
    );
    assert_eq!(cell(file, "RECORD_TYPE_COUNT"), json!(9));
}

/// 契約: ADR-054。本体を持つ`struct`/`union`の定義（入れ子・匿名・関数の本体の中も、全アーム）が
/// `record`エンティティになり、memberの数・`*`の数の最大・`[ ]`の数の最大を展開前の字句から数える。
#[test]
fn definitions_become_records_with_their_shape() {
    let envelope = analyze(&["shapes.c", "ambiguous.c", "unproven.c"], &[]);
    let files = envelope["result"]["files"].as_array().unwrap();

    let unknown = || json!("unknown/unproven_source_structure");
    assert_eq!(
        shapes(&files[0]),
        vec![
            shape("struct", Some("plain"), [1, 1], (7, 2, 2)),
            shape("struct", Some("handler"), [12, 1], (6, 2, 3)),
            shape("struct", Some("outer"), [24, 1], (6, 1, 0)),
            shape("struct", None, [26, 5], (2, 0, 0)),
            shape("union", None, [30, 5], (2, 0, 0)),
            shape("struct", Some("inner"), [34, 5], (1, 0, 0)),
            shape("struct", Some("tagged_only"), [38, 5], (1, 0, 0)),
            shape("struct", None, [43, 9], (1, 0, 0)),
            shape("struct", Some("empty"), [45, 1], (0, 0, 0)),
            shape("struct", Some("packed_t"), [47, 1], (2, 0, 0)),
            shape("struct", Some("wire"), [49, 1], (2, 0, 0)),
            shape("struct", Some("local"), [62, 5], (1, 0, 1)),
        ]
    );
    assert_eq!(cell(&files[0], "RECORD_TYPE_COUNT"), json!(12));

    // The braces of two definitions pair differently in two arms: neither is a
    // record, and the file's count is not known; the third one is determined.
    assert_eq!(
        shapes(&files[1]),
        vec![shape("struct", Some("fine"), [8, 1], (1, 0, 0))]
    );
    assert_eq!(cell(&files[1], "RECORD_TYPE_COUNT"), unknown());

    // The declarators of `split` cannot be told; both bodies are known.
    assert_eq!(
        shapes(&files[2]),
        vec![
            (
                "struct",
                Some("split"),
                [1, 1],
                unknown(),
                unknown(),
                unknown()
            ),
            shape("struct", Some("ok"), [9, 1], (1, 0, 0)),
        ]
    );
    assert_eq!(cell(&files[2], "RECORD_TYPE_COUNT"), json!(2));

    // The public record of one definition.
    let plain = &files[0]["records"][0];
    assert_eq!(plain["id"], json!("[\"shapes.c\",[1,1]]"));
    assert_eq!(
        plain["source_range"],
        json!({"start": [1, 1], "end": [10, 1]})
    );
    for (id, formula) in [
        ("TYPE_MEMBER_COUNT", "TYPE_MEMBER_COUNT/v1"),
        (
            "TYPE_POINTER_INDIRECTION_MAX",
            "TYPE_POINTER_INDIRECTION_MAX/v1",
        ),
        ("TYPE_ARRAY_DIMENSION_MAX", "TYPE_ARRAY_DIMENSION_MAX/v1"),
    ] {
        let found = value(plain, id);
        assert_eq!(found["scope"], "S", "{id}");
        assert_eq!(found["entity_kind"], "record", "{id}");
        assert_eq!(found["entity_id"], plain["id"], "{id}");
        assert_eq!(found["build_profile_id"], Value::Null, "{id}");
        assert_eq!(found["formula_version"], formula);
    }
    let count = value(&files[0], "RECORD_TYPE_COUNT");
    assert_eq!(count["scope"], "S");
    assert_eq!(count["entity_kind"], "file");
}

fn analyzed(tree: &Fixture, files: &[&str]) -> PathBuf {
    let db = tree.0.join("r.sqlite");
    analyze(files, &["--db", db.to_str().unwrap()]);
    db
}

fn report(db: &Path, args: &[&str]) -> Vec<Value> {
    let out = lcm(&[&["report", "--db", db.to_str().unwrap()][..], args].concat());
    parsed(&out)["result"]["rows"].as_array().unwrap().clone()
}

/// 契約: ADR-054。`--group-by record`の各行は定義一つ。`file`・`directory`・`repository`のグループには
/// 定義が書かれたファイルの定義の値が集まる。unknownの定義が対象集合にあれば、そのグループはunknown。
#[test]
fn report_aggregates_records_by_definition_file_directory_and_repository() {
    let tree = Fixture::new();
    let db = analyzed(&tree, &["shapes.c", "ambiguous.c", "unproven.c"]);

    let rows = report(
        &db,
        &["--metric", "TYPE_MEMBER_COUNT", "--group-by", "record"],
    );
    assert_eq!(rows.len(), 15);
    let named: Vec<_> = rows
        .iter()
        .map(|row| {
            (
                row["group"]["path"].as_str().unwrap(),
                row["group"]["record"]["name"].as_str(),
                row["group"]["record"]["id"].as_str().unwrap(),
                row["availability"].as_str().unwrap(),
                row["stats"]["sum"].clone(),
            )
        })
        .collect();
    assert_eq!(
        named[1],
        (
            "shapes.c",
            Some("plain"),
            "[\"shapes.c\",[1,1]]",
            "available",
            json!(7)
        )
    );
    assert_eq!(
        named[4],
        (
            "shapes.c",
            None,
            "[\"shapes.c\",[26,5]]",
            "available",
            json!(2)
        )
    );
    assert_eq!(
        named[0],
        (
            "ambiguous.c",
            Some("fine"),
            "[\"ambiguous.c\",[8,1]]",
            "available",
            json!(1)
        )
    );
    assert_eq!(named[13].3, "unknown");
    assert_eq!(named[13].4, Value::Null);

    // The rows are in path order: ambiguous.c, shapes.c, unproven.c.
    // A file group: the 12 definitions of shapes.c.
    let rows = report(
        &db,
        &[
            "--metric",
            "TYPE_MEMBER_COUNT",
            "--group-by",
            "file",
            "--stats",
            "sum,min,max,mean,median,p90,p95",
        ],
    );
    let shapes = rows
        .iter()
        .find(|row| row["group"]["path"] == "shapes.c")
        .unwrap();
    assert_eq!(shapes["availability"], "available");
    assert_eq!(shapes["stats"]["sum"], json!(31));
    assert_eq!(shapes["stats"]["min"], json!(0));
    assert_eq!(shapes["stats"]["max"], json!(7));
    assert_eq!(shapes["stats"]["entity_count"], json!(12));
    assert_eq!(shapes["stats"]["median"], json!(2));
    assert_eq!(shapes["stats"]["p90"], json!(6));
    assert_eq!(shapes["stats"]["p95"], json!(7));
    assert!((shapes["stats"]["mean"].as_f64().unwrap() - 31.0 / 12.0).abs() < 1e-9);
    let unproven = rows
        .iter()
        .find(|row| row["group"]["path"] == "unproven.c")
        .unwrap();
    assert_eq!(unproven["availability"], "unknown");
    assert_eq!(unproven["unavailable_reason"], "unproven_source_structure");
    assert_eq!(unproven["evidence"]["measured_count"], json!(1));
    assert_eq!(unproven["evidence"]["unknown_count"], json!(1));

    // The repository: 15 definitions, one of them unknown.
    let rows = report(
        &db,
        &["--metric", "TYPE_MEMBER_COUNT", "--group-by", "repository"],
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["availability"], "unknown");
    assert_eq!(rows[0]["evidence"]["measured_count"], json!(14));
    assert_eq!(rows[0]["evidence"]["unknown_count"], json!(1));

    // The extrema are the largest of the file's definitions.
    let rows = report(
        &db,
        &[
            "--metric",
            "TYPE_POINTER_INDIRECTION_MAX,TYPE_ARRAY_DIMENSION_MAX",
            "--group-by",
            "file",
        ],
    );
    let of = |metric: &str, path: &str| {
        rows.iter()
            .find(|row| row["metric_id"] == metric && row["group"]["path"] == path)
            .unwrap()
            .clone()
    };
    assert_eq!(
        of("TYPE_POINTER_INDIRECTION_MAX", "shapes.c")["stats"]["max"],
        json!(2)
    );
    assert_eq!(
        of("TYPE_ARRAY_DIMENSION_MAX", "shapes.c")["stats"]["max"],
        json!(3)
    );
    assert_eq!(
        of("TYPE_ARRAY_DIMENSION_MAX", "ambiguous.c")["stats"]["max"],
        json!(0)
    );

    // The count of definitions: the file's own value, never the sum of the records'.
    let rows = report(
        &db,
        &["--metric", "RECORD_TYPE_COUNT", "--group-by", "file"],
    );
    let of = |path: &str| {
        rows.iter()
            .find(|row| row["group"]["path"] == path)
            .unwrap()
            .clone()
    };
    assert_eq!(of("shapes.c")["stats"]["sum"], json!(12));
    assert_eq!(of("unproven.c")["stats"]["sum"], json!(2));
    assert_eq!(of("ambiguous.c")["availability"], "unknown");
    // Without the file whose count is unknown: 12 + 2.
    let other = Fixture::new();
    let db = analyzed(&other, &["shapes.c", "unproven.c"]);
    let rows = report(
        &db,
        &["--metric", "RECORD_TYPE_COUNT", "--group-by", "repository"],
    );
    assert_eq!(rows[0]["stats"]["sum"], json!(14));
}

/// 契約: ADR-054。`lcm gate`の規則は`entity = "record"`を取れ、違反は定義の位置を指す。
#[test]
fn gate_checks_records() {
    let tree = Fixture::new();
    let db = analyzed(&tree, &["shapes.c"]);
    let config = tree.write(
        "lcm.toml",
        b"[[gate.rules]]\nmetric = \"TYPE_MEMBER_COUNT\"\nentity = \"record\"\nmax = 5\n",
    );
    let out = lcm(&[
        "gate",
        "--db",
        db.to_str().unwrap(),
        "--config",
        config.to_str().unwrap(),
    ]);
    // Exceeded: plain (7), handler (6) and outer (6).
    assert_eq!(out.status.code(), Some(30), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    let violations: Vec<_> = envelope["result"]["violations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|violation| {
            (
                violation["entity"].as_str().unwrap().to_owned(),
                violation["symbol"].as_str().unwrap().to_owned(),
                violation["value"].clone(),
            )
        })
        .collect();
    assert_eq!(
        violations,
        vec![
            ("record".to_owned(), "plain".to_owned(), json!(7)),
            ("record".to_owned(), "handler".to_owned(), json!(6)),
            ("record".to_owned(), "outer".to_owned(), json!(6)),
        ]
    );

    // A metric that has no record value is refused for that entity.
    let bad = tree.write(
        "bad.toml",
        b"[[gate.rules]]\nmetric = \"S_COMPLEXITY\"\nentity = \"record\"\nmax = 5\n",
    );
    let out = lcm(&[
        "gate",
        "--db",
        db.to_str().unwrap(),
        "--config",
        bad.to_str().unwrap(),
    ]);
    assert_ne!(out.status.code(), Some(0), "{out:?}");
}
