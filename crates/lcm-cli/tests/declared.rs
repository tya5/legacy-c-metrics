//! ADR-105: the files with a declaration of a variable. Expected values are
//! hand-derived in `tests/fixtures/c/declared/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;
#[path = "support/csv_table.rs"]
mod csv_table;
#[path = "support/html_table.rs"]
mod html_table;

use std::path::Path;
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

fn lcm(args: &[&str]) -> Output {
    let out = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    out
}

/// Analyze `files` in the profiles `p` and `q`; the database and the result.
fn analyze(tree: &Fixture, files: &[&str]) -> (String, Value) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/c/declared");
    let root = root.canonicalize().unwrap();
    // Windows: a plain path, as a build tool writes it.
    let root = root.to_str().unwrap().trim_start_matches(r"\\?\");
    let db = tree.0.join("s.sqlite").to_str().unwrap().to_owned();
    let mut args = ["analyze", "--no-cache", "--root", root, "--db", &db]
        .map(str::to_owned)
        .to_vec();
    for (name, option) in [("p", "-DFEATURE_P"), ("q", "-DFEATURE_Q")] {
        let entries: Vec<Value> = files
            .iter()
            .map(|file| {
                let arguments = ["clang", option, "-c", file];
                json!({"directory": root, "file": file, "arguments": arguments})
            })
            .collect();
        let path = tree.write(
            &format!("{name}/compile_commands.json"),
            serde_json::to_string(&entries).unwrap().as_bytes(),
        );
        args.push("--compile-commands".to_owned());
        args.push(format!("{name}={}", path.to_str().unwrap()));
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut json: Value = serde_json::from_slice(&lcm(&args).stdout).unwrap();
    (db, json["result"].take())
}

/// `path name declared_files` of every row, by path and name.
fn declared(db: &str) -> Vec<String> {
    let out = lcm(&["variables", "--db", db]);
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    let mut rows: Vec<String> = json["result"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let text = |key: &str| row[key].as_str().unwrap().to_owned();
            format!(
                "{} {} {}",
                text("path"),
                text("symbol"),
                row["declared_files"]
            )
        })
        .collect();
    rows.sort();
    rows
}

/// 契約: 定義でない`extern`宣言が書かれたファイルの、構成の和。
#[test]
fn the_files_that_declare_a_variable() {
    let tree = Fixture::new();
    let (db, _) = analyze(&tree, &["own.c", "use.c"]);
    assert_eq!(
        declared(&db),
        [
            r#"own.c hidden []"#,
            r#"own.c late ["own.c"]"#,
            r#"own.c level ["shared.h","use.c"]"#,
            r#"own.c lost []"#,
            r#"own.c made ["use.c"]"#,
            r#"own.c mode ["shared.h","use.c"]"#,
            r#"own.c set []"#,
        ]
    );
}

/// 契約: 宣言は、読んだ翻訳単位の定義に結び付く。二つのプログラムが読むヘッダーは両方のもの。
#[test]
fn a_header_of_two_programs_declares_the_variable_of_each() {
    let tree = Fixture::new();
    let (db, _) = analyze(&tree, &["prog1.c", "prog2.c"]);
    assert_eq!(
        declared(&db),
        [
            r#"prog1.c trace ["common.h"]"#,
            r#"prog1.c verbose ["common.h"]"#,
            r#"prog2.c trace ["common.h"]"#,
            r#"prog2.c verbose ["common.h"]"#,
        ]
    );
}

/// 契約: どの定義のものか決まらない宣言が、決まった一覧にないファイルにあれば、一つの構成でも
/// null。スナップショットには、宣言が構成・名前・定義ごとに残る。
#[test]
fn an_undecided_declaration_elsewhere_makes_the_list_unknown() {
    let tree = Fixture::new();
    let (db, result) = analyze(&tree, &["prog1.c", "prog2.c", "util.c"]);
    assert_eq!(
        declared(&db),
        [
            "prog1.c trace null",
            r#"prog1.c verbose ["common.h"]"#,
            "prog2.c trace null",
            r#"prog2.c verbose ["common.h"]"#,
        ]
    );

    let of = |path: &str| {
        let files = result["files"].as_array().unwrap();
        let file = files.iter().find(|file| file["path"] == path).unwrap();
        file["variable_declarations"].clone()
    };
    let one = |profile: &str, name: &str, target: Option<&str>| {
        let kind = target.map_or("ambiguous", |_| "file");
        json!({"build_profile_id": profile, "name": name, "target": target, "target_kind": kind})
    };
    assert_eq!(of("util.c"), json!([one("p", "trace", None)]));
    let header: Vec<Value> = ["p", "q"]
        .into_iter()
        .flat_map(|profile| ["trace", "verbose"].map(|name| (profile, name)))
        .flat_map(|(profile, name)| {
            [None, Some("prog1.c"), Some("prog2.c")].map(|target| one(profile, name, target))
        })
        .collect();
    assert_eq!(of("common.h"), Value::from(header));

    let csv = lcm(&["variables", "--db", &db, "--format", "csv"]).stdout;
    let table = csv_table::parse(&csv);
    let mut cells = table.column("declared_files");
    cells.sort();
    assert_eq!(cells, ["", "", r#"["common.h"]"#, r#"["common.h"]"#]);
    let html = lcm(&["variables", "--db", &db, "--format", "html"]).stdout;
    let table = html_table::parse(std::str::from_utf8(&html).unwrap(), "rows").unwrap();
    let at = table.header.iter().position(|key| key == "declared_files");
    let mut cells: Vec<&str> = table.rows.iter().map(|row| &*row[at.unwrap()]).collect();
    cells.sort();
    assert_eq!(cells, ["", "", "common.h", "common.h"]);
}
