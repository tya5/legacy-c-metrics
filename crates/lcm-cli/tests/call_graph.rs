//! ADR-046: the function call graph of each profile, stored as each
//! function's `calls`, and `FAN_OUT`/`FAN_IN` computed from it. Expected
//! values are hand-derived in `tests/fixtures/c/call_graph/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

/// The fixture project, by a plain absolute path.
fn project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/call_graph")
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

/// The function's value of `metric` in `profile`: the number or the reason.
fn cell(function: &Value, metric: &str, profile: &str) -> String {
    let found: Vec<_> = function["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["metric_id"] == metric && v["build_profile_id"] == profile)
        .collect();
    let [value] = found.as_slice() else {
        panic!("{metric} {profile}: {found:?}");
    };
    assert_eq!(value["scope"], "I", "{metric}");
    assert_eq!(value["entity_kind"], "function", "{metric}");
    if value["availability"] == "available" {
        value["value"].to_string()
    } else {
        value["unavailable_reason"].as_str().unwrap().to_owned()
    }
}

/// Each function's `FAN_OUT`/`FAN_IN` per profile it has values in, and its
/// edges (a function target by its name), sorted.
fn tables(json: &Value) -> (Vec<String>, Vec<String>) {
    let functions: Vec<(&str, &Value)> = json["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|file| {
            let path = file["path"].as_str().unwrap();
            file["functions"]
                .as_array()
                .unwrap()
                .iter()
                .map(move |function| (path, function))
        })
        .collect();
    let names: HashMap<&str, &str> = functions
        .iter()
        .map(|(_, f)| (f["id"].as_str().unwrap(), f["name"].as_str().unwrap()))
        .collect();
    let mut values = Vec::new();
    let mut edges = Vec::new();
    for (path, function) in &functions {
        let name = function["name"].as_str().unwrap();
        for profile in ["p", "q"] {
            if !function["values"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["metric_id"] == "FAN_OUT" && v["build_profile_id"] == profile)
            {
                continue;
            }
            values.push(format!(
                "{path} {name} {profile} | {} | {}",
                cell(function, "FAN_OUT", profile),
                cell(function, "FAN_IN", profile)
            ));
        }
        for edge in function["calls"].as_array().unwrap() {
            let kind = edge["target_kind"].as_str().unwrap();
            let target = match kind {
                "function" => names[edge["target"].as_str().unwrap()].to_owned(),
                "indirect" => {
                    assert_eq!(edge["target"], Value::Null);
                    "-".to_owned()
                }
                _ => edge["target"].as_str().unwrap().to_owned(),
            };
            edges.push(format!(
                "{name} {} -> {kind} {target} x{}",
                edge["build_profile_id"].as_str().unwrap(),
                edge["count"]
            ));
        }
    }
    edges.sort();
    (values, edges)
}

/// 契約: ADR-046と補足。展開後のASTで評価される呼び出しのうち、呼び出し先が関数に
/// 決まるもの（`(*leaf)(x)`、マクロの展開、文式の中、未対応の式の子を含み、
/// `__builtin_`と選ばれない式を除く）を辺にし、関数ポインタを通す呼び出しは`indirect`
/// の数にする。呼び出し先は、ヘッダーの`static`なら（ファイル、名前）、外部リンケージ
/// なら呼び出す翻訳単位にある定義、そこになければ構成の定義が1つで`function`、0で
/// `external`、2つ以上で`ambiguous`（呼ばれない重複名の定義の`FAN_IN`は0）。
/// ヘッダーの関数への辺は翻訳単位をまたいで和を取る。`FAN_OUT`は`E_COMPLEXITY`と同じ
/// 可用性、`FAN_IN`は補足の順（曖昧、呼び出し元の側の不完全）で決まる。
#[test]
fn call_graph_per_profile() {
    let cache_tree = capture_fixture::Fixture::new();
    let tree = Fixture::new();
    let p = database(&tree, "p", &["a.c", "b.c", "c.c"]);
    let q = database(&tree, "q", &["a.c", "b.c", "c.c", "lost.c"]);
    let db = tree.0.join("c.sqlite");
    let out = lcm(&[
        "analyze",
        "--cache-dir",
        cache_tree.0.to_str().unwrap(),
        "--root",
        project().to_str().unwrap(),
        "--db",
        db.to_str().unwrap(),
        "--compile-commands",
        &format!("p={p}"),
        "--compile-commands",
        &format!("q={q}"),
    ]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    let (values, edges) = tables(&json);
    // (file function profile | FAN_OUT | FAN_IN)
    assert_eq!(
        values,
        [
            "a.c helper p | 0 | 2",
            "a.c helper q | 0 | 2",
            "a.c dup p | 0 | ambiguous_call_target",
            "a.c dup q | 0 | ambiguous_call_target",
            "a.c leaf p | 0 | 5",
            "a.c leaf q | 0 | incomplete_call_graph",
            "a.c calls p | 5 | 0",
            "a.c calls q | 5 | incomplete_call_graph",
            "a.c chosen p | unresolved_effective_structure | 0",
            "a.c chosen q | unresolved_effective_structure | incomplete_call_graph",
            "a.c spare p | 0 | 0",
            "a.c spare q | 0 | incomplete_call_graph",
            "a.c made p | 1 | 1",
            "a.c made q | 1 | incomplete_call_graph",
            "b.c dup p | 0 | ambiguous_call_target",
            "b.c dup q | 0 | ambiguous_call_target",
            "b.c other p | 4 | 0",
            "b.c other q | 4 | incomplete_call_graph",
            "b.c spare p | 0 | 0",
            "b.c spare q | 0 | incomplete_call_graph",
            "c.c third p | 1 | 0",
            "c.c third q | 1 | incomplete_call_graph",
            "lost.c lost p | missing_build_profile | missing_build_profile",
            "lost.c lost q | missing_header | incomplete_call_graph",
            "util.h twice p | 0 | 2",
            "util.h twice q | missing_header | incomplete_call_graph",
        ]
    );
    let mut expected = Vec::new();
    for profile in ["p", "q"] {
        for edge in [
            "calls {} -> external ext x1",
            "calls {} -> function dup x1",
            "calls {} -> function helper x2",
            "calls {} -> function leaf x2",
            "calls {} -> function twice x1",
            "calls {} -> indirect - x3",
            "chosen {} -> function leaf x1",
            "made {} -> function leaf x1",
            "other {} -> function dup x1",
            "other {} -> function leaf x1",
            "other {} -> function made x1",
            "other {} -> function twice x1",
            "third {} -> ambiguous dup x1",
        ] {
            expected.push(edge.replace("{}", profile));
        }
    }
    expected.sort();
    assert_eq!(edges, expected);

    // ADR-017: `lcm report` reads the stored values back and aggregates them
    // as a function distribution: (metric file profile | sum or reason).
    let mut rows = Vec::new();
    for metric in ["FAN_OUT", "FAN_IN"] {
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
    assert_eq!(
        rows,
        [
            "FAN_OUT a.c p | unresolved_effective_structure",
            "FAN_OUT a.c q | unresolved_effective_structure",
            "FAN_OUT b.c p | 4",
            "FAN_OUT b.c q | 4",
            "FAN_OUT c.c p | 1",
            "FAN_OUT c.c q | 1",
            "FAN_OUT lost.c p | not_applicable",
            "FAN_OUT lost.c q | missing_header",
            "FAN_OUT util.h p | 0",
            "FAN_OUT util.h q | missing_header",
            "FAN_IN a.c p | ambiguous_call_target",
            "FAN_IN a.c q | ambiguous_call_target",
            "FAN_IN b.c p | ambiguous_call_target",
            "FAN_IN b.c q | ambiguous_call_target",
            "FAN_IN c.c p | 0",
            "FAN_IN c.c q | incomplete_call_graph",
            "FAN_IN lost.c p | not_applicable",
            "FAN_IN lost.c q | incomplete_call_graph",
            "FAN_IN util.h p | 2",
            "FAN_IN util.h q | incomplete_call_graph",
        ]
    );
}

/// The `call_graph_units` fixture's project.
fn units_project() -> PathBuf {
    project().with_file_name("call_graph_units")
}

/// A compilation database of the units of `call_graph_units`, each with its
/// extra compiler arguments.
fn units_database(tree: &Fixture, name: &str, files: &[(&str, &[&str])]) -> String {
    let entries: Vec<Value> = files
        .iter()
        .map(|(file, extra)| {
            let mut arguments = vec!["clang", "-c"];
            arguments.extend_from_slice(extra);
            arguments.push(file);
            json!({
                "directory": units_project().to_str().unwrap(),
                "file": file,
                "arguments": arguments,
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

fn units_run(tree: &Fixture, jobs: &str) -> Output {
    let p = units_database(
        tree,
        "p",
        &[
            ("l.c", &[]),
            ("u1.c", &["-DVARIANT_A"]),
            ("u2.c", &[]),
            ("u3.c", &[]),
        ],
    );
    let q = units_database(tree, "q", &[("l.c", &[]), ("u2.c", &[]), ("u3.c", &[])]);
    lcm(&[
        "analyze",
        "--no-cache",
        "--jobs",
        jobs,
        "--root",
        units_project().to_str().unwrap(),
        "--compile-commands",
        &format!("p={p}"),
        "--compile-commands",
        &format!("q={q}"),
    ])
}

/// 契約: ヘッダーの関数への辺は、それを読む翻訳単位をまたいで和を取る（ADR-046）。
/// 3つの単位が同じ内容を観測する関数（`viaheader`）も、単位ごとに違う内容を観測する
/// 関数（`pick`）も、辺の数は単位ごとの数の和で、`FAN_IN`は呼び先の側の合計になる。
#[test]
fn header_function_edges_are_summed_over_the_units_that_read_it() {
    let tree = Fixture::new();
    let out = units_run(&tree, "4");
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    let (values, edges) = tables(&json);
    // The fixture's profiles are `p` and `q`: `u1.c` is not a unit of `q`, so
    // `hdr.h` is read by two units there and `pick` selects the `other` arm
    // in both.
    let mut expected = Vec::new();
    for edge in [
        "viaheader p -> function leaf x6",
        "pick p -> function leaf x1",
        "pick p -> function other x2",
        "u1 p -> function viaheader x1",
        "u1 p -> function pick x1",
        "u2 p -> function viaheader x1",
        "u2 p -> function pick x1",
        "u3 p -> function viaheader x1",
        "u3 p -> function pick x1",
        "viaheader q -> function leaf x4",
        "pick q -> function other x2",
        "u2 q -> function viaheader x1",
        "u2 q -> function pick x1",
        "u3 q -> function viaheader x1",
        "u3 q -> function pick x1",
    ] {
        expected.push(edge.to_owned());
    }
    expected.sort();
    assert_eq!(edges, expected);
    let fan = |name: &str, profile: &str| {
        let row = values
            .iter()
            .find(|row| row.contains(&format!(" {name} {profile} |")))
            .unwrap_or_else(|| panic!("{name} {profile}: {values:?}"));
        row.split(" | ").skip(1).collect::<Vec<_>>().join("/")
    };
    assert_eq!(fan("viaheader", "p"), "1/3");
    assert_eq!(fan("pick", "p"), "2/3");
    assert_eq!(fan("leaf", "p"), "0/7");
    assert_eq!(fan("other", "p"), "0/2");
    assert_eq!(fan("viaheader", "q"), "1/2");
    assert_eq!(fan("pick", "q"), "1/2");
    assert_eq!(fan("leaf", "q"), "0/4");
    assert_eq!(fan("other", "q"), "0/2");
}

/// 契約: 単位の結果は入力順に合わせるので、台帳の値は`--jobs`にもジョブの完了順にも
/// よらない（NFR-004）。
#[test]
fn call_values_do_not_depend_on_jobs() {
    let tree = Fixture::new();
    let one = units_run(&tree, "1");
    let many = units_run(&tree, "6");
    assert_eq!(one.status.code(), Some(0), "{one:?}");
    assert_eq!(many.status.code(), Some(0), "{many:?}");
    assert_eq!(one.stdout, many.stdout);
}
