//! `--require-complete` (ADR-006, agent-integration §2.3): an analysis with any
//! `not_available` or `unknown` value is neither stored nor printed; it ends
//! with one error envelope and exit 30. `not_applicable` is not a gap.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use rusqlite::Connection;
use serde_json::{Value, json};

fn fixture_dir(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c")
        .join(name)
}

fn database(tree: &Fixture, name: &str, dir: &Path, entries: &[(&str, &[&str])]) -> String {
    let entries: Vec<Value> = entries
        .iter()
        .map(|(file, argv)| {
            json!({"directory": dir.to_str().unwrap(), "file": file, "arguments": argv})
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

fn lcm(root: &Path, args: &[&str]) -> Output {
    let cache_tree = capture_fixture::Fixture::new();
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(["analyze", "--cache-dir", cache_tree.0.to_str().unwrap()])
        .arg("--root")
        .arg(root)
        .args(args)
        .output()
        .unwrap()
}

fn snapshots(db: &Path) -> i64 {
    Connection::open(db)
        .unwrap()
        .query_row("SELECT count(*) FROM snapshot", [], |row| row.get(0))
        .unwrap()
}

/// 契約: ADR-006 `--require-complete`。(a) すべてcompleteなら通常どおり出力し、
/// 保存して終了0。(c) `not_applicable`（選択されなかったアーム）だけの場合も終了0。
#[test]
fn a_complete_result_is_printed_and_stored_as_usual() {
    let tree = Fixture::new();
    let dir = fixture_dir("profiles");
    let cases = [
        (
            "complete",
            vec![("update.c", vec!["clang", "-DTARGET_A=1", "-c", "update.c"])],
        ),
        // The second `pick` lies in the skipped arm: not_applicable, still complete.
        (
            "not applicable only",
            vec![("arms.c", vec!["clang", "-DTARGET_A=1", "-c", "arms.c"])],
        ),
    ];
    for (name, entries) in cases {
        let entries: Vec<(&str, &[&str])> =
            entries.iter().map(|(f, a)| (*f, a.as_slice())).collect();
        let db = database(&tree, name, &dir, &entries);
        let store = tree.0.join(format!("{}.sqlite", name.replace(' ', "-")));
        let out = lcm(
            &dir,
            &[
                "--compile-commands",
                &format!("p={db}"),
                "--require-complete",
                "--db",
                store.to_str().unwrap(),
            ],
        );
        assert_eq!(out.status.code(), Some(0), "{name}: {out:?}");
        let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(envelope["status"], "complete", "{name}");
        assert_eq!(snapshots(&store), 1, "{name}");
    }
}

/// 契約: ADR-006。(b) missing headerで未完了 → 終了30、`status=error`の封筒1つ
/// （`incomplete_result`、件数とファイル）、SQLiteにスナップショットを公開しない。
/// 同じ入力は`--require-complete`なしなら`partial`で終了0。
#[test]
fn an_incomplete_result_is_refused_with_exit_30_and_not_stored() {
    let tree = Fixture::new();
    let dir = fixture_dir("profiles");
    let good = database(
        &tree,
        "good",
        &dir,
        &[("update.c", &["clang", "-c", "update.c"])],
    );
    let bad = database(
        &tree,
        "bad",
        &dir,
        &[
            ("update.c", &["clang", "-c", "update.c"]),
            ("missing.c", &["clang", "-c", "missing.c"]),
        ],
    );
    let store = tree.0.join("history.sqlite");
    let store_arg = store.to_str().unwrap();
    // An earlier complete snapshot is already published.
    let first = lcm(
        &dir,
        &[
            "--compile-commands",
            &format!("p={good}"),
            "--db",
            store_arg,
        ],
    );
    assert_eq!(first.status.code(), Some(0));
    assert_eq!(snapshots(&store), 1);

    let args = ["--compile-commands", &format!("p={bad}"), "--db", store_arg];
    let out = lcm(&dir, &[&args[..], &["--require-complete"]].concat());
    assert_eq!(out.status.code(), Some(30), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(envelope["status"], "error");
    assert_eq!(envelope["command"], "analyze");
    assert_eq!(envelope["result"], Value::Null);
    assert_eq!(envelope["error"]["code"], "incomplete_result");
    // missing.c's one function: six E values, the statements, the cognitive
    // complexity, the nesting (ADR-041), the mutations, dereferences and
    // global accesses (ADR-044), the continuations (ADR-043), the local
    // variables (ADR-049), D, the two shares (ADR-053), the coverage, the
    // selected arms, FAN_OUT (ADR-046), RECURSIVE_CALL_COUNT (ADR-066), HEAP_API_COUNT and
    // BLOCKING_CALL_COUNT (ADR-067: its E is withheld, so not their `missing_api_list`), the exit points (ADR-061), the
    // bitwise expressions (ADR-064), the volatile and register accesses
    // (ADR-065), ISR_COMPLEXITY (ADR-068), CALL_CHAIN_DEPTH and
    // REALTIME_PATH_DEPTH (ADR-075: its E, and the judgement of a function
    // without E is ISR_COMPLEXITY's); plus
    // the file's unresolved expansion count, selected arms, undefined names,
    // redefinitions, unused definitions, five include values and its
    // FUNCTION_COUNT in E (ADR-041), the two linkage values (ADR-051), the
    // three symbol dependency values (ADR-055), the two coupling values
    // (ADR-060), the variant count (ADR-063), RECORD_TYPE_COUNT in E
    // (ADR-059), TYPE_CYCLE_COUNT (ADR-062: no record, so the graph is
    // complete, and the reason is RECORD_TYPE_COUNT's),
    // FIXED_WIDTH_TYPE_RATIO (ADR-064) and ISR_COUNT (ADR-068); and update.c's three
    // include values that use the profile's graph (ADR-035) and its
    // HEADER_COUPLING (ADR-060: the profile has a failed unit) — fifty-seven
    // values, all not_available (missing_header), and missing.c's
    // STACK_ALLOCATION_ESTIMATE (ADR-074), which has its E's availability and
    // reason: fifty-eight, and the two coverage values (ADR-077) of the function
    // and of the file, likewise: sixty-two, and its STACK_PATH_ESTIMATE (ADR-078:
    // its STACK_ALLOCATION_ESTIMATE's): sixty-three. The profile gives no `.su` files
    // and no tracefiles, so update.c's two stack estimates and coverage
    // values are not_available/missing_evidence, outside the required scope
    // (ADR-074, ADR-077, ADR-078): not counted. The FAN_IN of `after` and of update.c's
    // `update` (external linkage) and the RECURSIVE_CALL_COUNT and
    // CALL_CHAIN_DEPTH of `update` (`after`'s are not_available with its E)
    // are unknown (incomplete_call_graph): the profile has a partial unit
    // (ADR-046, ADR-066, ADR-075), and so are the three values of each of
    // update.c's variables `a` and `n` (incomplete_symbol_references,
    // ADR-085): ten. `update` is no handler: its
    // REALTIME_PATH_DEPTH is not_applicable.
    assert_eq!(
        envelope["error"]["details"],
        json!({"not_available": 59, "unknown": 14, "files": ["update.c", "missing.c"], "unusable_profiles": []})
    );
    assert!(!out.stderr.is_empty());
    assert_eq!(snapshots(&store), 1, "nothing was published");

    // Without the option the same input is a partial result, stored, exit 0.
    let partial = lcm(&dir, &args);
    assert_eq!(partial.status.code(), Some(0), "{partial:?}");
    let envelope: Value = serde_json::from_slice(&partial.stdout).unwrap();
    assert_eq!(envelope["status"], "partial");
    assert_eq!(snapshots(&store), 2);
}

/// 契約: ADR-006。profileのデータベースにエントリのないファイルは、そのprofileでは
/// ビルドされないので必須範囲の外。値は`missing_build_profile`のまま出力するが、
/// 一部の構成にしかないファイル（port.cのような）や、どのデータベースにもない
/// ファイルがあっても、ほかが揃っていれば`--require-complete`を通る。
#[test]
fn a_file_built_in_some_configurations_only_passes_the_gate() {
    let tree = Fixture::new();
    let dir = fixture_dir("profiles");
    let a = database(
        &tree,
        "a",
        &dir,
        &[
            ("update.c", &["clang", "-c", "update.c"]),
            // Built for this configuration only.
            ("target.c", &["gcc", "-c", "target.c"]),
        ],
    );
    let b = database(
        &tree,
        "b",
        &dir,
        &[("update.c", &["clang", "-c", "update.c"])],
    );
    let out = lcm(
        &dir,
        &[
            "--compile-commands",
            &format!("a={a}"),
            "--compile-commands",
            &format!("b={b}"),
            "--require-complete",
            // In neither database.
            dir.join("host.c").to_str().unwrap(),
            dir.join("update.c").to_str().unwrap(),
            dir.join("target.c").to_str().unwrap(),
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(envelope["status"], "complete");
    // The gap is still visible in the values.
    let target = envelope["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == "target.c")
        .unwrap();
    let e_in_b = target["functions"][0]["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["metric_id"] == "E_COMPLEXITY" && v["build_profile_id"] == "b")
        .unwrap();
    assert_eq!(e_in_b["availability"], "not_available");
    assert_eq!(e_in_b["unavailable_reason"], "missing_build_profile");
}

/// 契約: ADR-006。判定は`--source-list`にも同じに効く。範囲を確定できない関数のある
/// ファイル（`analysis_status=partial`）は、値の欠けがなくても未完了。
#[test]
fn a_partial_file_makes_a_source_only_result_incomplete() {
    let tree = Fixture::new();
    tree.write("clean.txt", b"ordinary.c\n");
    tree.write("mixed.txt", b"ordinary.c\nstray_paren.c\n");
    let root = fixture_dir("functions");
    let run = |list: &str, gate: bool| {
        let list = tree.0.join(list);
        let mut args = vec!["--source-list", list.to_str().unwrap()];
        if gate {
            args.push("--require-complete");
        }
        lcm(&root, &args)
    };
    let clean = run("clean.txt", true);
    assert_eq!(clean.status.code(), Some(0), "{clean:?}");
    let refused = run("mixed.txt", true);
    assert_eq!(refused.status.code(), Some(30), "{refused:?}");
    let envelope: Value = serde_json::from_slice(&refused.stdout).unwrap();
    assert_eq!(envelope["error"]["code"], "incomplete_result");
    assert_eq!(
        envelope["error"]["details"]["files"],
        json!(["stray_paren.c"])
    );
    let plain = run("mixed.txt", false);
    assert_eq!(plain.status.code(), Some(0));
}
