//! ADR-114: the names a macro leads to, where no build profile gives the macro's
//! name to the compiler. Expected values are hand-derived in
//! `tests/fixtures/c/uncompiled_macros/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;
#[path = "support/html_table.rs"]
mod html_table;

use std::path::{Path, PathBuf};
use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

fn project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/uncompiled_macros")
}

fn lcm(args: &[&str]) -> Vec<u8> {
    let out = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .current_dir(project())
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    out.stdout
}

fn result(args: &[&str]) -> Value {
    serde_json::from_slice::<Value>(&lcm(args)).unwrap()["result"].take()
}

/// The database and the result of the analysis.
fn analyze(tree: &Fixture) -> (String, Value) {
    let root = project();
    let entries: Vec<Value> = ["a.c", "b.c"]
        .iter()
        .map(|file| json!({"directory": root, "file": file, "arguments": ["clang", "-c", file]}))
        .collect();
    let commands = tree.write(
        "compile_commands.json",
        serde_json::to_string(&entries).unwrap().as_bytes(),
    );
    let list = tree.write("sources.txt", b"a.c\nb.c\nout.c");
    let db = tree.0.join("s.sqlite").to_str().unwrap().to_owned();
    let analyzed = result(&[
        "analyze",
        "--no-cache",
        "--root",
        ".",
        "--db",
        &db,
        "--source-list",
        list.to_str().unwrap(),
        "--compile-commands",
        &format!("p={}", commands.to_str().unwrap()),
    ]);
    (db, analyzed)
}

fn macro_of(one: &Value) -> &str {
    one["macro"].as_str().unwrap_or("-")
}

/// 契約: ADR-114の記録。マクロの名前は、見え得る`#define`をたどって着く名前の記録になり、行、
/// 名前、`macro`（nullが先）の順に並ぶ（ファイルは入力順で、ヘッダーは後）。
#[test]
fn a_macro_stands_for_the_names_it_leads_to() {
    let (_, analyzed) = analyze(&Fixture::new());
    let found: Vec<String> = analyzed["files"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|file| {
            let path = file["path"].as_str().unwrap();
            file["uncompiled"]
                .as_array()
                .unwrap()
                .iter()
                .map(move |one| {
                    let (line, name) = (&one["line"], one["name"].as_str().unwrap());
                    format!("{path}:{line} {name} {}", macro_of(one))
                })
        })
        .collect();
    assert_eq!(
        found,
        [
            "a.c:6 data -",
            "a.c:14 data cur_level",
            "a.c:15 data show_level",
            "a.c:16 other PING",
            "a.c:17 count -",
            "a.c:18 count COUNT",
            "a.c:19 reset -",
            "a.c:19 reset_at reset",
            "a.c:20 data PICK",
            "a.c:20 other PICK",
            "a.c:21 data BUF",
            "a.c:22 data LATE",
            "b.c:6 other -",
            "b.c:11 other BUF",
            "out.c:3 data show_level",
            "out.c:9 data -",
            "out.c:9 data cur_level",
            "macros.h:7 data cur_level",
            "macros.h:8 other -",
            "macros.h:8 other PONG",
            "macros.h:9 other PING",
            "macros.h:11 count -",
            "macros.h:12 reset_at -",
            "macros.h:14 data -",
            "macros.h:16 other -",
        ]
    );
}

/// 契約: ADR-114の出力。`lcm impact`の`uncompiled`は`macro`を持ち、HTMLはそれを添える。
/// `lcm variables`の`uncompiled_files`には、マクロを通した記録のファイルも入る。
#[test]
fn impact_and_variables_show_them() {
    let tree = Fixture::new();
    let (db, _) = analyze(&tree);
    let places = |changed: [&str; 2]| -> Vec<String> {
        result(&["impact", "--db", &db, changed[0], changed[1]])["uncompiled"]
            .as_array()
            .unwrap()
            .iter()
            .map(|one| {
                let path = one["path"].as_str().unwrap();
                format!("{path}:{} {}", one["line"], macro_of(one))
            })
            .collect()
    };
    assert_eq!(
        places(["--variable", "other"]),
        [
            "a.c:16 PING",
            "a.c:20 PICK",
            "b.c:6 -",
            "b.c:11 BUF",
            "macros.h:8 -",
            "macros.h:8 PONG",
            "macros.h:9 PING",
            "macros.h:16 -",
        ]
    );
    assert_eq!(
        places(["--function", "reset_at"]),
        ["a.c:19 reset", "macros.h:12 -"]
    );

    let html = lcm(&[
        "impact",
        "--db",
        &db,
        "--function",
        "reset_at",
        "--format",
        "html",
    ]);
    let table = html_table::parse(&String::from_utf8(html).unwrap(), "uncompiled").unwrap();
    assert_eq!(table.header[1], "line");
    let lines: Vec<&str> = table.rows.iter().map(|row| row[1].as_str()).collect();
    assert_eq!(lines, ["19 (reset)", "12"]);

    let variables = result(&["variables", "--db", &db]);
    let mut files: Vec<String> = variables["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            format!(
                "{} {}",
                row["symbol"].as_str().unwrap(),
                row["uncompiled_files"]
            )
        })
        .collect();
    files.sort();
    assert_eq!(
        files,
        [
            r#"count ["a.c","macros.h"]"#,
            r#"data ["a.c","macros.h","out.c"]"#,
            r#"other ["a.c","b.c","macros.h"]"#,
        ]
    );
}
