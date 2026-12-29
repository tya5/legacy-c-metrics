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
    tree.write("root/b.c", b"int third(void) { ({ 0; }); return 0; }\n");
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
    let cache_tree = capture_fixture::Fixture::new();
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(["analyze", "--cache-dir", cache_tree.0.to_str().unwrap()])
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
    // `build_profile_id`: null for S/P values, the profile for E/D.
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
            value["build_profile_id"].as_str().map(str::to_owned),
        ));
    };
    for file in json["result"]["files"].as_array().unwrap() {
        file["values"].as_array().unwrap().iter().for_each(&mut add);
        for entity in ["functions", "macros", "records", "variables"] {
            for record in file[entity].as_array().unwrap() {
                record["values"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .for_each(&mut add);
            }
        }
    }
    rows.sort();
    (rows, json["result"].clone())
}

fn db_values(db: &Connection, snapshot_id: i64) -> Vec<Row> {
    let mut rows: Vec<Row> = db
        .prepare(
            "SELECT entity_kind, entity_id, metric_id, scope, value, numerator, \
             denominator, availability, unavailable_reason, build_profile_id FROM metric_value \
             WHERE snapshot_id = ?1",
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
                row.get(9)?,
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
/// and changes stdout only by `result.snapshot_id`.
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
        // `--db` adds the stored snapshot's ID to stdout, and nothing else (ADR-045).
        let stored_text = String::from_utf8(stored.stdout.clone()).unwrap();
        assert!(stored_text.contains("\"snapshot_id\": 1,"), "{mode}");
        assert_eq!(
            stored_text
                .replacen("\"snapshot_id\": 1,", "\"snapshot_id\": null,", 1)
                .into_bytes(),
            plain.stdout,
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
/// stderr (and no snapshot on stdout) — another schema version, or a path that cannot be opened.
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

/// (file, profile, status, command hash, dependency hash)
type ProfileRow = (String, String, String, Option<String>, Option<String>);
/// (file, ordinal, id, name, effective name, origin, range as JSON)
type FunctionRow = (String, i64, String, String, Option<String>, String, String);

fn fixture_dir(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c")
        .join(name)
}

/// ADR-017 版2: ビルド構成の記録・関数の由来・E/D値（構成IDつき）も、stdoutのJSONと
/// 同じ値でSQLiteから読み戻せる。E/Dのゴールデンと同じ入力（2構成、除外アーム、
/// missing_header、effective_only）で、JSONの各事実をSQLiteと突き合わせる。
#[test]
fn profile_records_origin_and_effective_values_read_back_from_sqlite() {
    let tree = Fixture::new();
    let database = |name: &str, dir: &Path, entries: &[(&str, &[&str])]| {
        let entries: Vec<Value> = entries
            .iter()
            .map(|(file, argv)| {
                serde_json::json!({"directory": dir.to_str().unwrap(), "file": file, "arguments": argv})
            })
            .collect();
        tree.write(
            &format!("{name}/compile_commands.json"),
            serde_json::to_string(&entries).unwrap().as_bytes(),
        )
        .to_str()
        .unwrap()
        .to_owned()
    };
    let profiles = fixture_dir("profiles");
    let a = database(
        "a",
        &profiles,
        &[
            ("update.c", &["clang", "-DTARGET_A=1", "-c", "update.c"]),
            ("arms.c", &["clang", "-DTARGET_A=1", "-c", "arms.c"]),
            ("missing.c", &["clang", "-c", "missing.c"]),
        ],
    );
    let b = database(
        "b",
        &profiles,
        &[
            ("update.c", &["clang", "-c", "update.c"]),
            ("arms.c", &["clang", "-c", "arms.c"]),
        ],
    );
    let correspondence = fixture_dir("profile/correspondence");
    let braces = database(
        "p",
        &correspondence,
        &[("braces.c", &["clang", "-c", "braces.c"])],
    );
    let cases: [(&Path, Vec<String>); 2] = [
        (&profiles, vec![format!("a={a}"), format!("b={b}")]),
        (&correspondence, vec![format!("p={braces}")]),
    ];
    for (index, (root, specs)) in cases.iter().enumerate() {
        let db_path = tree.0.join(format!("effective-{index}.sqlite"));
        let mut args = vec![
            "--root",
            root.to_str().unwrap(),
            "--db",
            db_path.to_str().unwrap(),
        ];
        for spec in specs {
            args.extend(["--compile-commands", spec]);
        }
        let out = analyze(root, &args);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let (values, result) = json_values(&out.stdout);
        let db = Connection::open(&db_path).unwrap();
        assert_eq!(db_values(&db, 1), values, "case {index}");
        assert!(
            values.iter().any(|row| row.9.is_some()),
            "E/D values carry a profile"
        );

        let mut json_profiles = Vec::new();
        let mut json_functions = Vec::new();
        for file in result["files"].as_array().unwrap() {
            let path = file["path"].as_str().unwrap();
            for record in file["profiles"].as_array().unwrap() {
                json_profiles.push((
                    path.to_owned(),
                    record["build_profile_id"].as_str().unwrap().to_owned(),
                    record["analysis_status"].as_str().unwrap().to_owned(),
                    record["command_hash"].as_str().map(str::to_owned),
                    record["dependency_hash"].as_str().map(str::to_owned),
                ));
            }
            for (ordinal, function) in file["functions"].as_array().unwrap().iter().enumerate() {
                json_functions.push((
                    path.to_owned(),
                    ordinal as i64,
                    function["id"].as_str().unwrap().to_owned(),
                    function["name"].as_str().unwrap().to_owned(),
                    function["effective_name"].as_str().map(str::to_owned),
                    function["origin"].as_str().unwrap().to_owned(),
                    function["source_range"].to_string(),
                ));
            }
        }
        let db_profiles: Vec<ProfileRow> = db
            .prepare(
                "SELECT f.path, p.build_profile_id, p.analysis_status, p.command_hash, \
                 p.dependency_hash FROM file_profile p JOIN source_file f ON f.id = p.source_file_id \
                 ORDER BY p.rowid",
            )
            .unwrap()
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(db_profiles, json_profiles, "case {index}");
        assert!(!json_profiles.is_empty());
        let db_functions: Vec<FunctionRow> = db
            .prepare(
                "SELECT f.path, r.ordinal, r.function_id, r.name, r.effective_name, r.origin, \
                 json_object('start', json_array(r.start_line, r.start_column), \
                 'end', json_array(r.end_line, r.end_column)) \
                 FROM function_record r JOIN source_file f ON f.id = r.source_file_id ORDER BY r.id",
            )
            .unwrap()
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        // Compare the ranges as JSON values, not as text.
        let as_value = |text: &str| serde_json::from_str::<Value>(text).unwrap();
        assert_eq!(db_functions.len(), json_functions.len(), "case {index}");
        for (stored, expected) in db_functions.iter().zip(&json_functions) {
            assert_eq!(&stored.0, &expected.0);
            assert_eq!(
                (stored.1, &stored.2, &stored.3, &stored.4, &stored.5),
                (
                    expected.1,
                    &expected.2,
                    &expected.3,
                    &expected.4,
                    &expected.5
                )
            );
            assert_eq!(as_value(&stored.6), as_value(&expected.6));
        }
        if index == 1 {
            assert!(json_functions.iter().any(|f| f.5 == "effective_only"));
        }
    }
}
