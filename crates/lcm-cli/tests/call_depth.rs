//! ADR-075: `CALL_CHAIN_DEPTH` and `REALTIME_PATH_DEPTH`, the longest path
//! of each profile's call graph from a function, and from an interrupt
//! handler. Expected values are hand-derived in
//! `tests/fixtures/c/call_depth/README.md`.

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
        .join("tests/fixtures/c/call_depth")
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

/// Each function's value of `metric` per profile: the number or the reason.
fn table(json: &Value, metric: &str, scope: &str) -> Vec<String> {
    let mut rows = Vec::new();
    for file in json["result"]["files"].as_array().unwrap() {
        let path = file["path"].as_str().unwrap();
        for function in file["functions"].as_array().unwrap() {
            let name = function["name"].as_str().unwrap();
            for value in function["values"].as_array().unwrap() {
                if value["metric_id"] != metric {
                    continue;
                }
                assert_eq!(value["scope"], scope);
                assert_eq!(value["entity_kind"], "function");
                rows.push(format!(
                    "{path} {name} {} | {}",
                    value["build_profile_id"].as_str().unwrap(),
                    if value["availability"] == "available" {
                        value["value"].to_string()
                    } else {
                        value["unavailable_reason"].as_str().unwrap().to_owned()
                    }
                ));
            }
        }
    }
    rows.sort();
    rows
}

/// The rows of `expected` for profile `p`, and for `q` where every unit of
/// `p` is joined by a partial one: `q`'s value of a row is its own, or
/// `incomplete` when it is `None`.
fn rows(expected: &[(&str, &str, &str, Option<&str>)], incomplete: &str) -> Vec<String> {
    let mut rows = Vec::new();
    for (file, name, p, q) in expected {
        rows.push(format!("{file} {name} p | {p}"));
        rows.push(format!("{file} {name} q | {}", q.unwrap_or(incomplete)));
    }
    rows.sort();
    rows
}

/// 契約: ADR-075。構成ごとの呼び出しグラフで、関数から辺をたどる最も長い経路の辺の数
/// （`external`の行き先は葉）。可用性はE_COMPLEXITYの利用不可、構成の不完全な翻訳単位
/// （`incomplete_call_graph`）、たどり着く関数の`ambiguous`の辺（`ambiguous_call_target`）、
/// 再帰の強連結成分（`recursive_call_path`）、`indirect`の辺（`indirect_call_path`）の順。
/// `REALTIME_PATH_DEPTH`はISRならその値と可用性、ISRでなければ`not_applicable`、判定が
/// 決められなければ`ISR_COMPLEXITY`と同じ理由。
#[test]
fn call_chain_depth_and_realtime_path_depth_per_profile() {
    let cache_tree = Fixture::new();
    let tree = Fixture::new();
    let units = ["a.c", "b.c", "c.c", "d.c"];
    let p = database(&tree, "p", &units);
    let q = database(&tree, "q", &[&units[..], &["lost.c"]].concat());
    let config = tree.write("lcm.toml", b"[embedded]\nisr_names = [\"*_IRQHandler\"]\n");
    let db = tree.0.join("c.sqlite");
    let out = lcm(&[
        "analyze",
        "--cache-dir",
        cache_tree.0.to_str().unwrap(),
        "--root",
        project().to_str().unwrap(),
        "--db",
        db.to_str().unwrap(),
        "--config",
        config.to_str().unwrap(),
        "--compile-commands",
        &format!("p={p}"),
        "--compile-commands",
        &format!("q={q}"),
    ]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();

    const REC: &str = "recursive_call_path";
    const IND: &str = "indirect_call_path";
    const AMB: &str = "ambiguous_call_target";
    const NA: &str = "not_applicable";
    const ULE: &str = "unsupported_language_extension";
    let depth = [
        ("util.h", "wrap", "1", None),
        ("a.c", "leaf", "0", None),
        ("a.c", "one", "1", None),
        ("a.c", "two", "2", None),
        ("a.c", "three", "3", None),
        ("a.c", "via_header", "4", None),
        ("a.c", "lonely", "0", None),
        ("a.c", "self_rec", REC, None),
        ("a.c", "pong", REC, None),
        ("a.c", "ping", REC, None),
        ("a.c", "to_cycle", REC, None),
        ("a.c", "apply", IND, None),
        ("a.c", "to_apply", IND, None),
        ("a.c", "fp_only", IND, None),
        ("a.c", "both", REC, None),
        ("a.c", "twin", "0", None),
        ("a.c", "TIM2_IRQHandler", "4", None),
        ("a.c", "USART1_IRQHandler", REC, None),
        ("a.c", "DMA1_IRQHandler", "1", None),
        ("b.c", "twin", "0", None),
        ("b.c", "b_user", "2", None),
        ("c.c", "calls_twin", AMB, None),
        ("c.c", "reach_amb", AMB, None),
        ("c.c", "amb_and_rec", AMB, None),
        ("d.c", "odd_IRQHandler", "1", None),
        (
            "lost.c",
            "lost",
            "missing_build_profile",
            Some("missing_header"),
        ),
    ];
    assert_eq!(
        table(&json, "CALL_CHAIN_DEPTH", "I"),
        rows(&depth, "incomplete_call_graph")
    );
    let realtime: Vec<_> = depth
        .iter()
        .map(|&(file, name, p, q)| match name {
            "TIM2_IRQHandler" | "USART1_IRQHandler" | "DMA1_IRQHandler" => (file, name, p, q),
            "odd_IRQHandler" => (file, name, ULE, Some(ULE)),
            "lost" => (file, name, p, q),
            _ => (file, name, NA, Some(NA)),
        })
        .collect();
    assert_eq!(
        table(&json, "REALTIME_PATH_DEPTH", "EMB"),
        rows(&realtime, "incomplete_call_graph")
    );

    // ADR-075: `lcm report` aggregates the stored values as extrema:
    // (file profile | max or reason).
    for (metric, expected) in [
        ("CALL_CHAIN_DEPTH", "b.c p | 2"),
        ("REALTIME_PATH_DEPTH", "b.c p | not_applicable"),
    ] {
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
        let rows: Vec<String> = report["result"]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                format!(
                    "{} {} | {}",
                    row["group"]["path"].as_str().unwrap(),
                    row["group"]["build_profile_id"].as_str().unwrap(),
                    if row["availability"] == "available" {
                        row["stats"]["max"].to_string()
                    } else {
                        row["availability"].as_str().unwrap().to_owned()
                    }
                )
            })
            .collect();
        assert!(rows.iter().any(|row| row == expected), "{metric}: {rows:?}");
    }
}
