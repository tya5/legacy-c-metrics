//! ADR-082: the `typedef` names a struct/union definition gets in its own declaration, and
//! their use as the name of a record without a tag. The expected values are derived by hand
//! in `tests/fixtures/c/record-aliases/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/record-aliases")
}

fn lcm(args: &[&str], dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

fn parsed(out: &Output, exit: i32) -> Value {
    assert_eq!(out.status.code(), Some(exit), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

/// ([line, column] of the keyword, tag, aliases) of each record of the file.
fn aliases(file: &str) -> Vec<(Value, Value, Value)> {
    let envelope = parsed(&lcm(&["analyze", "--no-cache", file], &fixtures()), 0);
    envelope["result"]["files"][0]["records"]
        .as_array()
        .unwrap()
        .iter()
        .map(|record| {
            (
                record["source_range"]["start"].clone(),
                record["name"].clone(),
                record["aliases"].clone(),
            )
        })
        .collect()
}

/// 契約: ADR-082。定義と同じ`typedef`の宣言の、名前だけの宣言子の名前。タグとは別に出し、入れ子の
/// 定義と`typedef`でない宣言は空、どれが名前か分からなければnull。
#[test]
fn a_definition_records_the_typedef_names_of_its_own_declaration() {
    assert_eq!(
        aliases("aliases.c"),
        [
            (json!([1, 9]), json!(null), json!(["a_t"])),
            (json!([2, 9]), json!("tag"), json!(["tag_t"])),
            (json!([3, 9]), json!(null), json!(["last_t"])),
            (json!([4, 1]), json!("plain"), json!([])),
            (json!([5, 1]), json!(null), json!([])),
            (json!([6, 1]), json!(null), json!(["late_t"])),
            (json!([7, 9]), json!(null), json!(["outer_t"])),
            (json!([8, 5]), json!(null), json!([])),
            (json!([9, 5]), json!("inner"), json!([])),
            (json!([11, 9]), json!(null), json!(["attr_t"])),
            (json!([12, 9]), json!(null), json!(null)),
            (json!([13, 9]), json!(null), json!([])),
            (json!([14, 9]), json!(null), json!(["cv_t"])),
            (json!([15, 9]), json!(null), json!(["std_t"])),
            (json!([16, 20]), json!(null), json!(null)),
            (json!([17, 9]), json!("only"), json!([])),
            (json!([18, 16]), json!("arg"), json!([])),
            (json!([20, 13]), json!(null), json!(["local_t"])),
        ]
    );
}

/// 契約: ADR-082。全条件アームの名前を含み、宣言の終わり・区切り・`typedef`・名前がアームによって
/// 決まらないものはnull。
#[test]
fn the_names_of_all_arms_are_recorded_unless_the_declaration_depends_on_the_arm() {
    assert_eq!(
        aliases("arms.c"),
        [
            (json!([1, 9]), json!(null), json!(["a_t", "b_t"])),
            (json!([8, 9]), json!(null), json!(null)),
            (json!([14, 9]), json!(null), json!(null)),
            (json!([19, 9]), json!(null), json!(["star_t"])),
            (json!([24, 9]), json!(null), json!(null)),
            (json!([31, 1]), json!(null), json!(["shared_t"])),
            (json!([33, 1]), json!(null), json!(["shared_t"])),
            (json!([39, 1]), json!(null), json!(null)),
            (json!([43, 1]), json!(null), json!([])),
            (json!([49, 1]), json!(null), json!([])),
            (json!([51, 9]), json!(null), json!(["own_a_t"])),
            (json!([53, 9]), json!(null), json!(["own_b_t"])),
        ]
    );
}

/// 契約: ADR-082、ADR-038。`lcm report --group-by record`の行の`record`は`aliases`を持ち、CSVと
/// HTMLの列は配列のJSON、null（決められない）なら空。
#[test]
fn a_record_row_of_the_report_has_the_aliases() {
    let tree = Fixture::new();
    let db = tree.0.join("aliases.sqlite");
    let db = db.to_str().unwrap();
    parsed(
        &lcm(
            &["analyze", "--no-cache", "--db", db, "aliases.c"],
            &fixtures(),
        ),
        0,
    );
    let report = |format: &str| {
        lcm(
            &[
                "report",
                "--db",
                db,
                "--metric",
                "TYPE_MEMBER_COUNT",
                "--group-by",
                "record",
                "--format",
                format,
            ],
            &fixtures(),
        )
    };
    let envelope = parsed(&report("json"), 0);
    let rows = envelope["result"]["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 18);
    let record = |at: usize| &rows[at]["group"]["record"];
    assert_eq!(
        *record(1),
        json!({"id": "[\"aliases.c\",[2,9]]", "name": "tag", "aliases": ["tag_t"]})
    );
    assert_eq!(
        *record(10),
        json!({"id": "[\"aliases.c\",[12,9]]", "name": null, "aliases": null})
    );

    let csv = String::from_utf8(report("csv").stdout).unwrap();
    let lines: Vec<&str> = csv.lines().collect();
    assert!(lines[0].contains(",group_record_aliases,group_record_id,group_record_name,"));
    assert!(lines[2].contains(r#","[""tag_t""]","[""aliases.c"",[2,9]]",tag,"#));
    assert!(lines[11].contains(r#",,"[""aliases.c"",[12,9]]",,"#));
    let html = String::from_utf8(report("html").stdout).unwrap();
    assert!(html.contains("group_record_aliases") && html.contains("tag_t"));
}

/// `base/` is snapshot 1 and `head/` snapshot 2 of one database.
fn database(tree: &Fixture) -> String {
    let db = tree.0.join("records.sqlite").to_str().unwrap().to_owned();
    for side in ["base", "head"] {
        let out = lcm(
            &["analyze", "--no-cache", "--db", &db, "moved.c", "renamed.c"],
            &fixtures().join(side),
        );
        parsed(&out, 0);
    }
    db
}

fn id(file: &str, line: u32) -> String {
    json!([file, [line, 9]]).to_string()
}

/// 契約: ADR-082、ADR-054の補足（Issue #77）。タグのないrecordは最初の別名を名前として対応させ、
/// `symbol`もその名前。同じIDでも別名が違えば別のrecord、別名が決められなければ名前がない。
#[test]
fn compare_matches_a_moved_record_without_a_tag_by_its_alias() {
    let tree = Fixture::new();
    let db = database(&tree);
    let envelope = parsed(
        &lcm(
            &[
                "compare",
                "--db",
                &db,
                "--base",
                "1",
                "--head",
                "2",
                "--metric",
                "TYPE_MEMBER_COUNT",
            ],
            &tree.0,
        ),
        0,
    );
    let rows: Vec<Value> = envelope["result"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["entity"] == "record")
        .inspect(|row| assert!(row.get("ambiguous").is_none(), "{row}"))
        .map(|row| {
            json!([
                row["symbol"],
                row["delta_type"],
                row["base_value"],
                row["head_value"],
                row["entity_id"],
                row["base_entity_id"],
                row["moved"]
            ])
        })
        .collect();
    let mut expected = vec![
        json!(["gpio_t", "added", null, 1, id("moved.c", 1), null, null]),
        json!([
            "uart_t",
            "modified",
            2,
            3,
            id("moved.c", 4),
            id("moved.c", 1),
            true
        ]),
        json!([
            "spi_t",
            "modified",
            1,
            2,
            id("moved.c", 9),
            id("moved.c", 5),
            true
        ]),
        json!([null, "removed", 1, null, id("moved.c", 8), null, null]),
        json!([null, "added", null, 1, id("moved.c", 13), null, null]),
        json!(["new_t", "added", null, 1, id("renamed.c", 1), null, null]),
        json!(["old_t", "removed", 1, null, id("renamed.c", 1), null, null]),
        json!(["same_t", "modified", 1, 2, id("renamed.c", 4), null, null]),
    ];
    // The rows are in the order of the IDs.
    expected[..5].sort_by_key(|row| row[4].as_str().unwrap().to_owned());
    assert_eq!(rows, expected);
}

/// 契約: ADR-082、ADR-036。`lcm gate --base`は同じ対応でbaseの値と比べ、例外の`symbol`は別名で
/// タグのないrecordを指せる。
#[test]
fn the_gate_names_a_record_without_a_tag_by_its_alias() {
    let tree = Fixture::new();
    let db = database(&tree);
    let config = tree.write(
        "lcm.toml",
        b"[[gate.rules]]\nmetric = \"TYPE_MEMBER_COUNT\"\nentity = \"record\"\nmax = 1\n\
          [[gate.exceptions]]\npath = \"moved.c\"\nsymbol = \"uart_t\"\n\
          metric = \"TYPE_MEMBER_COUNT\"\nreason = \"r\"\nexpires = \"2999-01-01\"\n",
    );
    let out = lcm(
        &[
            "gate",
            "--db",
            &db,
            "--config",
            config.to_str().unwrap(),
            "--base",
            "1",
        ],
        &tree.0,
    );
    let envelope = parsed(&out, 30);
    let mut found: Vec<Value> = envelope["result"]["violations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| {
            json!([
                v["symbol"],
                v["value"],
                v["base_value"],
                v["status"],
                v["exception"]["reason"]
            ])
        })
        .collect();
    found.sort_by_key(Value::to_string);
    assert_eq!(
        found,
        [
            json!(["same_t", 2, 1, "new", null]),
            json!(["spi_t", 2, 1, "new", null]),
            json!(["uart_t", 3, 2, "worsened", "r"]),
        ]
    );
}
