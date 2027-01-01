//! `lcm analyze --summary` (ADR-088): counts instead of the entity records; the
//! stored snapshot, the exit code and `status` are those without it.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;
#[path = "support/elf.rs"]
mod elf_file;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use elf_file::{ALLOC, EXEC, NOBITS, PROGBITS, WRITE, elf};
use rusqlite::{Connection, types::Value as Sql};
use serde_json::{Value, json};

fn profiles() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/profiles")
}

fn lcm(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(["analyze", "--no-cache", "--root"])
        .arg(profiles())
        .args(args)
        .output()
        .unwrap()
}

/// Every row of every table, as text, but for the time each analysis ran
/// (`snapshot.created_at_utc`), which two analyses do not share.
fn contents(db: &Path) -> Vec<(String, Vec<String>)> {
    let db = Connection::open(db).unwrap();
    let tables: Vec<String> = db
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    tables
        .into_iter()
        .map(|table| {
            let mut query = db.prepare(&format!("SELECT * FROM \"{table}\"")).unwrap();
            let columns: Vec<usize> = query
                .column_names()
                .iter()
                .enumerate()
                .filter(|(_, column)| (table.as_str(), **column) != ("snapshot", "created_at_utc"))
                .map(|(at, _)| at)
                .collect();
            let mut rows: Vec<String> = query
                .query_map([], |row| {
                    let cells: Result<Vec<Sql>, _> =
                        columns.iter().map(|at| row.get(*at)).collect();
                    Ok(format!("{:?}", cells?))
                })
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            rows.sort();
            (table, rows)
        })
        .collect()
}

/// The number of values anywhere in the files of a full result.
fn values_of(files: &Value) -> u64 {
    let entities = |file: &Value, key: &str| {
        file[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|entity| entity["values"].as_array().unwrap().len())
            .sum::<usize>()
    };
    files
        .as_array()
        .unwrap()
        .iter()
        .map(|file| {
            (file["values"].as_array().unwrap().len()
                + entities(file, "functions")
                + entities(file, "macros")
                + entities(file, "records")
                + entities(file, "variables")) as u64
        })
        .sum()
}

#[test]
fn a_summary_counts_the_snapshot_it_stores() {
    let tree = Fixture::new();
    // update.c (one function, `update`) is analyzed; missing.c (one function,
    // `after`) includes a header that does not exist.
    let entries: Vec<Value> = ["update.c", "missing.c"]
        .iter()
        .map(|file| {
            json!({
                "directory": profiles().to_str().unwrap(),
                "file": file,
                "arguments": ["clang", "-c", file],
            })
        })
        .collect();
    let database = tree.write(
        "p/compile_commands.json",
        serde_json::to_string(&entries).unwrap().as_bytes(),
    );
    let profile = format!("p={}", database.display());
    let full_db = tree.0.join("full.sqlite");
    let summary_db = tree.0.join("summary.sqlite");
    let full = lcm(&[
        "--compile-commands",
        &profile,
        "--db",
        full_db.to_str().unwrap(),
    ]);
    let summary = lcm(&[
        "--compile-commands",
        &profile,
        "--db",
        summary_db.to_str().unwrap(),
        "--summary",
    ]);
    assert_eq!(full.status.code(), Some(0), "{full:?}");
    assert_eq!(summary.status.code(), Some(0), "{summary:?}");
    assert_eq!(contents(&summary_db), contents(&full_db));

    let full: Value = serde_json::from_slice(&full.stdout).unwrap();
    let summary: Value = serde_json::from_slice(&summary.stdout).unwrap();
    assert_eq!(summary["status"], "partial");
    assert_eq!(full["status"], "partial");
    assert_eq!(summary["diagnostics"], json!([]));
    let result = &summary["result"];
    assert_eq!(result["snapshot_id"], 1);
    assert_eq!(result["profiles"], full["result"]["profiles"]);
    assert_eq!(result["cache"], Value::Null);
    assert_eq!(result["files"], 2);
    // The 63 values require_complete.rs derives: 59 in missing.c say
    // missing_header; 4 in update.c, whose RECURSIVE_INCLUDE_COUNT, INCLUDE_FAN_IN,
    // CIRCULAR_INCLUDE_COUNT and HEADER_COUPLING need the whole include graph,
    // say incomplete_translation_unit (ADR-115).
    // update.c: the two stack estimates and two coverage values of `update` and
    // the two coverage values of the file have no evidence, its
    // BLOCKING_CALL_COUNT has no list, and FAN_IN, RECURSIVE_CALL_COUNT,
    // CALL_CHAIN_DEPTH of `update` and FAN_IN of `after` meet the partial unit, as
    // the three values of each of its variables `a` and `n` do (ADR-085).
    let row = |reason: &str, values: u64| json!({"build_profile_id": "p", "unavailable_reason": reason, "values": values, "files": 1});
    let mut call_graph = row("incomplete_call_graph", 4);
    call_graph["files"] = json!(2);
    assert_eq!(
        result["unavailable"],
        json!([
            call_graph,
            row("incomplete_symbol_references", 6),
            row("incomplete_translation_unit", 4),
            row("missing_api_list", 1),
            row("missing_evidence", 6),
            row("missing_header", 59),
        ])
    );
    let values = &result["values"];
    assert_eq!(values["not_available"], 1 + 6 + 59);
    assert_eq!(values["unknown"], 14);
    let total: u64 = ["available", "not_applicable", "not_available", "unknown"]
        .iter()
        .map(|key| values[key].as_u64().unwrap())
        .sum();
    assert_eq!(total, values_of(&full["result"]["files"]));
    assert_eq!(
        result["diagnostics"],
        json!([{
            "build_profile_id": "p", "severity": "error", "code": "missing_header", "count": 1,
            "first": {
                "severity": "error",
                "code": "missing_header",
                "message": "'nothere.h' file not found",
                "path": "missing.c",
                "build_profile_id": "p",
                "source_range": {"start": [1, 10], "end": [1, 10]},
                "location": {"path": "missing.c", "line": 1, "column": 10},
            },
        }])
    );
    // ADR-103: the header of missing.c, and what made the result partial:
    // `unavailable` without the values no input would give (the missing list
    // and evidence).
    assert_eq!(
        result["missing_headers"],
        json!([{"header": "nothere.h", "translation_units": 1}])
    );
    assert_eq!(
        result["incomplete"],
        json!([
            {"reason": "incomplete_call_graph", "values": 4, "files": 2},
            {"reason": "incomplete_symbol_references", "values": 6, "files": 1},
            {"reason": "incomplete_translation_unit", "values": 4, "files": 1},
            {"reason": "missing_header", "values": 59, "files": 1},
        ])
    );
    assert_eq!(
        result["incomplete_translation_units"],
        json!([{"build_profile_id": "p", "count": 1, "first": "missing.c"}])
    );

    // --require-complete refuses the same input, with or without the summary.
    let refused_db = tree.0.join("refused.sqlite");
    let refused = lcm(&[
        "--compile-commands",
        &profile,
        "--db",
        refused_db.to_str().unwrap(),
        "--summary",
        "--require-complete",
    ]);
    assert_eq!(refused.status.code(), Some(30), "{refused:?}");

    // Without --db there is nowhere to read the records from.
    let out = lcm(&["--compile-commands", &profile, "--summary"]);
    assert_eq!(out.status.code(), Some(10), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(envelope["error"]["code"], "usage_error");
}

#[test]
fn the_values_of_linked_artifacts_are_counted() {
    let tree = Fixture::new();
    let entries = json!([{
        "directory": profiles().to_str().unwrap(),
        "file": "update.c",
        "arguments": ["clang", "-c", "update.c"],
    }]);
    let database = tree.write("p/compile_commands.json", entries.to_string().as_bytes());
    // An executable with one section of each class the four sizes sum.
    let image = tree.write(
        "app.elf",
        &elf(
            2,
            &[
                (".text", PROGBITS, ALLOC | EXEC, 8),
                (".data", PROGBITS, ALLOC | WRITE, 4),
                (".bss", NOBITS, ALLOC | WRITE, 2),
            ],
        ),
    );
    let profile = format!("p={}", database.display());
    let artifact = format!("p={}", image.display());
    let summarize = |name: &str, extra: &[&str]| -> Value {
        let db = tree.0.join(name);
        let mut args = vec![
            "--compile-commands",
            &profile,
            "--db",
            db.to_str().unwrap(),
            "--summary",
        ];
        args.extend_from_slice(extra);
        let out = lcm(&args);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["result"].take()
    };
    let without = summarize("without.sqlite", &[]);
    let with = summarize("with.sqlite", &["--artifact", &artifact]);
    // TEXT_SIZE, DATA_SIZE, BSS_SIZE and BINARY_SIZE of the one artifact, all
    // available; an artifact is not an analyzed file.
    let mut expected = without.clone();
    expected["values"]["available"] = json!(without["values"]["available"].as_u64().unwrap() + 4);
    assert_eq!(with["values"], expected["values"]);
    assert_eq!(with["files"], 1);
    assert_eq!(with["unavailable"], without["unavailable"]);
}

/// `analyze --summary` of files written under `tree`, which is the root.
fn summarize_tree(tree: &Fixture, args: &[&str]) -> Value {
    let db = tree.0.join("out.sqlite");
    let out = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(["analyze", "--no-cache", "--summary", "--root"])
        .arg(&tree.0)
        .arg("--db")
        .arg(&db)
        .args(args)
        .current_dir(&tree.0)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn missing_headers_are_counted_by_units_most_first() {
    let tree = Fixture::new();
    tree.write("a.c", b"#include \"zeta.h\"\n");
    tree.write("b.c", b"#include \"zeta.h\"\n");
    tree.write("c.c", b"#include <alpha.h>\n");
    let entries: Vec<Value> = ["a.c", "b.c", "c.c"]
        .iter()
        .map(|file| {
            json!({
                "directory": tree.0.to_str().unwrap(),
                "file": file,
                "arguments": ["clang", "-c", file],
            })
        })
        .collect();
    let database = tree.write(
        "p.json",
        serde_json::to_string(&entries).unwrap().as_bytes(),
    );
    let p = format!("p={}", database.display());
    let q = format!("q={}", database.display());
    let envelope = summarize_tree(&tree, &["--compile-commands", &p, "--compile-commands", &q]);
    // Each file is one unit in each of the two profiles.
    assert_eq!(
        envelope["result"]["missing_headers"],
        json!([
            {"header": "zeta.h", "translation_units": 4},
            {"header": "alpha.h", "translation_units": 2},
        ])
    );
    // ADR-106: the first of each kind, in the order of the files.
    let diagnostics = &envelope["result"]["diagnostics"];
    assert_eq!(diagnostics[0]["count"], 3);
    assert_eq!(diagnostics[0]["first"]["path"], "a.c");
}

/// The reasons of an incomplete result that are not a value of an entity.
#[test]
fn what_is_lost_is_counted_by_its_reason() {
    let tree = Fixture::new();
    tree.write("a.c", b"int (parenthesized)(void) { return 0; }\n");
    let envelope = summarize_tree(&tree, &["a.c"]);
    assert_eq!(envelope["status"], "partial");
    // The function has no source values, and the six of the file that count
    // functions are unknown for it.
    assert_eq!(
        envelope["result"]["incomplete"],
        json!([{"reason": "unproven_source_structure", "values": 6, "files": 1}])
    );

    // ADR-091: a database entry without its file is one too.
    let tree = Fixture::new();
    tree.write("a.c", b"int one;\n");
    let entries: Vec<Value> = ["a.c", "gone.c"]
        .iter()
        .map(|file| {
            json!({
                "directory": tree.0.to_str().unwrap(),
                "file": file,
                "arguments": ["clang", "-c", file],
            })
        })
        .collect();
    let database = tree.write(
        "p.json",
        serde_json::to_string(&entries).unwrap().as_bytes(),
    );
    let p = format!("p={}", database.display());
    let envelope = summarize_tree(&tree, &["--compile-commands", &p]);
    let incomplete = envelope["result"]["incomplete"].as_array().unwrap();
    assert!(
        incomplete.contains(&json!({"reason": "source_path_invalid", "values": 0, "files": 1})),
        "{incomplete:?}"
    );
}

/// ADR-106: beside a count of nothing, how many units were not counted, and in
/// the summary what one of them said.
#[test]
fn a_failed_unit_is_said_beside_the_counts() {
    let tree = Fixture::new();
    tree.write(
        "a.c",
        b"int total;\n#ifdef BAD\n#error broken configuration\n#endif\nint get(void) { return total; }\n",
    );
    let database = |name: &str, extra: &[&str]| {
        let mut arguments = vec!["clang", "-c", "a.c"];
        arguments.extend_from_slice(extra);
        let entries =
            json!([{"directory": tree.0.to_str().unwrap(), "file": "a.c", "arguments": arguments}]);
        let path = tree.write(&format!("{name}.json"), entries.to_string().as_bytes());
        format!("{name}={}", path.display())
    };
    let p = database("p", &[]);
    let q = database("q", &["-DBAD"]);
    let envelope = summarize_tree(&tree, &["--compile-commands", &p, "--compile-commands", &q]);
    let diagnostics = envelope["result"]["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0]["build_profile_id"], "q");
    assert_eq!(diagnostics[0]["code"], "frontend_error");
    assert_eq!(diagnostics[0]["first"]["message"], "broken configuration");

    let db = tree.0.join("out.sqlite");
    let impact = |format: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_lcm"))
            .args(["impact", "--variable", "total", "--format", format, "--db"])
            .arg(&db)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        out.stdout
    };
    let json: Value = serde_json::from_slice(&impact("json")).unwrap();
    assert_eq!(
        json["result"]["counts"],
        json!([
            {"build_profile_id": "p", "functions": 1, "files": 1, "modules": 0, "incomplete_translation_units": 0},
            {"build_profile_id": "q", "functions": 0, "files": 0, "modules": 0, "incomplete_translation_units": 1},
        ])
    );
    let html = String::from_utf8(impact("html")).unwrap();
    assert!(
        html.contains("<tr><td>q</td><td>0</td><td>0</td><td>0</td><td>1</td></tr>"),
        "{html}"
    );
}
