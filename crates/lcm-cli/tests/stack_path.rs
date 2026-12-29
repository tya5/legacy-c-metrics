//! ADR-078: `STACK_PATH_ESTIMATE`, the most stack along the calls from a
//! function, and which of its reasons are outside the required scope (ADR-006
//! supplement, #84). Expected values are hand-derived in
//! `tests/fixtures/c/stack_path/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

const METRIC: &str = "STACK_PATH_ESTIMATE";

fn root(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/stack_path")
        .join(name)
}

/// The options of a profile that builds `files` and has the `.su` files of `su/`.
fn profile(tree: &Fixture, root: &Path, name: &str, files: &[&str]) -> Vec<String> {
    let entries: Vec<Value> = files
        .iter()
        .map(|file| {
            json!({
                "directory": root.to_str().unwrap(),
                "file": file,
                "arguments": ["clang", "-c", file],
            })
        })
        .collect();
    let database = tree.write(
        &format!("{name}/compile_commands.json"),
        serde_json::to_string(&entries).unwrap().as_bytes(),
    );
    vec![
        "--compile-commands".into(),
        format!("{name}={}", database.display()),
        "--stack-usage".into(),
        format!("{name}={}", root.join("su").display()),
    ]
}

fn lcm(args: &[String]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap()
}

fn analyze(root: &Path, args: &[Vec<String>]) -> Output {
    let mut all: Vec<String> = ["analyze", "--no-cache", "--root", root.to_str().unwrap()]
        .map(String::from)
        .to_vec();
    all.extend(args.concat());
    lcm(&all)
}

fn json_of(output: &Output, code: i32) -> Value {
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

/// `path function profile | value`: the bytes with the ids of their inputs, or
/// the availability and reason, which have neither inputs nor `estimated`.
fn table(json: &Value) -> Vec<String> {
    let mut rows = Vec::new();
    for file in json["result"]["files"].as_array().unwrap() {
        for function in file["functions"].as_array().unwrap() {
            for value in function["values"].as_array().unwrap() {
                if value["metric_id"] != METRIC {
                    continue;
                }
                assert_eq!(value["scope"], "EXT");
                assert_eq!(value["entity_kind"], "function");
                let cell = if value["availability"] == "available" {
                    assert_eq!(value["estimated"], true);
                    format!("{} {}", value["value"], value["evidence_inputs"])
                } else {
                    assert_eq!(value.get("estimated"), None);
                    assert_eq!(value.get("evidence_inputs"), None);
                    format!(
                        "{}/{}",
                        value["availability"].as_str().unwrap(),
                        value["unavailable_reason"].as_str().unwrap()
                    )
                };
                rows.push(format!(
                    "{} {} {} | {cell}",
                    file["path"].as_str().unwrap(),
                    function["name"].as_str().unwrap(),
                    value["build_profile_id"].as_str().unwrap(),
                ));
            }
        }
    }
    rows.sort();
    rows
}

/// 契約: ADR-078。自分のフレームと呼び出し先の最大の和、証跡の入力の和集合、可用性の順
/// 1〜5（1はその関数自身の`STACK_ALLOCATION_ESTIMATE`、2はADR-075の規則）。
#[test]
fn the_deepest_stack_along_the_calls_per_profile() {
    let tree = Fixture::new();
    let root = root("paths");
    let db = tree.0.join("s.sqlite").to_str().unwrap().to_owned();
    let out = analyze(
        &root,
        &[
            vec!["--db".into(), db.clone()],
            profile(&tree, &root, "p", &["a.c", "b.c"]),
            profile(&tree, &root, "q", &["a.c", "b.c", "lost.c"]),
        ],
    );
    let json = json_of(&out, 0);

    const EXT: &str = "unknown/external_call_path";
    const REC: &str = "unknown/recursive_call_path";
    const IND: &str = "unknown/indirect_call_path";
    const UNB: &str = "unknown/unbounded_dynamic_stack";
    const TUD: &str = "unknown/translation_unit_dependent";
    const INC: &str = "unknown/incomplete_stack_evidence";
    const NONE: &str = "not_available/missing_evidence";
    const PARTIAL: &str = "unknown/incomplete_call_graph";
    let expected = [
        ("util.h", "wrap", "40 [0,1]", PARTIAL),
        ("util.h", "differ", TUD, TUD),
        ("a.c", "leaf", "16 [0]", PARTIAL),
        ("a.c", "mid", "48 [0]", PARTIAL),
        ("a.c", "big", "200 [0]", PARTIAL),
        ("a.c", "widest", "224 [0]", PARTIAL),
        ("a.c", "via_header", "48 [0,1]", PARTIAL),
        ("a.c", "lonely", "48 [0]", PARTIAL),
        ("a.c", "lib_call", EXT, PARTIAL),
        ("a.c", "to_lib", EXT, PARTIAL),
        ("a.c", "self_rec", REC, PARTIAL),
        ("a.c", "to_rec", REC, PARTIAL),
        ("a.c", "apply", IND, PARTIAL),
        ("a.c", "to_apply", IND, PARTIAL),
        ("a.c", "nosu", NONE, NONE),
        ("a.c", "to_nosu", NONE, PARTIAL),
        ("a.c", "vla", UNB, UNB),
        ("a.c", "to_vla", UNB, PARTIAL),
        ("a.c", "to_differ", INC, PARTIAL),
        ("a.c", "all_three", UNB, PARTIAL),
        ("a.c", "two_kinds", NONE, PARTIAL),
        ("a.c", "lib_and_vla", EXT, PARTIAL),
        ("a.c", "rec_and_lib", REC, PARTIAL),
        ("a.c", "nosu_rec", NONE, NONE),
        ("b.c", "b_top", "112 [0,1]", PARTIAL),
        (
            "lost.c",
            "lost",
            "not_available/missing_build_profile",
            "not_available/missing_header",
        ),
    ];
    let mut rows: Vec<String> = expected
        .iter()
        .flat_map(|(file, name, p, q)| {
            [
                format!("{file} {name} p | {p}"),
                format!("{file} {name} q | {q}"),
            ]
        })
        .collect();
    rows.sort();
    assert_eq!(table(&json), rows);

    // The stored values are aggregated as extrema.
    let report = lcm(&[
        "report",
        "--db",
        &db,
        "--group-by",
        "file",
        "--metric",
        METRIC,
    ]
    .map(String::from));
    let report = json_of(&report, 0);
    let row = report["result"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["group"]["path"] == "b.c" && row["group"]["build_profile_id"] == "p")
        .unwrap();
    assert_eq!(row["stats"]["max"], 112);
}

/// 契約: ADR-006の補足（#84）とADR-078。プログラムの作りで決まる理由は`status`と
/// `--require-complete`に数えず、`incomplete_stack_evidence`と`translation_unit_dependent`は
/// 数える。
#[test]
fn reasons_the_program_decides_are_outside_the_required_scope() {
    let tree = Fixture::new();
    let require = vec!["--require-complete".to_owned()];

    let structural = root("structural");
    let args = [require.clone(), profile(&tree, &structural, "s", &["s.c"])];
    let json = json_of(&analyze(&structural, &args), 0);
    assert_eq!(json["status"], "complete");
    assert_eq!(
        table(&json),
        [
            "s.c apply s | unknown/indirect_call_path",
            "s.c lib_call s | unknown/external_call_path",
            "s.c self_rec s | unknown/recursive_call_path",
            "s.c to_vla s | unknown/unbounded_dynamic_stack",
            "s.c vla s | unknown/unbounded_dynamic_stack",
        ]
    );

    let paths = root("paths");
    let args = [require, profile(&tree, &paths, "p", &["a.c", "b.c"])];
    let json = json_of(&analyze(&paths, &args), 30);
    assert_eq!(json["error"]["code"], "incomplete_result");
    assert_eq!(
        json["error"]["details"],
        json!({"not_available": 0, "unknown": 3, "files": ["a.c", "util.h"], "unusable_profiles": []})
    );
}
