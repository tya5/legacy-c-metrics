//! ADR-061: EXIT_POINT_COUNT of a function in E, per build profile. Expected
//! values are hand-derived in `tests/fixtures/c/exit_points/README.md`.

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
        .join("tests/fixtures/c/exit_points")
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

/// The value of `EXIT_POINT_COUNT` of an entity in `profile`, as the number
/// or the reason. It has no value without a profile (E only).
fn cell(function: &Value, profile: &str) -> String {
    let found: Vec<_> = function["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["metric_id"] == "EXIT_POINT_COUNT")
        .collect();
    assert!(
        found.iter().all(|v| v["scope"] == "E"),
        "no S value: {found:?}"
    );
    let found: Vec<_> = found
        .into_iter()
        .filter(|v| v["build_profile_id"] == profile)
        .collect();
    let [value] = found.as_slice() else {
        panic!("{profile}: {found:?}");
    };
    if value["availability"] == "available" {
        value["value"].to_string()
    } else {
        value["unavailable_reason"].as_str().unwrap().to_owned()
    }
}

/// 契約: ADR-061。関数の`EXIT_POINT_COUNT`は、構成ごとの展開後ASTの`return`の数（マクロ由来と
/// 到達できないものを含む）、呼び先が戻らない呼び出しの数（宣言・関数型の`noreturn`、関数ポインタ
/// 経由を含み、`sizeof`・選ばれない`_Generic`の中を除く）、本体の終わりへ到達できる
/// 経路があれば1の和で、`break`・`continue`・`goto`は数えず、Eだけに値を持つ。
#[test]
fn exit_points_per_function_and_profile() {
    let root = project("");
    let json = analyze(
        &root,
        &[("p", &[("k.c", &[])]), ("q", &[("k.c", &["-DQ"])])],
    );
    let functions: Vec<[String; 3]> = file(&json, "k.c")["functions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|function| {
            [
                function["name"].as_str().unwrap().to_owned(),
                cell(function, "p"),
                cell(function, "q"),
            ]
        })
        .collect();
    let expected = [
        ("fatal", "1", "1"),
        ("die", "1", "1"),
        ("multi", "3", "3"),
        ("falls", "1", "1"),
        ("early", "2", "2"),
        ("halts", "1", "1"),
        ("aborts", "2", "2"),
        ("jumps", "1", "1"),
        ("own", "2", "2"),
        ("through_pointer", "1", "1"),
        ("forever", "0", "0"),
        ("leaves_loop", "1", "1"),
        ("all_arms", "3", "3"),
        ("missing_default", "3", "3"),
        ("in_macro", "4", "4"),
        ("in_sizeof", "1", "1"),
        ("in_generic", "1", "1"),
        ("dead_calls", "2", "2"),
        ("dead_flow", "1", "1"),
        ("moves", "1", "1"),
        ("server", "1", "1"),
        ("empty", "1", "1"),
        ("shape", "2", "3"),
        ("tail", "1", "2"),
    ]
    .map(|row| [row.0, row.1, row.2].map(str::to_owned));
    assert_eq!(functions, expected);
}

/// 契約: ADR-061（可用性はADR-024）。ヘッダーの関数は、読んだ翻訳単位が同じ値を出せばその値、
/// 違えば`unknown/translation_unit_dependent`。
#[test]
fn header_functions_agree_across_translation_units() {
    let root = project("headers");
    let json = analyze(
        &root,
        &[("p", &[("tu_a.c", &["-DLIMIT=1"][..]), ("tu_b.c", &[][..])])],
    );
    let values = |path: &str| -> Vec<(String, String)> {
        file(&json, path)["functions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|function| {
                (
                    function["name"].as_str().unwrap().to_owned(),
                    cell(function, "p"),
                )
            })
            .collect()
    };
    let pairs = |rows: &[(&str, &str)]| -> Vec<(String, String)> {
        rows.iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    };
    assert_eq!(
        values("shared.h"),
        pairs(&[("clamp", "translation_unit_dependent"), ("same", "1")])
    );
    assert_eq!(values("tu_a.c"), pairs(&[("a_only", "1")]));
    assert_eq!(values("tu_b.c"), pairs(&[("b_only", "1")]));
}
