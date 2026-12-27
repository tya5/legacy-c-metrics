//! ADR-054 supplement (Issue #77): `lcm compare` and `lcm gate --base` match the records
//! that only moved. The expected values are derived by hand in
//! `tests/fixtures/c/record-move/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

const FILES: [&str; 5] = ["anon.c", "inserted.c", "kinds.c", "renamed.c", "twins.c"];

fn side(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/record-move")
        .join(name)
}

fn lcm(args: &[&str], dir: Option<&Path>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_lcm"));
    command.args(args);
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    command.output().unwrap()
}

/// `base/` is snapshot 1 and `head/` snapshot 2 of one database.
fn database(tree: &Fixture) -> PathBuf {
    let db = tree.0.join("records.sqlite");
    for name in ["base", "head"] {
        let root = side(name);
        let mut args = vec![
            "analyze",
            "--no-cache",
            "--root",
            root.to_str().unwrap(),
            "--db",
            db.to_str().unwrap(),
        ];
        args.extend(FILES);
        let out = lcm(&args, Some(&root));
        assert_eq!(out.status.code(), Some(0), "{out:?}");
    }
    db
}

/// The ID of the record whose keyword is at `[line, 1]`.
fn id(file: &str, line: u32) -> String {
    json!([file, [line, 1]]).to_string()
}

fn range(start: u32, end: u32) -> Value {
    json!({"start": [start, 1], "end": [end, 1]})
}

fn compare(db: &Path) -> Value {
    let out = lcm(
        &[
            "compare",
            "--db",
            db.to_str().unwrap(),
            "--base",
            "1",
            "--head",
            "2",
            "--metric",
            "TYPE_MEMBER_COUNT",
        ],
        None,
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn rows_of<'a>(envelope: &'a Value, source: &str) -> Vec<&'a Value> {
    envelope["result"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["source"] == source)
        .inspect(|row| assert_eq!(row["entity"], "record", "{row}"))
        .collect()
}

/// (symbol, delta type, base value, head value, entity ID) of each row.
fn short(rows: &[&Value]) -> Vec<(Value, String, Value, Value, String)> {
    rows.iter()
        .map(|row| {
            (
                row["symbol"].clone(),
                row["delta_type"].as_str().unwrap().to_owned(),
                row["base_value"].clone(),
                row["head_value"].clone(),
                row["entity_id"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

/// 契約: ADR-054の補足（Issue #77）(1)(2)。行の挿入で動いたrecordは、同じファイルでkindと名前が
/// 一意なものを対応させる。`a`は別のrecord（`n`）がbaseのIDに載ったまま、IDの違うheadの`a`と対応して
/// `modified`（`moved`、`base_entity_id`・`base_source_range`つき）、変わらない`b`は行がなく、`n`は
/// `added`。IDで対応させていたなら、`n`と`a`が対応して`a`は（baseの`b`に対する）`modified`になる。
#[test]
fn a_record_that_moved_under_inserted_lines_is_matched_by_its_tag() {
    let tree = Fixture::new();
    let envelope = compare(&database(&tree));
    let rows = rows_of(&envelope, "inserted.c");
    assert_eq!(
        short(&rows),
        [
            (
                json!("n"),
                "added".to_owned(),
                Value::Null,
                json!(2),
                id("inserted.c", 1)
            ),
            (
                json!("a"),
                "modified".to_owned(),
                json!(2),
                json!(3),
                id("inserted.c", 5)
            ),
        ]
    );
    let (added, moved) = (rows[0], rows[1]);
    assert_eq!(added["source_range"], range(1, 4));
    for key in ["moved", "base_entity_id", "base_source_range", "ambiguous"] {
        assert!(added.get(key).is_none(), "{key}");
    }
    assert_eq!(moved["delta"], 1);
    assert_eq!(moved["moved"], true);
    assert_eq!(moved["base_entity_id"], id("inserted.c", 1));
    assert_eq!(moved["source_range"], range(5, 9));
    assert_eq!(moved["base_source_range"], range(1, 4));
    assert!(moved.get("ambiguous").is_none());
}

/// 契約: ADR-054の補足(1)(3)。同じIDに名前の違うrecordが載ったものは同じrecordではない:
/// `p`は`removed`、`m`は`added`（IDは同じで、対応しない）。名前が違うので`ambiguous`ではない。
/// IDも名前も同じ`q`は、`base_entity_id`なしで`modified`。
#[test]
fn another_record_on_the_same_id_is_not_the_same_record() {
    let tree = Fixture::new();
    let envelope = compare(&database(&tree));
    let rows = rows_of(&envelope, "renamed.c");
    assert_eq!(
        short(&rows),
        [
            (
                json!("m"),
                "added".to_owned(),
                Value::Null,
                json!(1),
                id("renamed.c", 1)
            ),
            (
                json!("p"),
                "removed".to_owned(),
                json!(1),
                Value::Null,
                id("renamed.c", 1)
            ),
            (
                json!("q"),
                "modified".to_owned(),
                json!(2),
                json!(3),
                id("renamed.c", 4)
            ),
        ]
    );
    for row in rows {
        for key in ["moved", "base_entity_id", "base_source_range", "ambiguous"] {
            assert!(row.get(key).is_none(), "{key}: {row}");
        }
    }
}

/// 契約: ADR-054の補足(3)。同じファイルに同じkindと名前のrecordが両側に2つずつ（`#if`の2つの腕）あれば、
/// 一意でないので対応させず、4つとも`added`・`removed`で`ambiguous`、候補は相手側の2つのID。
#[test]
fn a_tag_twice_in_a_file_is_ambiguous() {
    let tree = Fixture::new();
    let envelope = compare(&database(&tree));
    let rows = rows_of(&envelope, "twins.c");
    assert_eq!(
        short(&rows),
        [
            (
                json!("t"),
                "removed".to_owned(),
                json!(1),
                Value::Null,
                id("twins.c", 2)
            ),
            (
                json!("t"),
                "added".to_owned(),
                Value::Null,
                json!(1),
                id("twins.c", 3)
            ),
            (
                json!("t"),
                "removed".to_owned(),
                json!(2),
                Value::Null,
                id("twins.c", 6)
            ),
            (
                json!("t"),
                "added".to_owned(),
                Value::Null,
                json!(2),
                id("twins.c", 7)
            ),
        ]
    );
    let (removed, added) = (
        json!([id("twins.c", 2), id("twins.c", 6)]),
        json!([id("twins.c", 3), id("twins.c", 7)]),
    );
    for (row, candidates) in rows.iter().zip([&added, &removed, &added, &removed]) {
        assert_eq!(row["ambiguous"], true, "{row}");
        assert_eq!(&row["candidates"], candidates, "{row}");
        assert!(row.get("base_entity_id").is_none() && row.get("moved").is_none());
    }
}

/// 契約: ADR-054の補足(3)。名前のないrecordは、両側に一つずつでも対応させず、`ambiguous`も付けない
/// （`removed`と`added`のまま）。
#[test]
fn an_anonymous_record_is_never_matched() {
    let tree = Fixture::new();
    let envelope = compare(&database(&tree));
    let rows = rows_of(&envelope, "anon.c");
    assert_eq!(
        short(&rows),
        [
            (
                Value::Null,
                "removed".to_owned(),
                json!(1),
                Value::Null,
                id("anon.c", 1)
            ),
            (
                Value::Null,
                "added".to_owned(),
                Value::Null,
                json!(1),
                id("anon.c", 2)
            ),
        ]
    );
    for row in rows {
        for key in ["moved", "base_entity_id", "ambiguous", "candidates"] {
            assert!(row.get(key).is_none(), "{key}: {row}");
        }
    }
}

/// 契約: ADR-054の補足(2)。同じ名前の`struct s`と`union s`（`#if`の2つの腕）は種類が違うので、別々に
/// 一意で、対応する（`ambiguous`にならない）。変わらない`struct s`は行がなく、`union s`は
/// 3つ目のmemberで`modified`（`moved`）。
#[test]
fn a_struct_and_a_union_of_one_name_are_matched_each_by_its_kind() {
    let tree = Fixture::new();
    let envelope = compare(&database(&tree));
    let rows = rows_of(&envelope, "kinds.c");
    assert_eq!(
        short(&rows),
        [(
            json!("s"),
            "modified".to_owned(),
            json!(2),
            json!(3),
            id("kinds.c", 7)
        )]
    );
    assert_eq!(rows[0]["moved"], true);
    assert_eq!(rows[0]["base_entity_id"], id("kinds.c", 6));
    assert_eq!(rows[0]["base_source_range"], range(6, 9));
    assert_eq!(rows[0]["source_range"], range(7, 11));
    assert!(rows[0].get("ambiguous").is_none());
}

/// 契約: ADR-054の補足、ADR-036。`lcm gate --base`は`lcm compare`と同じ対応で、動いたrecordの違反を
/// baseの値と比べる: `inserted.c`の`a`（2→3）と`kinds.c`の`union s`（2→3）は`worsened`（IDで
/// 突き合わせるとbaseのない`new`になる）、対応しない`n`と`twins.c`の後の`t`は`new`。
#[test]
fn the_gate_matches_the_records_as_compare_does() {
    let tree = Fixture::new();
    let db = database(&tree);
    let config = tree.write(
        "lcm.toml",
        b"[[gate.rules]]\nmetric = \"TYPE_MEMBER_COUNT\"\nentity = \"record\"\nmax = 1\n",
    );
    let out = lcm(
        &[
            "gate",
            "--db",
            db.to_str().unwrap(),
            "--config",
            config.to_str().unwrap(),
            "--base",
            "1",
        ],
        None,
    );
    assert_eq!(out.status.code(), Some(30), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    let mut found: Vec<(String, String, Value, Value, String)> = envelope["result"]["violations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| {
            (
                v["source"].as_str().unwrap().to_owned(),
                v["symbol"].as_str().unwrap().to_owned(),
                v["value"].clone(),
                v["base_value"].clone(),
                v["status"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    found.sort_by(|a, b| (&a.0, &a.1, a.2.to_string()).cmp(&(&b.0, &b.1, b.2.to_string())));
    let case = |source: &str, symbol: &str, value: i64, base: Option<i64>, status: &str| {
        (
            source.to_owned(),
            symbol.to_owned(),
            json!(value),
            json!(base),
            status.to_owned(),
        )
    };
    assert_eq!(
        found,
        [
            case("inserted.c", "a", 3, Some(2), "worsened"),
            case("inserted.c", "n", 2, None, "new"),
            case("kinds.c", "s", 3, Some(2), "worsened"),
            case("renamed.c", "q", 3, Some(2), "worsened"),
            case("twins.c", "t", 2, None, "new"),
        ]
    );
}
