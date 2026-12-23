#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::Path;
use std::process::{Command, Output};

use capture_fixture::Fixture;
use rusqlite::Connection;
use serde_json::Value;

/// a.c has two clean functions; b.c has a function whose S_COMPLEXITY is
/// unproven, so its value is stored as unknown (NULL value, with a reason).
fn tree() -> Fixture {
    let tree = Fixture::new();
    tree.write(
        "root/a.c",
        b"int first(int a) {\n  if (a) return 1;\n  return 0;\n}\nint second(void) { return 2; }\n",
    );
    tree.write(
        "root/b.c",
        b"int third(void) { __extension__ (0); return 0; }\n",
    );
    tree.write("list.txt", b"a.c\nb.c\n");
    let root = serde_json::to_string(tree.0.join("root").to_str().unwrap()).unwrap();
    tree.write(
        "cc/compile_commands.json",
        format!(
            r#"[{{"directory":{root},"file":"a.c","arguments":["cc","-c","a.c"]}},
               {{"directory":{root},"file":"b.c","arguments":["cc","-c","b.c"]}}]"#
        )
        .as_bytes(),
    );
    tree
}

fn analyze(tree: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .arg("analyze")
        .args(args)
        .current_dir(tree)
        .output()
        .unwrap()
}

type Row = (
    String,
    String,
    String,
    String,
    // The value as text: whole numbers and ratios compare in one type.
    Option<String>,
    Option<i64>,
    Option<i64>,
    String,
    Option<String>,
);

/// Every value of the stdout snapshot (files and functions), sorted.
fn json_values(stdout: &[u8]) -> (Vec<Row>, Value) {
    let json: Value = serde_json::from_slice(stdout).unwrap();
    let mut rows = Vec::new();
    let mut add = |value: &Value| {
        let text = |key: &str| value[key].as_str().unwrap().to_owned();
        rows.push((
            text("entity_kind"),
            text("entity_id"),
            text("metric_id"),
            text("scope"),
            value["value"].as_f64().map(|v| v.to_string()),
            value["numerator"].as_i64(),
            value["denominator"].as_i64(),
            text("availability"),
            value["unavailable_reason"].as_str().map(str::to_owned),
        ));
    };
    for file in json["result"]["files"].as_array().unwrap() {
        file["values"].as_array().unwrap().iter().for_each(&mut add);
        for function in file["functions"].as_array().unwrap() {
            function["values"]
                .as_array()
                .unwrap()
                .iter()
                .for_each(&mut add);
        }
    }
    rows.sort();
    (rows, json["result"].clone())
}

fn db_values(db: &Connection, snapshot_id: i64) -> Vec<Row> {
    let mut rows: Vec<Row> = db
        .prepare(
            "SELECT entity_kind, entity_id, metric_id, scope, value, numerator, \
             denominator, availability, unavailable_reason FROM metric_value WHERE snapshot_id = ?1",
        )
        .unwrap()
        .query_map([snapshot_id], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get::<_, Option<f64>>(4)?.map(|v| v.to_string()),
                row.get(5)?,
                row.get(6)?,
                row.get(7)?,
                row.get(8)?,
            ))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    rows.sort();
    rows
}

fn count(db: &Connection, sql: &str) -> i64 {
    db.query_row(sql, [], |row| row.get(0)).unwrap()
}

/// ADR-017: `--db` stores exactly the snapshot that stdout shows (every value of
/// files and functions, with NULL for the unknown one), in all three input modes,
/// and does not change stdout.
#[test]
fn the_database_holds_exactly_the_stdout_snapshot_in_every_input_mode() {
    let tree = tree();
    let cases: [(&str, &[&str]); 3] = [
        ("argv", &["--root", "root", "root/a.c", "root/b.c"]),
        (
            "source-list",
            &["--root", "root", "--source-list", "list.txt"],
        ),
        (
            "compile-commands",
            &[
                "--root",
                "root",
                "--compile-commands",
                "cc/compile_commands.json",
            ],
        ),
    ];
    for (mode, args) in cases {
        let db_path = tree.0.join(format!("{mode}.sqlite"));
        let db_arg = db_path.to_str().unwrap();
        let mut with_db = args.to_vec();
        with_db.extend(["--db", db_arg]);
        let stored = analyze(&tree.0, &with_db);
        assert_eq!(stored.status.code(), Some(0), "{mode}: {stored:?}");
        let plain = analyze(&tree.0, args);
        assert_eq!(
            stored.stdout, plain.stdout,
            "{mode}: stdout differs with --db"
        );

        let (values, result) = json_values(&stored.stdout);
        let db = Connection::open(&db_path).unwrap();
        assert_eq!(db_values(&db, 1), values, "{mode}");
        assert!(
            values
                .iter()
                .any(|row| row.4.is_none() && row.7 == "unknown"),
            "{mode}"
        );
        let functions = values.iter().filter(|row| row.2 == "FUNCTION_LOC").count() as i64;
        assert_eq!(
            count(&db, "SELECT count(*) FROM function_record"),
            functions,
            "{mode}"
        );
        assert_eq!(count(&db, "SELECT count(*) FROM source_file"), 2, "{mode}");
        assert_eq!(
            count(&db, "SELECT count(*) FROM build_profile"),
            result["profiles"].as_array().unwrap().len() as i64,
            "{mode}"
        );
        let version: i64 = db
            .query_row("SELECT snapshot_schema_version FROM snapshot", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(
            Some(version),
            result["snapshot_schema_version"].as_i64(),
            "{mode}"
        );
    }
}

/// ADR-017: a second analyze into the same file appends snapshot 2 and leaves 1 as it was.
#[test]
fn a_second_run_appends_without_touching_the_first_snapshot() {
    let tree = tree();
    let db_path = tree.0.join("history.sqlite");
    let db_arg = db_path.to_str().unwrap();
    let args = ["--root", "root", "--db", db_arg, "root/a.c"];
    assert_eq!(analyze(&tree.0, &args).status.code(), Some(0));
    let db = Connection::open(&db_path).unwrap();
    let first = db_values(&db, 1);
    drop(db);
    assert_eq!(analyze(&tree.0, &args).status.code(), Some(0));
    let db = Connection::open(&db_path).unwrap();
    let ids: Vec<i64> = db
        .prepare("SELECT id FROM snapshot ORDER BY id")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(ids, [1, 2]);
    assert_eq!(db_values(&db, 1), first);
    assert_eq!(db_values(&db, 2), first);
}

/// ADR-017 / agent-integration §2.3: a storage failure is exit 40 with a message on
/// stderr (and no snapshot on stdout) — a newer schema version, or a path that cannot be opened.
#[test]
fn storage_failures_exit_with_40_and_print_no_snapshot() {
    let tree = tree();
    let newer = tree.0.join("newer.sqlite");
    Connection::open(&newer)
        .unwrap()
        .pragma_update(None, "user_version", 99)
        .unwrap();
    let missing_dir = tree.0.join("no-such-dir").join("x.sqlite");
    for (db, list_mode) in [(&newer, false), (&missing_dir, false), (&newer, true)] {
        let db = db.to_str().unwrap();
        let args: &[&str] = if list_mode {
            &["--root", "root", "--source-list", "list.txt", "--db", db]
        } else {
            &["--root", "root", "--db", db, "root/a.c"]
        };
        let out = analyze(&tree.0, args);
        assert_eq!(out.status.code(), Some(40), "{args:?}: {out:?}");
        let stdout: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(stdout["result"], Value::Null, "{args:?}");
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(stderr.contains("cannot store the snapshot"), "{stderr}");
    }
    let version: i64 = Connection::open(&newer)
        .unwrap()
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 99);
}
