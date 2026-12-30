//! ADR-102: the names written where no build profile gives them to the compiler.
//! Expected values are hand-derived in `tests/fixtures/c/uncompiled/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;
#[path = "support/csv_table.rs"]
mod csv_table;
#[path = "support/html_table.rs"]
mod html_table;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

fn project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/uncompiled")
}

fn lcm(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap()
}

/// Analyze the files `listed` with `profiles` (name, files, more arguments); the
/// database and the files of the result.
fn analyze(
    tree: &Fixture,
    profiles: &[(&str, &[&str], &[&str])],
    listed: &[&str],
) -> (String, Vec<Value>) {
    let root = project();
    let root = root.to_str().unwrap();
    let list = tree.write("sources.txt", listed.join("\n").as_bytes());
    let db = tree.0.join("s.sqlite").to_str().unwrap().to_owned();
    let mut command = Command::new(env!("CARGO_BIN_EXE_lcm"));
    command
        .current_dir(root)
        .args(["analyze", "--no-cache", "--root", ".", "--db", &db])
        .args(["--source-list", list.to_str().unwrap()]);
    for (name, files, more) in profiles {
        let entries: Vec<Value> = files
            .iter()
            .map(|file| {
                let arguments: Vec<&str> = ["clang", "-c", file]
                    .into_iter()
                    .chain(more.iter().copied())
                    .collect();
                json!({"directory": root, "file": file, "arguments": arguments})
            })
            .collect();
        let path = tree.write(
            &format!("{name}/compile_commands.json"),
            serde_json::to_string(&entries).unwrap().as_bytes(),
        );
        command.args([
            "--compile-commands",
            &format!("{name}={}", path.to_str().unwrap()),
        ]);
    }
    let out = command.output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    (db, json["result"]["files"].as_array().unwrap().clone())
}

/// `file:line function name` of every record.
fn records(files: &[Value]) -> Vec<String> {
    let mut found = Vec::new();
    for file in files {
        for one in file["uncompiled"].as_array().unwrap() {
            let function = file["functions"]
                .as_array()
                .unwrap()
                .iter()
                .find(|function| function["id"] == one["function_id"])
                .map_or("-", |function| function["name"].as_str().unwrap());
            assert_eq!(function == "-", one["function_id"].is_null());
            found.push(format!(
                "{}:{} {function} {}",
                file["path"].as_str().unwrap(),
                one["line"],
                one["name"].as_str().unwrap()
            ));
        }
    }
    found.sort();
    found
}

fn both_profiles(tree: &Fixture) -> (String, Vec<Value>) {
    analyze(
        tree,
        &[
            ("p", &["main.c", "own.c"], &[]),
            ("q", &["main.c", "own.c"], &["-DFEATURE_Q"]),
        ],
        &["main.c", "other.c", "own.c"],
    )
}

fn result(args: &[&str]) -> Value {
    let out = lcm(args);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    serde_json::from_slice::<Value>(&out.stdout).unwrap()["result"].clone()
}

/// `path:line symbol` of `result.uncompiled`.
fn places(impact: &Value) -> Vec<String> {
    impact["uncompiled"]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| {
            assert_eq!(one["symbol"].is_null(), one["entity_id"].is_null());
            format!(
                "{}:{} {}",
                one["path"].as_str().unwrap(),
                one["line"],
                one["symbol"].as_str().unwrap_or("-")
            )
        })
        .collect()
}

/// 契約: ADR-102の記録。どの構成のどの翻訳単位でもコンパイラに渡らなかった字句のうち、
/// 解析したファイルの変数・関数の名前だけが、行と含む関数とともに出る。
#[test]
fn names_no_unit_gave_the_compiler() {
    let (_, files) = both_profiles(&Fixture::new());
    assert_eq!(
        records(&files),
        [
            "main.c:10 step level",
            "main.c:12 step level",
            "main.c:13 step idle",
            "other.c:5 outside level",
            "other.c:5 outside mode",
            "own.c:11 next count",
            "own.c:11 next level",
            "shared.h:14 - level",
            "shared.h:15 - count",
        ]
    );
}

/// 契約: ADR-102の補足。Eを出せなかった翻訳単位は何も見なかったものとする。
#[test]
fn a_unit_without_e_saw_nothing() {
    let (_, files) = analyze(
        &Fixture::new(),
        &[("p", &["main.c"], &[]), ("r", &["broken.c"], &[])],
        &["broken.c", "main.c"],
    );
    let broken: Vec<String> = records(&files)
        .into_iter()
        .filter(|one| one.starts_with("broken.c"))
        .collect();
    assert_eq!(broken, ["broken.c:3 after level"]);
}

/// 契約: 構成のない解析では、記録を作らない。
#[test]
fn no_records_without_a_build_profile() {
    let (_, files) = analyze(&Fixture::new(), &[], &["main.c", "other.c", "own.c"]);
    assert_eq!(records(&files), Vec::<String>::new());
}

/// 契約: ADR-102の`lcm impact`。記録をパス・行の順で、`rows`と`counts`とは別に出す。同じ名前の
/// 定義をほかに持つファイルの記録は、指定したファイルのものではない。
#[test]
fn impact_lists_them_apart_from_the_rows() {
    let tree = Fixture::new();
    let (db, _) = both_profiles(&tree);
    let impact = |more: [&str; 2]| result(&["impact", "--db", &db, more[0], more[1]]);
    let level = impact(["--variable", "level"]);
    let everywhere = [
        "main.c:10 step",
        "main.c:12 step",
        "other.c:5 outside",
        "own.c:11 next",
        "shared.h:14 -",
    ];
    assert_eq!(places(&level), everywhere);
    // The code that is compiled: `step`, `mode` and, unevaluated, not `size`.
    let mut functions: Vec<&str> = level["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["symbol"].as_str().unwrap())
        .collect();
    functions.sort_unstable();
    functions.dedup();
    assert_eq!(functions, ["mode", "step"]);
    assert_eq!(level["counts"][0]["functions"], 2);
    for (changed, expected) in [
        (["--variable", "main.c:count"], vec!["shared.h:15 -"]),
        (
            ["--variable", "own.c:count"],
            vec!["own.c:11 next", "shared.h:15 -"],
        ),
        (["--function", "idle"], vec!["main.c:13 step"]),
        (["--function", "mode"], vec!["other.c:5 outside"]),
        (["--function", "mem_free"], vec![]),
    ] {
        assert_eq!(places(&impact(changed)), expected, "{changed:?}");
    }

    let config = tree.write(
        "lcm.toml",
        b"[[modules]]\nid = \"shared\"\npaths = [\"shared.h\"]\n",
    );
    let args = ["impact", "--db", &db, "--variable", "level", "--config"];
    let out = lcm(&[&args[..], &[config.to_str().unwrap(), "--format", "html"]].concat());
    let html = String::from_utf8(out.stdout).unwrap();
    let table = html_table::parse(&html, "uncompiled").unwrap();
    assert_eq!(
        table.header,
        ["path", "line", "entity_id", "symbol", "module"]
    );
    let cells: Vec<String> = table
        .rows
        .iter()
        .map(|row| format!("{}:{} {} {}", row[0], row[1], row[3], row[4]))
        .collect();
    assert_eq!(
        cells,
        [
            "main.c:10 step ",
            "main.c:12 step ",
            "other.c:5 outside ",
            "own.c:11 next ",
            "shared.h:14  shared",
        ]
    );
    let out = lcm(&[
        "impact",
        "--db",
        &db,
        "--variable",
        "level",
        "--format",
        "csv",
    ]);
    let warnings = String::from_utf8(out.stderr).unwrap();
    assert!(warnings.contains("uncompiled: 5 places"), "{warnings}");
}

/// 契約: ADR-102の`lcm variables`。記録のあるファイルを行に出し、`kind`は変えない。
#[test]
fn variables_name_the_files() {
    let tree = Fixture::new();
    let (db, _) = both_profiles(&tree);
    let variables = result(&["variables", "--db", &db]);
    let mut rows: Vec<String> = variables["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            format!(
                "{} {} {} {}",
                row["path"].as_str().unwrap(),
                row["symbol"].as_str().unwrap(),
                row["kind"].as_str().unwrap(),
                row["uncompiled_files"]
            )
        })
        .collect();
    rows.sort();
    assert_eq!(
        rows,
        [
            r#"main.c count file_private ["shared.h"]"#,
            r#"main.c level single_file ["main.c","other.c","own.c","shared.h"]"#,
            r#"own.c count never_written ["own.c","shared.h"]"#,
        ]
    );
    let out = lcm(&["variables", "--db", &db, "--format", "csv"]);
    let table = csv_table::parse(&out.stdout);
    assert!(
        table
            .column("uncompiled_files")
            .contains(&r#"["main.c","other.c","own.c","shared.h"]"#)
    );
}
