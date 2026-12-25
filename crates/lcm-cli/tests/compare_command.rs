//! `lcm compare` (ADR-033, docs/diff-analysis.md §6): the values of two stored
//! snapshots. The expected values are derived by hand in
//! `tests/fixtures/c/compare/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/compare")
        .join(name)
}

fn moved_fixture(name: &str) -> PathBuf {
    fixture("../compare-moved").join(name)
}

fn lcm(root: Option<&Path>, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_lcm"));
    command.args(args);
    if let Some(root) = root {
        // FILE arguments are relative to the current directory: the root.
        command.current_dir(root);
    }
    command.output().unwrap()
}

fn analyze(root: &Path, db: &Path, files: &[&str], extra: &[&str]) {
    let mut args = vec![
        "analyze",
        "--root",
        root.to_str().unwrap(),
        "--db",
        db.to_str().unwrap(),
    ];
    args.extend(extra);
    args.extend(files);
    let out = lcm(Some(root), &args);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
}

/// `base/` is snapshot 1 and `head/` snapshot 2 of one database.
fn source_only(tree: &Fixture) -> PathBuf {
    let db = tree.0.join("c.sqlite");
    analyze(
        &fixture("base"),
        &db,
        &["edit.c", "gone.c", "keep.c", "move.c", "status.c"],
        &[],
    );
    analyze(
        &fixture("head"),
        &db,
        &["edit.c", "keep.c", "move.c", "new.c", "status.c"],
        &[],
    );
    db
}

fn compare_output(db: &Path, args: &[&str]) -> Output {
    let mut all = vec!["compare", "--db", db.to_str().unwrap()];
    all.extend(args);
    lcm(None, &all)
}

fn compare(db: &Path, args: &[&str]) -> Value {
    let out = compare_output(db, args);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn rows(envelope: &Value) -> &Vec<Value> {
    envelope["result"]["rows"].as_array().unwrap()
}

fn id(path: &str, line: u32, declaration: &str) -> String {
    json!([path, [line, 1], declaration, []]).to_string()
}

/// 契約: ADR-033。値が変わったもの（modified）、可用性が変わったもの、片側にしかない
/// entity（added/removed）だけが行になり、変わらない値は出ない。同じファイルに同じ名前の
/// addedとremovedの関数があれば、両方がambiguousで互いのIDを候補に持つ。行の順はパス、
/// entityの種類、IDの順で、出力はバイト単位で決定的。
#[test]
fn changed_added_removed_and_ambiguous_functions_are_the_rows() {
    let tree = Fixture::new();
    let db = source_only(&tree);
    let args = ["--base", "1", "--head", "2", "--metric", "S_COMPLEXITY"];
    let envelope = compare(&db, &args);
    assert_eq!(envelope["command"], "compare");
    assert_eq!(envelope["status"], "complete");
    assert_eq!(envelope["diagnostics"], json!([]));
    assert_eq!(envelope["result"]["base_snapshot_id"], 1);
    assert_eq!(envelope["result"]["head_snapshot_id"], 2);
    assert_eq!(envelope["result"]["incompatibilities"], json!([]));

    let short: Vec<_> = rows(&envelope)
        .iter()
        .map(|row| {
            (
                row["source"].as_str().unwrap(),
                row["symbol"].as_str().unwrap(),
                row["delta_type"].as_str().unwrap(),
                row["base_value"].clone(),
                row["head_value"].clone(),
                row["delta"].clone(),
                row["ambiguous"].as_bool().unwrap_or(false),
            )
        })
        .collect();
    assert_eq!(
        short,
        [
            (
                "edit.c",
                "grow",
                "modified",
                json!(2),
                json!(3),
                json!(1),
                false
            ),
            (
                "gone.c",
                "old",
                "removed",
                json!(1),
                json!(null),
                json!(null),
                false
            ),
            (
                "move.c",
                "helper",
                "removed",
                json!(1),
                json!(null),
                json!(null),
                true
            ),
            (
                "move.c",
                "helper",
                "added",
                json!(null),
                json!(1),
                json!(null),
                true
            ),
            (
                "new.c",
                "fresh",
                "added",
                json!(null),
                json!(2),
                json!(null),
                false
            ),
            (
                "status.c",
                "settle",
                "availability_changed",
                json!(null),
                json!(2),
                json!(null),
                false
            ),
        ]
    );
    let rows = self::rows(&envelope);

    // A modified value: both sides, the formula versions, the head's range.
    let grow = &rows[0];
    assert_eq!(grow["entity"], "function");
    assert_eq!(grow["entity_id"], id("edit.c", 1, "int grow ( int a )"));
    assert_eq!(grow["metric_id"], "S_COMPLEXITY");
    assert_eq!(grow["scope"], "S");
    assert_eq!(grow["build_profile_id"], Value::Null);
    assert_eq!(grow["base_formula_version"], "LCM-BC-v1");
    assert_eq!(grow["head_formula_version"], "LCM-BC-v1");
    assert_eq!(
        grow["source_range"],
        json!({"start": [1, 1], "end": [5, 1]})
    );
    assert_eq!(grow["cache_status"], "none");
    assert!(grow.get("ambiguous").is_none() && grow.get("candidates").is_none());

    // A removed value has the base's range and no head side.
    let old = &rows[1];
    assert_eq!(old["source_range"], json!({"start": [1, 1], "end": [3, 1]}));
    assert_eq!(old["head_availability"], Value::Null);
    assert_eq!(old["head_formula_version"], Value::Null);

    // A function of the same name whose signature changed is a removal and an
    // addition, each the other's candidate (nothing is matched by name alone).
    let (before, after) = (
        id("move.c", 1, "int helper ( int x )"),
        id("move.c", 2, "int helper ( int x , int y )"),
    );
    assert_eq!(rows[2]["entity_id"], before);
    assert_eq!(rows[2]["candidates"], json!([after]));
    assert_eq!(rows[3]["entity_id"], after);
    assert_eq!(rows[3]["candidates"], json!([before]));
    assert_eq!(rows[3]["base_availability"], Value::Null);

    // The value became available: no delta, both sides' availability and reason.
    let settle = &rows[5];
    assert_eq!(settle["base_availability"], "unknown");
    assert_eq!(
        settle["base_unavailable_reason"],
        "unproven_source_structure"
    );
    assert_eq!(settle["head_availability"], "available");
    assert_eq!(settle["head_unavailable_reason"], Value::Null);

    // The same bytes every time (NFR-004).
    let again = compare_output(&db, &args);
    assert_eq!(again.stdout, compare_output(&db, &args).stdout);

    // With every metric: the unchanged file has no row, and the file values of
    // the rewritten files are rows of the `file` entity (`LOC` 4 → 5 in edit.c).
    let all = compare(&db, &["--base", "1", "--head", "2"]);
    assert!(rows_of(&all, "keep.c").is_empty());
    let loc = rows_of(&all, "edit.c")
        .into_iter()
        .find(|row| row["metric_id"] == "LOC")
        .expect("LOC changed");
    assert_eq!(loc["entity"], "file");
    assert_eq!(loc["entity_id"], "edit.c");
    assert_eq!(loc["symbol"], Value::Null);
    assert_eq!(loc["source_range"], Value::Null);
    assert_eq!(
        (
            loc["base_value"].clone(),
            loc["head_value"].clone(),
            loc["delta"].clone()
        ),
        (json!(4), json!(5), json!(1))
    );
    // A snapshot against itself has nothing to say.
    let same = compare(&db, &["--base", "2", "--head", "2"]);
    assert!(self::rows(&same).is_empty());
}

fn rows_of<'a>(envelope: &'a Value, source: &str) -> Vec<&'a Value> {
    rows(envelope)
        .iter()
        .filter(|row| row["source"] == source)
        .collect()
}

/// 契約: ADR-033。値はmetric・scope・build profile IDが同じもの同士を比べる。片側にしかない
/// profileの値はadded/removedになる。
#[test]
fn values_are_compared_per_build_profile_and_a_profile_on_one_side_is_added() {
    let tree = Fixture::new();
    let root = fixture("profile");
    let database = |name: &str, flags: &[&str]| -> String {
        let mut arguments = vec!["clang"];
        arguments.extend(flags);
        arguments.extend(["-c", "x.c"]);
        tree.write(
            &format!("{name}/compile_commands.json"),
            serde_json::to_string(&json!([
                {"directory": root.to_str().unwrap(), "file": "x.c", "arguments": arguments}
            ]))
            .unwrap()
            .as_bytes(),
        )
        .to_str()
        .unwrap()
        .to_owned()
    };
    let db = tree.0.join("p.sqlite");
    analyze(
        &root,
        &db,
        &[],
        &[
            "--compile-commands",
            &format!("p={}", database("base-p", &[])),
        ],
    );
    analyze(
        &root,
        &db,
        &[],
        &[
            "--compile-commands",
            &format!("p={}", database("head-p", &["-DWIDE"])),
            "--compile-commands",
            &format!("q={}", database("head-q", &[])),
        ],
    );
    let envelope = compare(
        &db,
        &["--base", "1", "--head", "2", "--metric", "E_COMPLEXITY"],
    );
    let short: Vec<_> = rows(&envelope)
        .iter()
        .map(|row| {
            (
                row["build_profile_id"].as_str().unwrap(),
                row["delta_type"].as_str().unwrap(),
                row["base_value"].clone(),
                row["head_value"].clone(),
                row["delta"].clone(),
            )
        })
        .collect();
    assert_eq!(
        short,
        [
            ("p", "modified", json!(2), json!(3), json!(1)),
            ("q", "added", json!(null), json!(2), json!(null)),
        ]
    );
    // And the other way round, `q` is gone and `p` goes back.
    let back = compare(
        &db,
        &["--base", "2", "--head", "1", "--metric", "E_COMPLEXITY"],
    );
    let short: Vec<_> = rows(&back)
        .iter()
        .map(|row| {
            (
                row["build_profile_id"].as_str().unwrap(),
                row["delta_type"].as_str().unwrap(),
                row["delta"].clone(),
            )
        })
        .collect();
    assert_eq!(
        short,
        [("p", "modified", json!(-1)), ("q", "removed", json!(null))]
    );
}

/// 契約: ADR-033・FR-024。値の式の版かスナップショットのスキーマ版が二つで違えば、
/// `base_snapshot_mismatch`（終了32）。`--allow-incompatible`では実行し、違いを`incompatible_base`
/// 警告と`incompatibilities`に残す。版が同じmetricだけを比べるなら不一致ではない。
#[test]
fn different_versions_are_a_mismatch_unless_allowed() {
    let tree = Fixture::new();
    let db = source_only(&tree);
    let connection = rusqlite::Connection::open(&db).unwrap();
    connection
        .execute(
            "UPDATE metric_value SET formula_version = 'LCM-BC-v2' \
             WHERE snapshot_id = 2 AND metric_id = 'S_COMPLEXITY'",
            [],
        )
        .unwrap();
    drop(connection);
    let base_head = ["--base", "1", "--head", "2"];
    let differences = json!([{
        "kind": "formula_version",
        "metric_id": "S_COMPLEXITY",
        "base": "LCM-BC-v1",
        "head": "LCM-BC-v2",
    }]);

    let mut args = base_head.to_vec();
    args.extend(["--metric", "S_COMPLEXITY"]);
    let out = compare_output(&db, &args);
    assert_eq!(out.status.code(), Some(32), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(envelope["status"], "error");
    assert_eq!(envelope["result"], Value::Null);
    assert_eq!(envelope["error"]["code"], "base_snapshot_mismatch");
    assert_eq!(
        envelope["error"]["details"],
        json!({"base_snapshot_id": 1, "head_snapshot_id": 2, "incompatibilities": differences})
    );

    // Without `--metric` the same metric decides.
    assert_eq!(compare_output(&db, &base_head).status.code(), Some(32));
    // A metric of the same version is compared.
    let mut args = base_head.to_vec();
    args.extend(["--metric", "FUNCTION_LOC"]);
    assert_eq!(compare_output(&db, &args).status.code(), Some(0));

    let mut args = base_head.to_vec();
    args.extend(["--metric", "S_COMPLEXITY", "--allow-incompatible"]);
    let envelope = compare(&db, &args);
    assert_eq!(envelope["result"]["incompatibilities"], differences);
    assert_eq!(envelope["diagnostics"][0]["code"], "incompatible_base");
    assert_eq!(envelope["diagnostics"][0]["severity"], "warning");
    let grow = rows_of(&envelope, "edit.c");
    assert_eq!(grow[0]["base_formula_version"], "LCM-BC-v1");
    assert_eq!(grow[0]["head_formula_version"], "LCM-BC-v2");

    // The snapshot schema version.
    let connection = rusqlite::Connection::open(&db).unwrap();
    connection
        .execute(
            "UPDATE snapshot SET snapshot_schema_version = 10 WHERE id = 1",
            [],
        )
        .unwrap();
    drop(connection);
    let mut args = base_head.to_vec();
    args.extend(["--metric", "FUNCTION_LOC"]);
    let out = compare_output(&db, &args);
    assert_eq!(out.status.code(), Some(32), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        envelope["error"]["details"]["incompatibilities"],
        json!([{"kind": "snapshot_schema_version", "metric_id": null, "base": "10", "head": "12"}])
    );
}

/// 契約: agent-integration §2.3。存在しないスナップショットは`snapshot_not_found`、未知のmetricは
/// `invalid_report_option`（どちらも終了10）。
#[test]
fn unknown_snapshots_and_metrics_are_input_errors() {
    let tree = Fixture::new();
    let db = source_only(&tree);
    for (args, code, details) in [
        (
            ["--base", "1", "--head", "9"],
            "snapshot_not_found",
            json!({"snapshot": 9}),
        ),
        (
            ["--base", "7", "--head", "2"],
            "snapshot_not_found",
            json!({"snapshot": 7}),
        ),
    ] {
        let out = compare_output(&db, &args);
        assert_eq!(out.status.code(), Some(10), "{out:?}");
        let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(envelope["error"]["code"], code);
        assert_eq!(envelope["error"]["details"], details);
    }
    let out = compare_output(&db, &["--base", "1", "--head", "2", "--metric", "NOPE"]);
    assert_eq!(out.status.code(), Some(10), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(envelope["error"]["code"], "invalid_report_option");
    assert_eq!(
        envelope["error"]["details"],
        json!({"option": "metric", "value": "NOPE"})
    );
}

/// 契約: ADR-033の補足（位置だけが違うエンティティの対応）。IDで対応しなかった関数・マクロ定義は、
/// 同じファイルで関数はIDの署名、マクロ定義は名前がbaseとheadにちょうど一つずつなら同じ
/// エンティティで、値を通常どおり比べる（変わらなければ行なし）。行は`entity_id`・`source_range`が
/// headのもので、`moved: true`とbaseの`base_entity_id`・`base_source_range`を持つ。一意でなければ
/// `added`・`removed`と`ambiguous`・`candidates`のまま。マクロ定義のIDは位置だけなので、
/// 行の挿入で別の定義がその位置に来ても、名前が違えば同じエンティティではない。
#[test]
fn entities_that_only_moved_are_matched_by_signature_and_name() {
    let tree = Fixture::new();
    let db = tree.0.join("moved.sqlite");
    let (base, head) = (moved_fixture("base"), moved_fixture("head"));
    let files = ["arms.c", "changed.c", "defs.c", "unchanged.c"];
    analyze(&base, &db, &files, &[]);
    analyze(&head, &db, &files, &[]);
    let envelope = compare(
        &db,
        &[
            "--base",
            "1",
            "--head",
            "2",
            "--metric",
            "S_COMPLEXITY,M_PARAMETER_COUNT",
        ],
    );
    let rows = rows(&envelope);
    // unchanged.c: `keep` moved one line down with the same values: no row.
    assert!(rows_of(&envelope, "unchanged.c").is_empty());

    // changed.c: `grow` moved and gained a branch.
    let grow = rows_of(&envelope, "changed.c");
    assert_eq!(grow.len(), 1);
    let grow = grow[0];
    assert_eq!(grow["delta_type"], "modified");
    assert_eq!(
        (
            grow["base_value"].clone(),
            grow["head_value"].clone(),
            grow["delta"].clone()
        ),
        (json!(2), json!(3), json!(1))
    );
    assert_eq!(grow["moved"], true);
    assert_eq!(grow["entity_id"], id("changed.c", 2, "int grow ( int a )"));
    assert_eq!(
        grow["base_entity_id"],
        id("changed.c", 1, "int grow ( int a )")
    );
    assert_eq!(
        grow["source_range"],
        json!({"start": [2, 1], "end": [6, 1]})
    );
    assert_eq!(
        grow["base_source_range"],
        json!({"start": [1, 1], "end": [4, 1]})
    );
    assert!(grow.get("ambiguous").is_none());

    // defs.c: an inserted `EXTRA` takes the position of `LIMIT`, and `LIMIT` that of
    // `ADD`; they are matched by name. `LIMIT` is unchanged (no row), `ADD` gained
    // a parameter, `EXTRA` is new.
    let defs: Vec<_> = rows_of(&envelope, "defs.c")
        .into_iter()
        .map(|row| {
            (
                row["symbol"].as_str().unwrap(),
                row["delta_type"].as_str().unwrap(),
                row["base_value"].clone(),
                row["head_value"].clone(),
                row["moved"].as_bool().unwrap_or(false),
            )
        })
        .collect();
    assert_eq!(
        defs,
        [
            ("EXTRA", "added", json!(null), json!(null), false),
            ("ADD", "modified", json!(1), json!(2), true),
        ]
    );
    let add = rows_of(&envelope, "defs.c")[1];
    assert_eq!(add["entity"], "macro");
    assert_eq!(add["entity_id"], json!(["defs.c", [3, 9]]).to_string());
    assert_eq!(add["base_entity_id"], json!(["defs.c", [2, 9]]).to_string());
    assert_eq!(
        add["source_range"],
        json!({"start": [3, 1], "end": [3, 29]})
    );
    assert_eq!(
        add["base_source_range"],
        json!({"start": [2, 1], "end": [2, 24]})
    );
    let extra = rows_of(&envelope, "defs.c")[0];
    assert_eq!(extra["head_availability"], "not_applicable");
    assert!(extra.get("moved").is_none() && extra.get("base_entity_id").is_none());

    // arms.c: two functions of one signature in the arms of an `#if` moved one line
    // down. The signature is not unique, so nothing is matched: both are removed and
    // added, each ambiguous with both of the other side as candidates.
    let arms = rows_of(&envelope, "arms.c");
    let short: Vec<_> = arms
        .iter()
        .map(|row| {
            (
                row["delta_type"].as_str().unwrap(),
                row["entity_id"].as_str().unwrap(),
                row["ambiguous"].clone(),
                row["moved"].clone(),
            )
        })
        .collect();
    let arm = |line: u32, condition: u32| {
        json!(["arms.c", [line, 1], "int pick ( int x )", [[condition, 1]]]).to_string()
    };
    assert_eq!(
        short,
        [
            ("removed", arm(2, 1).as_str(), json!(true), Value::Null),
            ("added", arm(3, 2).as_str(), json!(true), Value::Null),
            ("removed", arm(6, 5).as_str(), json!(true), Value::Null),
            ("added", arm(7, 6).as_str(), json!(true), Value::Null),
        ]
    );
    assert_eq!(arms[0]["candidates"], json!([arm(3, 2), arm(7, 6)]));
    assert_eq!(arms[1]["candidates"], json!([arm(2, 1), arm(6, 5)]));
    assert_eq!(rows.len(), 1 + 2 + 4);
}
