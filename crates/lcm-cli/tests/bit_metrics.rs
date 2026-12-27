//! ADR-064: BITWISE_EXPRESSION_COUNT, BIT_FIELD_COUNT and FIXED_WIDTH_TYPE_RATIO
//! in E, per build profile. Expected values are hand-derived in
//! `tests/fixtures/c/bits/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

fn project(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/bits")
        .join(name)
}

/// The compilation database entries of one profile: (file, extra arguments).
type Entries<'a> = &'a [(&'a str, &'a [&'a str])];

/// Runs `lcm analyze` over `root` with one compilation database per profile.
fn analyze(root: &Path, profiles: &[(&str, Entries)]) -> Value {
    let cache = Fixture::new();
    let tree = Fixture::new();
    let mut command = Command::new(env!("CARGO_BIN_EXE_lcm"));
    command
        .args(["analyze", "--cache-dir", cache.0.to_str().unwrap()])
        .args(["--root", root.to_str().unwrap()]);
    let mut files = Vec::new();
    for (name, entries) in profiles {
        let entries: Vec<Value> = entries
            .iter()
            .map(|(file, flags)| {
                let mut arguments = vec!["clang"];
                arguments.extend_from_slice(flags);
                arguments.extend(["-c", file]);
                files.push(root.join(file));
                json!({
                    "directory": root.to_str().unwrap(),
                    "file": file,
                    "arguments": arguments,
                })
            })
            .collect();
        let database = tree.write(
            &format!("{name}/compile_commands.json"),
            serde_json::to_string(&entries).unwrap().as_bytes(),
        );
        command.args([
            "--compile-commands",
            &format!("{name}={}", database.display()),
        ]);
    }
    files.sort();
    files.dedup();
    let output = command.args(files).output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

fn file<'a>(json: &'a Value, path: &str) -> &'a Value {
    json["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == path)
        .unwrap_or_else(|| panic!("{path}"))
}

/// The value of `metric` of an entity in `profile`, as the number (a ratio as
/// `numerator/denominator`) or the reason. It has no value without a profile
/// (E only).
fn cell(entity: &Value, metric: &str, profile: &str) -> String {
    let found: Vec<_> = entity["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["metric_id"] == metric)
        .collect();
    assert!(
        found.iter().all(|v| v["scope"] == "E"),
        "{metric}: no S value: {found:?}"
    );
    let found: Vec<_> = found
        .into_iter()
        .filter(|v| v["build_profile_id"] == profile)
        .collect();
    let [value] = found.as_slice() else {
        panic!("{metric} {profile}: {found:?}");
    };
    if value["availability"] != "available" {
        value["unavailable_reason"].as_str().unwrap().to_owned()
    } else if value["numerator"].is_null() {
        value["value"].to_string()
    } else {
        format!("{}/{}", value["numerator"], value["denominator"])
    }
}

fn rows(entities: &Value, metric: &str, profiles: &[&str]) -> Vec<Vec<String>> {
    entities
        .as_array()
        .unwrap()
        .iter()
        .map(|entity| {
            let mut row = vec![
                entity["name"]
                    .as_str()
                    .map_or_else(|| "<anonymous>".to_owned(), str::to_owned),
            ];
            row.extend(profiles.iter().map(|profile| cell(entity, metric, profile)));
            row
        })
        .collect()
}

fn expected(rows: &[&[&str]]) -> Vec<Vec<String>> {
    rows.iter()
        .map(|row| row.iter().map(|cell| (*cell).to_owned()).collect())
        .collect()
}

/// 契約: ADR-064。関数の`BITWISE_EXPRESSION_COUNT`は、評価される式の二項`&``|``^``<<``>>`、
/// 複合代入、単項`~`の数（マクロ由来を含み、`&&``||``!`・アドレス取得・`sizeof`の中を除く）で、
/// 構成ごとのEだけに値を持つ。
#[test]
fn bitwise_expressions_per_function_and_profile() {
    let json = analyze(
        &project(""),
        &[("p", &[("ops.c", &[])]), ("q", &[("ops.c", &["-DQ"])])],
    );
    assert_eq!(
        rows(
            &file(&json, "ops.c")["functions"],
            "BITWISE_EXPRESSION_COUNT",
            &["p", "q"]
        ),
        expected(&[
            &["ops", "10", "10"],
            &["logical", "0", "0"],
            &["address", "0", "0"],
            &["mixed", "2", "2"],
            &["in_sizeof", "0", "0"],
            &["in_macro", "3", "3"],
            &["assign", "5", "5"],
            &["shifts", "2", "2"],
            &["tilde", "1", "1"],
            &["arm", "2", "1"],
        ])
    );
}

/// 契約: ADR-064。recordの`BIT_FIELD_COUNT`は、その構成でClangが読んだ定義のビットフィールドの
/// `FieldDecl`の数（名前のないものを含み、匿名の入れ子の中のものは入れ子のrecordに属する）。
#[test]
fn bit_fields_per_record_and_profile() {
    let json = analyze(
        &project(""),
        &[
            ("p", &[("records.c", &[])]),
            ("q", &[("records.c", &["-DQ"])]),
        ],
    );
    assert_eq!(
        rows(
            &file(&json, "records.c")["records"],
            "BIT_FIELD_COUNT",
            &["p", "q"]
        ),
        expected(&[
            &["flags", "5", "5"],
            &["none", "0", "0"],
            &["packet", "0", "0"],
            &["<anonymous>", "2", "2"],
            &["outer", "1", "1"],
            &["inner", "2", "2"],
            &["holder", "0", "0"],
            &["<anonymous>", "2", "2"],
            &["conf", "not_applicable", "2"],
            &["conf", "1", "not_applicable"],
            &["from_macro", "2", "2"],
        ])
    );
}

/// 契約: ADR-064。ファイルの`FIXED_WIDTH_TYPE_RATIO`は、書かれた整数型の宣言のうち、typedefの
/// 連鎖に`int8_t`〜`uint64_t`の名前があるものの割合で、整数型の宣言がなければ`not_applicable`。
#[test]
fn fixed_width_ratio_per_file_and_profile() {
    let json = analyze(
        &project(""),
        &[
            ("p", &[("types.c", &[]), ("empty.c", &[])]),
            ("q", &[("types.c", &["-DQ"]), ("empty.c", &[])]),
        ],
    );
    let ratio = |path: &str| -> Vec<String> {
        ["p", "q"]
            .iter()
            .map(|profile| cell(file(&json, path), "FIXED_WIDTH_TYPE_RATIO", profile))
            .collect()
    };
    assert_eq!(ratio("types.c"), ["12/20", "11/23"]);
    assert_eq!(ratio("empty.c"), ["not_applicable", "not_applicable"]);
}

/// 契約: ADR-064（可用性はADR-024）。ヘッダーの値は、読んだ翻訳単位が同じ値を出せばその値、
/// 違えば`unknown/translation_unit_dependent`。
#[test]
fn header_values_agree_across_translation_units() {
    let json = analyze(
        &project("headers"),
        &[(
            "p",
            &[
                ("tu_a.c", &["-DKIND=uint32_t", "-DWIDE"][..]),
                ("tu_b.c", &["-DKIND=unsigned"][..]),
            ],
        )],
    );
    let dependent = "translation_unit_dependent";
    let shared = file(&json, "shared.h");
    assert_eq!(cell(shared, "FIXED_WIDTH_TYPE_RATIO", "p"), dependent);
    assert_eq!(
        rows(&shared["records"], "BIT_FIELD_COUNT", &["p"]),
        expected(&[&["hdr", dependent]])
    );
    assert_eq!(
        rows(&shared["functions"], "BITWISE_EXPRESSION_COUNT", &["p"]),
        expected(&[&["clamp", dependent]])
    );
    let plain = file(&json, "plain.h");
    assert_eq!(cell(plain, "FIXED_WIDTH_TYPE_RATIO", "p"), "1/5");
    assert_eq!(
        rows(&plain["records"], "BIT_FIELD_COUNT", &["p"]),
        expected(&[&["pair", "2"]])
    );
    assert_eq!(
        rows(&plain["functions"], "BITWISE_EXPRESSION_COUNT", &["p"]),
        expected(&[&["swap", "3"]])
    );
}
