//! ADR-067: `HEAP_API_COUNT` and `BLOCKING_CALL_COUNT`, the calls of a function
//! whose callee's name is in a list. Expected values are hand-derived in
//! `tests/fixtures/c/api_calls/README.md`.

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
        .join("tests/fixtures/c/api_calls")
}

/// A compilation database of `files`.
fn database(tree: &Fixture, name: &str, files: &[&str]) -> String {
    let entries: Vec<Value> = files
        .iter()
        .map(|file| {
            json!({
                "directory": project().to_str().unwrap(),
                "file": file,
                "arguments": ["clang", "-c", file],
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

/// Analyze the fixture in profiles `p` (`a.c`, `b.c`, `c.c`) and `q` (`a.c`, `c.c`) with the
/// configuration text (none: no file); the database is `db`.
fn analyze(tree: &Fixture, cache: &Fixture, db: &Path, config: Option<&str>) -> Value {
    let p = database(tree, "p", &["a.c", "b.c", "c.c"]);
    let q = database(tree, "q", &["a.c", "c.c"]);
    let mut args = vec![
        "analyze".to_owned(),
        "--cache-dir".to_owned(),
        cache.0.to_str().unwrap().to_owned(),
        "--root".to_owned(),
        project().to_str().unwrap().to_owned(),
        "--db".to_owned(),
        db.to_str().unwrap().to_owned(),
        "--compile-commands".to_owned(),
        format!("p={p}"),
        "--compile-commands".to_owned(),
        format!("q={q}"),
    ];
    if let Some(config) = config {
        let path = tree.write("lcm.toml", config.as_bytes());
        args.push("--config".to_owned());
        args.push(path.to_str().unwrap().to_owned());
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = lcm(&args);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

/// `function profile | HEAP_API_COUNT | BLOCKING_CALL_COUNT`, in a stable order.
fn table(json: &Value) -> Vec<String> {
    let mut rows = Vec::new();
    for file in json["result"]["files"].as_array().unwrap() {
        for function in file["functions"].as_array().unwrap() {
            let name = function["name"].as_str().unwrap();
            for profile in ["p", "q"] {
                let cell = |metric: &str| -> Option<String> {
                    let found: Vec<_> = function["values"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|v| v["metric_id"] == metric && v["build_profile_id"] == profile)
                        .collect();
                    let [value] = found.as_slice() else {
                        assert!(found.is_empty(), "{metric}: {found:?}");
                        return None;
                    };
                    assert_eq!(value["scope"], "I", "{metric}");
                    assert_eq!(value["entity_kind"], "function", "{metric}");
                    Some(if value["availability"] == "available" {
                        value["value"].to_string()
                    } else {
                        value["unavailable_reason"].as_str().unwrap().to_owned()
                    })
                };
                if let (Some(heap), Some(blocking)) =
                    (cell("HEAP_API_COUNT"), cell("BLOCKING_CALL_COUNT"))
                {
                    rows.push(format!("{name} {profile} | {heap} | {blocking}"));
                }
            }
        }
    }
    rows.sort();
    rows
}

fn sorted(mut rows: Vec<&str>) -> Vec<String> {
    rows.sort();
    rows.into_iter().map(str::to_owned).collect()
}

/// 契約: ADR-067。関数の辺のうち呼び出し先の名前が一覧にあるものの数の和。一覧は標準の
/// 5つに`heap_apis`を足したものと`blocking_apis`だけ。マクロは展開後の名前、関数ポインタを
/// 通す呼び出しは数えず、プロジェクトが同じ名前の関数を定義していても数える。可用性は
/// `FAN_OUT`と同じ（`E_COMPLEXITY`のとおり）で、`blocking_apis`がなければ値が数になる関数で
/// `missing_api_list`（`E_COMPLEXITY`が利用不可の関数はその理由）、空の配列は0。
#[test]
fn api_calls_count_the_callees_in_the_lists() {
    // (A) no configuration: the standard heap functions, no blocking list.
    let cache = Fixture::new();
    let tree = Fixture::new();
    let db = tree.0.join("a.sqlite");
    let none = analyze(&tree, &cache, &db, None);
    assert_eq!(
        table(&none),
        sorted(vec![
            "pool_get p | 1 | missing_api_list",
            "pool_get q | 1 | missing_api_list",
            "standard p | 6 | missing_api_list",
            "standard q | 6 | missing_api_list",
            "configured p | 2 | missing_api_list",
            "configured q | 2 | missing_api_list",
            "via_macro p | 2 | missing_api_list",
            "via_macro q | 2 | missing_api_list",
            "via_pointer p | 0 | missing_api_list",
            "via_pointer q | 0 | missing_api_list",
            "project_named p | 0 | missing_api_list",
            "project_named q | 0 | missing_api_list",
            "waits p | 0 | missing_api_list",
            "waits q | 0 | missing_api_list",
            "chosen p | unresolved_effective_structure | unresolved_effective_structure",
            "chosen q | unresolved_effective_structure | unresolved_effective_structure",
            "only_p p | 0 | missing_api_list",
            "only_p q | missing_build_profile | missing_build_profile",
        ])
    );

    // (B) `heap_apis` added and an empty `blocking_apis`: a list that counts 0.
    let cache = Fixture::new();
    let tree = Fixture::new();
    let db = tree.0.join("b.sqlite");
    let empty = analyze(
        &tree,
        &cache,
        &db,
        Some("[embedded]\nheap_apis = [\"pool_get\", \"pool_put\"]\nblocking_apis = []\n"),
    );
    assert_eq!(
        table(&empty),
        sorted(vec![
            "pool_get p | 1 | 0",
            "pool_get q | 1 | 0",
            "standard p | 6 | 0",
            "standard q | 6 | 0",
            "configured p | 6 | 0",
            "configured q | 6 | 0",
            "via_macro p | 2 | 0",
            "via_macro q | 2 | 0",
            "via_pointer p | 0 | 0",
            "via_pointer q | 0 | 0",
            "project_named p | 1 | 0",
            "project_named q | 1 | 0",
            "waits p | 0 | 0",
            "waits q | 0 | 0",
            "chosen p | unresolved_effective_structure | unresolved_effective_structure",
            "chosen q | unresolved_effective_structure | unresolved_effective_structure",
            "only_p p | 0 | 0",
            "only_p q | missing_build_profile | missing_build_profile",
        ])
    );

    // (C) `blocking_apis` only: the standard heap functions.
    let cache = Fixture::new();
    let tree = Fixture::new();
    let db = tree.0.join("c.sqlite");
    let blocking = analyze(
        &tree,
        &cache,
        &db,
        Some("[embedded]\nblocking_apis = [\"os_delay\", \"os_wait\"]\n"),
    );
    assert_eq!(
        table(&blocking),
        sorted(vec![
            "pool_get p | 1 | 0",
            "pool_get q | 1 | 0",
            "standard p | 6 | 0",
            "standard q | 6 | 0",
            "configured p | 2 | 0",
            "configured q | 2 | 0",
            "via_macro p | 2 | 0",
            "via_macro q | 2 | 0",
            "via_pointer p | 0 | 0",
            "via_pointer q | 0 | 0",
            "project_named p | 0 | 0",
            "project_named q | 0 | 0",
            "waits p | 0 | 3",
            "waits q | 0 | 3",
            "chosen p | unresolved_effective_structure | unresolved_effective_structure",
            "chosen q | unresolved_effective_structure | unresolved_effective_structure",
            "only_p p | 0 | 1",
            "only_p q | missing_build_profile | missing_build_profile",
        ])
    );

    // ADR-017: `lcm report` adds the functions' values per file: the sum, or
    // the reason of an unavailable one.
    let mut rows = Vec::new();
    for metric in ["HEAP_API_COUNT", "BLOCKING_CALL_COUNT"] {
        let out = lcm(&[
            "report",
            "--db",
            db.to_str().unwrap(),
            "--group-by",
            "file",
            "--metric",
            metric,
        ]);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        for row in report["result"]["rows"].as_array().unwrap() {
            rows.push(format!(
                "{metric} {} {} | {}",
                row["group"]["path"].as_str().unwrap(),
                row["group"]["build_profile_id"].as_str().unwrap(),
                if row["availability"] == "available" {
                    row["stats"]["sum"].to_string()
                } else {
                    row["unavailable_reason"].as_str().unwrap().to_owned()
                }
            ));
        }
    }
    for expected in [
        "HEAP_API_COUNT a.c p | 11",
        "HEAP_API_COUNT b.c p | 0",
        "HEAP_API_COUNT c.c p | unresolved_effective_structure",
        "HEAP_API_COUNT b.c q | not_applicable",
        "BLOCKING_CALL_COUNT a.c p | 3",
        "BLOCKING_CALL_COUNT b.c p | 1",
        "BLOCKING_CALL_COUNT c.c p | unresolved_effective_structure",
        "BLOCKING_CALL_COUNT b.c q | not_applicable",
    ] {
        assert!(
            rows.iter().any(|row| row == expected),
            "{expected}: {rows:?}"
        );
    }
}

/// 契約: ADR-067の補足。`missing_api_list`は`missing_build_profile`と同じく必須範囲の外で、
/// 値は理由つきで出すが、`status`と`--require-complete`の未完了には数えない。一覧がなければ
/// `complete`で`BLOCKING_CALL_COUNT`は`missing_api_list`（`HEAP_API_COUNT`は標準の一覧で数える）、
/// 一覧があれば数える。
#[test]
fn a_missing_blocking_list_does_not_make_the_result_incomplete() {
    for (config, blocking) in [
        (None, "missing_api_list"),
        (Some("[embedded]\nblocking_apis = [\"os_delay\"]\n"), "1"),
    ] {
        let cache = Fixture::new();
        let tree = Fixture::new();
        let db = tree.0.join("r.sqlite");
        let database = database(&tree, "p", &["b.c"]);
        let mut args = vec![
            "analyze".to_owned(),
            "--require-complete".to_owned(),
            "--cache-dir".to_owned(),
            cache.0.to_str().unwrap().to_owned(),
            "--root".to_owned(),
            project().to_str().unwrap().to_owned(),
            "--db".to_owned(),
            db.to_str().unwrap().to_owned(),
            "--compile-commands".to_owned(),
            format!("p={database}"),
        ];
        if let Some(config) = config {
            let path = tree.write("lcm.toml", config.as_bytes());
            args.push("--config".to_owned());
            args.push(path.to_str().unwrap().to_owned());
        }
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = lcm(&args);
        assert_eq!(out.status.code(), Some(0), "{config:?}: {out:?}");
        let json: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(json["status"], "complete", "{config:?}");
        assert_eq!(table(&json), [format!("only_p p | 0 | {blocking}")]);
    }
}
