//! ADR-109: where a variable is used (`positions`, `lcm impact`'s `uses`).
//! Expected values are hand-derived in
//! `tests/fixtures/c/variable_lines/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;
#[path = "support/csv_table.rs"]
mod csv_table;
#[path = "support/html_table.rs"]
mod html_table;

use std::path::{Path, PathBuf};
use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/variable_lines/src")
}

fn lcm(args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}

/// Analyze the fixture into the database it gives; the snapshot as printed.
fn analyze(tree: &Fixture) -> (String, Value) {
    let config = tree.write("lcm.toml", b"[analysis]\nexclude = [\"excluded.inc\"]\n");
    let entries: Vec<Value> = ["uses.c", "other.c"]
        .iter()
        .map(|file| json!({"directory": root(), "file": file, "arguments": ["clang", "-c", file]}))
        .collect();
    let commands = tree.write(
        "compile_commands.json",
        serde_json::to_string(&entries).unwrap().as_bytes(),
    );
    let db = tree.0.join("v.sqlite").to_str().unwrap().to_owned();
    let out = lcm(&[
        "analyze",
        "--no-cache",
        "--config",
        config.to_str().unwrap(),
        "--root",
        root().to_str().unwrap(),
        "--db",
        &db,
        "--compile-commands",
        &format!("p={}", commands.display()),
    ]);
    (db, serde_json::from_str(&out).unwrap())
}

fn impact(db: &str, changed: &[&str]) -> Vec<Value> {
    let out = lcm(&[&["impact", "--db", db], changed].concat());
    let json: Value = serde_json::from_str(&out).unwrap();
    json["result"]["rows"].as_array().unwrap().clone()
}

/// `SYMBOL PATH:LINE USAGE MACRO` of every use, in the order of the row; the
/// rows by symbol.
fn uses(rows: &[Value]) -> Vec<String> {
    let mut rows: Vec<&Value> = rows.iter().collect();
    rows.sort_by_key(|row| row["symbol"].as_str());
    rows.into_iter()
        .flat_map(|row| {
            let symbol = row["symbol"].as_str().unwrap_or("-");
            row["uses"].as_array().unwrap().iter().map(move |one| {
                format!(
                    "{symbol} {}:{} {} {}",
                    one["path"].as_str().unwrap(),
                    one["line"],
                    one["usage"].as_str().unwrap(),
                    one["macro"].as_str().unwrap_or("-")
                )
            })
        })
        .collect()
}

/// 契約: ADR-109の位置。名前が書かれた行（マクロの引数の中を含む）では`macro`はnull、置換
/// リストか`##`から来れば、展開をさかのぼって最初に着く、ファイルに書かれたマクロの名前の行と
/// その名前。解析の対象でないファイルでは、最初に着く解析したファイルの`#include`の行。
#[test]
fn where_a_variable_is_used() {
    let tree = Fixture::new();
    let (db, _) = analyze(&tree);
    assert_eq!(
        uses(&impact(&db, &["--variable", "count"])),
        [
            "- uses.c:5 address -",
            "argument uses.c:25 read -",
            "direct uses.c:19 write -",
            "direct uses.c:20 read -",
            "direct uses.c:20 write -",
            "direct uses.c:21 read -",
            "in_argument uses.c:38 read GET",
            "included deep.inc:1 read -",
            "included part.inc:1 read GET",
            "included part.inc:2 read -",
            "included part.inc:3 read -",
            "included uses.c:59 read -",
            "included uses.c:60 read -",
            "local_static uses.c:65 address -",
            "nested uses.c:33 read OUTER",
            "pasted uses.c:47 read JOIN",
            "replaced uses.c:29 read GET",
            "several_lines uses.c:51 read ADD",
            "several_lines uses.c:53 read -",
        ]
    );
    assert_eq!(
        uses(&impact(&db, &["--variable", "table"])),
        ["by_name uses.c:43 read AT"]
    );
}

/// 契約: ヘッダーの関数の位置は、読んだ翻訳単位の和で、参照は1件のまま。`--function`の行は、
/// 影響を受ける関数の側の位置だけを持ち、`caller`の行ではnull。
#[test]
fn the_places_of_a_header_function_and_of_the_affected_side() {
    let tree = Fixture::new();
    let (db, snapshot) = analyze(&tree);
    let header = snapshot["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == "shared.h")
        .unwrap();
    let references = header["variable_references"].as_array().unwrap();
    assert_eq!(references.len(), 1);
    assert_eq!(
        references[0]["positions"],
        json!([
            {"path": "shared.h", "line": 6, "macro": null},
            {"path": "shared.h", "line": 8, "macro": "MODE"},
        ])
    );

    let rows = impact(&db, &["--function", "set_mode"]);
    let (callers, variables): (Vec<Value>, Vec<Value>) = rows
        .into_iter()
        .partition(|row| row["relation"] == "caller");
    assert_eq!(callers.len(), 1);
    assert_eq!(callers[0]["symbol"], "other");
    assert_eq!(callers[0]["uses"], Value::Null);
    assert_eq!(
        uses(&variables),
        [
            "read_mode shared.h:6 read -",
            "read_mode shared.h:8 read MODE",
            "swap_mode other.c:11 read -",
            "swap_mode other.c:12 write -",
        ]
    );
}

/// 契約: `uses`は、CSVではほかの配列と同じJSONテキスト、HTMLでは1件1行。
#[test]
fn uses_in_the_tables() {
    let tree = Fixture::new();
    let (db, _) = analyze(&tree);
    let args = ["impact", "--db", &db, "--function", "set_mode", "--format"];
    let csv = csv_table::parse(lcm(&[&args[..], &["csv"]].concat()).as_bytes());
    let html = html_table::parse(&lcm(&[&args[..], &["html"]].concat()), "rows").unwrap();
    assert_eq!(csv.header, html.header);
    let at = html.header.iter().position(|name| name == "uses").unwrap();
    let html: Vec<&str> = html.rows.iter().map(|row| row[at].as_str()).collect();
    // The caller, `swap_mode` (other.c), `read_mode` (shared.h).
    assert_eq!(
        csv.column("uses"),
        [
            "",
            "[{\"line\":11,\"macro\":null,\"path\":\"other.c\",\"usage\":\"read\"},\
             {\"line\":12,\"macro\":null,\"path\":\"other.c\",\"usage\":\"write\"}]",
            "[{\"line\":6,\"macro\":null,\"path\":\"shared.h\",\"usage\":\"read\"},\
             {\"line\":8,\"macro\":\"MODE\",\"path\":\"shared.h\",\"usage\":\"read\"}]",
        ]
    );
    assert_eq!(
        html,
        [
            "",
            "other.c:11: read\nother.c:12: write",
            "shared.h:6: read\nshared.h:8: read (MODE)",
        ]
    );
}
