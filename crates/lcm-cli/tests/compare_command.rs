//! `lcm compare` (ADR-033, docs/diff-analysis.md §6): the values of two stored
//! snapshots. The expected values are derived by hand in
//! `tests/fixtures/c/compare/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;
#[path = "support/csv_table.rs"]
mod csv_table;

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
    let cache_tree = capture_fixture::Fixture::new();
    let mut args = vec![
        "analyze",
        "--cache-dir",
        cache_tree.0.to_str().unwrap(),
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

/// The ID of a function whose head starts on `line` with its `{` in column `open`, and
/// whose `}` is the first character of line `end` (ADR-025).
fn id(path: &str, line: u32, declaration: &str, open: u32, end: u32) -> String {
    json!([path, [line, 1], declaration, [], [[line, open], [end, 1]]]).to_string()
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
    assert_eq!(
        grow["entity_id"],
        id("edit.c", 1, "int grow ( int a )", 17, 5)
    );
    // The added line moved the `}`, which is part of the ID, but not the head.
    assert_eq!(
        grow["base_entity_id"],
        id("edit.c", 1, "int grow ( int a )", 17, 4)
    );
    assert_eq!(
        grow["base_source_range"],
        json!({"start": [1, 1], "end": [4, 1]})
    );
    assert!(grow.get("moved").is_none());
    assert_eq!(grow["metric_id"], "S_COMPLEXITY");
    assert_eq!(grow["scope"], "S");
    assert_eq!(grow["build_profile_id"], Value::Null);
    assert_eq!(grow["base_formula_version"], "LCM-BC-v1");
    assert_eq!(grow["head_formula_version"], "LCM-BC-v1");
    assert_eq!(
        grow["source_range"],
        json!({"start": [1, 1], "end": [5, 1]})
    );
    assert!(grow.get("cache_status").is_none());
    assert!(grow.get("ambiguous").is_none() && grow.get("candidates").is_none());

    // A removed value has the base's range and no head side.
    let old = &rows[1];
    assert_eq!(old["source_range"], json!({"start": [1, 1], "end": [3, 1]}));
    assert_eq!(old["head_availability"], Value::Null);
    assert_eq!(old["head_formula_version"], Value::Null);

    // `helper` changed its signature and the head has two of that name, in the arms
    // of an `#ifdef`: which one it is cannot be told (ADR-120), so it is a removal
    // and two additions, the candidates of one another.
    let before = id("move.c", 1, "int helper ( int x )", 19, 3);
    let arm = |line: u32, declaration: &str, condition: u32, open: u32| {
        json!([
            "move.c",
            [line, 1],
            declaration,
            [[condition, 1]],
            [[line, open], [line + 2, 1]]
        ])
        .to_string()
    };
    let (wide, narrow) = (
        arm(3, "long helper ( int x )", 2, 20),
        arm(7, "int helper ( int x , int y )", 6, 26),
    );
    assert_eq!(rows[2]["entity_id"], before);
    assert_eq!(rows[2]["candidates"], json!([wide, narrow]));
    for (row, after) in [(&rows[3], &wide), (&rows[4], &narrow)] {
        assert_eq!(row["entity_id"], *after);
        assert_eq!(row["candidates"], json!([before]));
        assert_eq!(row["base_availability"], Value::Null);
    }

    // The value became available: no delta, both sides' availability and reason.
    let settle = &rows[6];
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
        json!([{"kind": "snapshot_schema_version", "metric_id": null, "base": "10", "head": "49"}])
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
    assert_eq!(
        grow["entity_id"],
        id("changed.c", 2, "int grow ( int a )", 17, 6)
    );
    assert_eq!(
        grow["base_entity_id"],
        id("changed.c", 1, "int grow ( int a )", 17, 4)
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
    // Each `pick` is three lines, its `{` in column 17.
    let arm = |line: u32, condition: u32| {
        json!([
            "arms.c",
            [line, 1],
            "int pick ( int x )",
            [[condition, 1]],
            [[line, 17], [line + 2, 1]]
        ])
        .to_string()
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

/// The compared values of `file` in `compare-moved/`: (symbol, metric, delta type, base
/// value, head value, moved, base ID), one per row.
fn matched(file: &str, metrics: &str) -> Vec<(String, String, String, Value, Value, bool, Value)> {
    let tree = Fixture::new();
    let db = tree.0.join("matched.sqlite");
    for side in ["base", "head"] {
        analyze(&moved_fixture(side), &db, &[file], &[]);
    }
    let envelope = compare(&db, &["--base", "1", "--head", "2", "--metric", metrics]);
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    rows_of(&envelope, file)
        .into_iter()
        .map(|row| {
            assert!(row.get("ambiguous").is_none(), "{row}");
            (
                text(&row["symbol"]),
                text(&row["metric_id"]),
                text(&row["delta_type"]),
                row["base_value"].clone(),
                row["head_value"].clone(),
                row.get("moved").is_some(),
                row["base_entity_id"].clone(),
            )
        })
        .collect()
}

/// 契約: ADR-033の補足（E23）。本体の行数が変わってIDが変わった関数は、IDから波括弧の位置を除いた
/// 部分で先に対応し、残った関数が署名で対応する。同じ署名の2つの`pick`の1つ目に1行足すと、
/// 1つ目は`modified`で`base_entity_id`を持ち`moved`はない。2つ目は対応して、変わらないので行がない。
#[test]
fn an_edited_body_is_matched_by_the_id_without_its_braces() {
    let base_id = json!([
        "edited.c",
        [2, 1],
        "int pick ( int x )",
        [[1, 1]],
        [[2, 17], [5, 1]]
    ])
    .to_string();
    assert_eq!(
        matched("edited.c", "FUNCTION_LOC,S_COMPLEXITY"),
        [(
            "pick".to_owned(),
            "FUNCTION_LOC".to_owned(),
            "modified".to_owned(),
            json!(4),
            json!(5),
            false,
            json!(base_id)
        )]
    );
}

/// 契約: ADR-025 + ADR-033の補足（Issue #72）。1つの`{`に2つの`}`がある`pick`の、長いほうだけの
/// 本体が変わる。短いほうはIDが同じで行がなく、長いほうは波括弧を除いた部分で対応する。
#[test]
fn one_of_two_functions_that_share_a_head_is_edited() {
    let base_id = |line: u32, name: &str| id("two_ends.c", line, name, 17, 11);
    let changed = |symbol: &str, base: u32, head: u32, base_id: String| {
        (
            symbol.to_owned(),
            "FUNCTION_LOC".to_owned(),
            "modified".to_owned(),
            json!(base),
            json!(head),
            false,
            json!(base_id),
        )
    };
    assert_eq!(
        matched("two_ends.c", "FUNCTION_LOC"),
        [
            changed("pick", 11, 12, base_id(1, "int pick ( int x )")),
            changed("tail", 4, 5, base_id(8, "int tail ( int x )")),
        ]
    );
}

/// 契約: ADR-100。マクロが生成した関数（`effective_only`）はClangの名前で対応するので、
/// 名前の違う関数とは対応させない。
#[test]
fn generated_functions_of_different_names_are_not_matched() {
    let tree = Fixture::new();
    let mut sides = Vec::new();
    for side in ["base", "head"] {
        let root = moved_fixture(side);
        let database = tree.write(
            &format!("{side}.json"),
            json!([{
                "directory": root.to_str().unwrap(),
                "file": "generated.c",
                "arguments": ["clang", "-c", "generated.c"],
            }])
            .to_string()
            .as_bytes(),
        );
        sides.push((root, format!("p={}", database.to_str().unwrap())));
    }
    let db = tree.0.join("generated.sqlite");
    for (root, profile) in &sides {
        analyze(root, &db, &[], &["--compile-commands", profile]);
    }
    let envelope = compare(
        &db,
        &["--base", "1", "--head", "2", "--metric", "E_COMPLEXITY"],
    );
    let short: Vec<_> = rows(&envelope)
        .iter()
        .map(|row| {
            (
                row["symbol"].as_str().unwrap(),
                row["delta_type"].as_str().unwrap(),
                row.get("base_entity_id").is_some(),
            )
        })
        .collect();
    assert_eq!(short, [("one", "removed", false), ("two", "added", false)]);
}

fn csv(db: &Path, args: &[&str]) -> Output {
    let mut all = args.to_vec();
    all.extend(["--format", "csv"]);
    compare_output(db, &all)
}

/// `id` as one CSV field: quoted, the quotes doubled.
fn quoted_id(path: &str, line: u32, declaration: &str, open: u32, end: u32) -> String {
    format!("\"[\"\"{path}\"\",[{line},1],\"\"{declaration}\"\",[],[[{line},{open}],[{end},1]]]\"")
}

/// 契約: ADR-038。`--format csv`は見出しの行と、JSONと同じ行を同じ順で出す（列はスキーマの
/// キー順、入れ子は`_`で展開、位置は4列、ない値は空）。値は`tests/fixtures/c/compare/README.md`
/// から手で導いた。IDと`candidates`は、カンマと二重引用符を含むのでRFC 4180の引用がかかる。
#[test]
fn csv_is_the_rows_of_the_json_as_a_table() {
    let tree = Fixture::new();
    let db = source_only(&tree);
    let args = ["--base", "1", "--head", "2", "--metric", "S_COMPLEXITY"];
    let out = csv(&db, &args);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");

    let header = "ambiguous,base_availability,base_entity_id,base_formula_version,\
        base_source_range_start_line,base_source_range_start_column,\
        base_source_range_end_line,base_source_range_end_column,\
        base_unavailable_reason,base_value,build_profile_id,candidates,delta,\
        delta_type,entity,entity_id,head_availability,head_formula_version,\
        head_unavailable_reason,head_value,metric_id,moved,scope,source,\
        source_range_start_line,source_range_start_column,source_range_end_line,\
        source_range_end_column,symbol";
    let helper_before = quoted_id("move.c", 1, "int helper ( int x )", 19, 3);
    let arm = |line: u32, declaration: &str, condition: u32, open: u32| {
        format!(
            "\"[\"\"move.c\"\",[{line},1],\"\"{declaration}\"\",[[{condition},1]],\
             [[{line},{open}],[{end},1]]]\"",
            end = line + 2
        )
    };
    let helper_wide = arm(3, "long helper ( int x )", 2, 20);
    let helper_narrow = arm(7, "int helper ( int x , int y )", 6, 26);
    // `candidates` is the JSON text of the array of the other functions' IDs (each a
    // JSON string), and the whole field is quoted with its quotes doubled.
    let after_candidates = r##""[""[\""move.c\"",[3,1],\""long helper ( int x )\"",[[2,1]],[[3,20],[5,1]]]"",""[\""move.c\"",[7,1],\""int helper ( int x , int y )\"",[[6,1]],[[7,26],[9,1]]]""]""##;
    let before_candidates =
        r##""[""[\""move.c\"",[1,1],\""int helper ( int x )\"",[],[[1,19],[3,1]]]""]""##;
    // 29 fields per row, in the order of the header.
    let line = |fields: [&str; 29]| fields.join(",");
    let expected = [
        header.to_owned(),
        // edit.c: grow 2 -> 3, lines 1-4 -> 1-5: the `}` moved, not the head.
        line([
            "",
            "available",
            &quoted_id("edit.c", 1, "int grow ( int a )", 17, 4),
            "LCM-BC-v1",
            "1",
            "1",
            "4",
            "1",
            "",
            "2",
            "",
            "",
            "1",
            "modified",
            "function",
            &quoted_id("edit.c", 1, "int grow ( int a )", 17, 5),
            "available",
            "LCM-BC-v1",
            "",
            "3",
            "S_COMPLEXITY",
            "",
            "S",
            "edit.c",
            "1",
            "1",
            "5",
            "1",
            "grow",
        ]),
        // gone.c: old (1) removed, base lines 1-3.
        line([
            "",
            "available",
            "",
            "LCM-BC-v1",
            "",
            "",
            "",
            "",
            "",
            "1",
            "",
            "",
            "",
            "removed",
            "function",
            &quoted_id("gone.c", 1, "int old ( int a )", 16, 3),
            "",
            "",
            "",
            "",
            "S_COMPLEXITY",
            "",
            "S",
            "gone.c",
            "1",
            "1",
            "3",
            "1",
            "old",
        ]),
        // move.c: helper (1) removed at line 1, ambiguous with the added one.
        line([
            "true",
            "available",
            "",
            "LCM-BC-v1",
            "",
            "",
            "",
            "",
            "",
            "1",
            "",
            after_candidates,
            "",
            "removed",
            "function",
            &helper_before,
            "",
            "",
            "",
            "",
            "S_COMPLEXITY",
            "",
            "S",
            "move.c",
            "1",
            "1",
            "3",
            "1",
            "helper",
        ]),
        // move.c: helper (1) added in the first arm, lines 3-5.
        line([
            "true",
            "",
            "",
            "",
            "",
            "",
            "",
            "",
            "",
            "",
            "",
            before_candidates,
            "",
            "added",
            "function",
            &helper_wide,
            "available",
            "LCM-BC-v1",
            "",
            "1",
            "S_COMPLEXITY",
            "",
            "S",
            "move.c",
            "3",
            "1",
            "5",
            "1",
            "helper",
        ]),
        // move.c: helper (1) added in the second arm, lines 7-9.
        line([
            "true",
            "",
            "",
            "",
            "",
            "",
            "",
            "",
            "",
            "",
            "",
            before_candidates,
            "",
            "added",
            "function",
            &helper_narrow,
            "available",
            "LCM-BC-v1",
            "",
            "1",
            "S_COMPLEXITY",
            "",
            "S",
            "move.c",
            "7",
            "1",
            "9",
            "1",
            "helper",
        ]),
        // new.c: fresh (one `if`: 2) added, lines 1-4.
        line([
            "",
            "",
            "",
            "",
            "",
            "",
            "",
            "",
            "",
            "",
            "",
            "",
            "",
            "added",
            "function",
            &quoted_id("new.c", 1, "int fresh ( int a )", 18, 4),
            "available",
            "LCM-BC-v1",
            "",
            "2",
            "S_COMPLEXITY",
            "",
            "S",
            "new.c",
            "1",
            "1",
            "4",
            "1",
            "fresh",
        ]),
        // status.c: settle unknown (an unproven `do`) -> 2, lines 1-3.
        line([
            "",
            "unknown",
            "",
            "LCM-BC-v1",
            "",
            "",
            "",
            "",
            "unproven_source_structure",
            "",
            "",
            "",
            "",
            "availability_changed",
            "function",
            &quoted_id("status.c", 1, "void settle ( int x )", 20, 3),
            "available",
            "LCM-BC-v1",
            "",
            "2",
            "S_COMPLEXITY",
            "",
            "S",
            "status.c",
            "1",
            "1",
            "3",
            "1",
            "settle",
        ]),
    ]
    .join("\r\n")
        + "\r\n";
    assert_eq!(String::from_utf8(out.stdout.clone()).unwrap(), expected);

    // The same rows in the same order as the JSON, and the same bytes every time.
    let table = csv_table::parse(&out.stdout);
    let json = compare(&db, &args);
    let json_ids: Vec<&str> = rows(&json)
        .iter()
        .map(|row| row["entity_id"].as_str().unwrap())
        .collect();
    assert_eq!(table.column("entity_id"), json_ids);
    let json_values: Vec<String> = rows(&json)
        .iter()
        .map(|row| row["delta_type"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(table.column("delta_type"), json_values);
    assert_eq!(csv(&db, &args).stdout, out.stdout);

    // With every metric: as many rows as the JSON.
    let all = csv(&db, &["--base", "1", "--head", "2"]);
    assert_eq!(all.status.code(), Some(0), "{all:?}");
    assert_eq!(
        csv_table::parse(&all.stdout).rows.len(),
        rows(&compare(&db, &["--base", "1", "--head", "2"])).len()
    );
}

/// 契約: ADR-038。行がなくても見出しの行は出す（スナップショットを自分自身と比べる）。
#[test]
fn csv_without_rows_is_the_header_only() {
    let tree = Fixture::new();
    let db = source_only(&tree);
    let out = csv(&db, &["--base", "2", "--head", "2"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let table = csv_table::parse(&out.stdout);
    assert_eq!(table.header.len(), 29);
    assert_eq!(table.header[0], "ambiguous");
    assert_eq!(table.header[28], "symbol");
    assert!(table.rows.is_empty());
    assert_eq!(out.stdout.iter().filter(|&&b| b == b'\n').count(), 1);
}

/// 契約: ADR-038 + ADR-033の補足。開始位置が違うエンティティの行は`moved`と`base_entity_id`・
/// `base_source_range`の列が埋まり、対応しなかった行では空。
#[test]
fn csv_has_the_moved_columns_only_on_moved_rows() {
    let tree = Fixture::new();
    let db = tree.0.join("moved.sqlite");
    let (base, head) = (moved_fixture("base"), moved_fixture("head"));
    let files = ["arms.c", "changed.c", "defs.c", "unchanged.c"];
    analyze(&base, &db, &files, &[]);
    analyze(&head, &db, &files, &[]);
    let out = csv(
        &db,
        &["--base", "1", "--head", "2", "--metric", "S_COMPLEXITY"],
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let table = csv_table::parse(&out.stdout);
    let sources = table.column("source");
    let at = sources.iter().position(|&s| s == "changed.c").unwrap();
    // `grow` moved from lines 1-4 to lines 2-6 and gained a branch.
    let field = |name: &str| table.column(name)[at].to_owned();
    assert_eq!(field("moved"), "true");
    assert_eq!(
        field("base_entity_id"),
        id("changed.c", 1, "int grow ( int a )", 17, 4)
    );
    assert_eq!(
        field("entity_id"),
        id("changed.c", 2, "int grow ( int a )", 17, 6)
    );
    let range = |prefix: &str| {
        ["start_line", "start_column", "end_line", "end_column"]
            .map(|part| field(&format!("{prefix}_{part}")))
            .join(",")
    };
    assert_eq!(range("base_source_range"), "1,1,4,1");
    assert_eq!(range("source_range"), "2,1,6,1");
    assert_eq!(field("ambiguous"), "");
    // An arm function with a twin: ambiguous, no `moved`, a JSON list of candidates.
    let arms = sources.iter().position(|&s| s == "arms.c").unwrap();
    assert_eq!(table.column("ambiguous")[arms], "true");
    assert_eq!(table.column("moved")[arms], "");
    assert_eq!(table.column("base_entity_id")[arms], "");
    assert!(table.column("candidates")[arms].starts_with("[\""));
}

/// 契約: ADR-038。警告はstderrに人間向けに出してCSVには入れず、終了コードはJSONと同じ。
#[test]
fn csv_warnings_go_to_stderr() {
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
    let out = csv(
        &db,
        &[
            "--base",
            "1",
            "--head",
            "2",
            "--metric",
            "S_COMPLEXITY",
            "--allow-incompatible",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stderr).unwrap(),
        "lcm: warning: the snapshots differ in 1 versions: \
         formula_version S_COMPLEXITY LCM-BC-v1 -> LCM-BC-v2\n"
    );
    let table = csv_table::parse(&out.stdout);
    assert_eq!(table.column("head_formula_version")[0], "LCM-BC-v2");
    assert_eq!(table.column("base_formula_version")[0], "LCM-BC-v1");
}

/// 契約: agent-integration §2.2・ADR-038。エラー（終了10・32）は`--format csv`でもstdoutに
/// エラー封筒で、CSVの見出しは出さない。
#[test]
fn errors_stay_the_json_envelope_under_csv() {
    let tree = Fixture::new();
    let db = source_only(&tree);
    let out = csv(&db, &["--base", "1", "--head", "9"]);
    assert_eq!(out.status.code(), Some(10), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(envelope["status"], "error");
    assert_eq!(envelope["error"]["code"], "snapshot_not_found");
    assert_eq!(envelope["error"]["details"], json!({"snapshot": 9}));

    let connection = rusqlite::Connection::open(&db).unwrap();
    connection
        .execute(
            "UPDATE metric_value SET formula_version = 'LCM-BC-v2' \
             WHERE snapshot_id = 2 AND metric_id = 'S_COMPLEXITY'",
            [],
        )
        .unwrap();
    drop(connection);
    let out = csv(&db, &["--base", "1", "--head", "2"]);
    assert_eq!(out.status.code(), Some(32), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(envelope["error"]["code"], "base_snapshot_mismatch");
}
