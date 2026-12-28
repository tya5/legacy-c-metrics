//! ADR-065: VOLATILE_ACCESS_COUNT and REGISTER_ACCESS_COUNT of a function in
//! E, per build profile, and the enumeration of the accesses. Expected values
//! are hand-derived in `tests/fixtures/c/accesses/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

fn project(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/accesses")
        .join(name)
}

/// The compilation database entries of one profile: (file, extra arguments).
type Entries<'a> = &'a [(&'a str, &'a [&'a str])];

fn lcm(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap()
}

/// Runs `lcm analyze` over `root` with one compilation database per profile,
/// storing the snapshot in `db`.
fn analyze(tree: &Fixture, root: &Path, profiles: &[(&str, Entries)]) -> Value {
    let mut args = vec![
        "analyze".to_owned(),
        "--cache-dir".to_owned(),
        tree.0.join("cache").to_str().unwrap().to_owned(),
        "--root".to_owned(),
        root.to_str().unwrap().to_owned(),
        "--db".to_owned(),
        tree.0.join("s.sqlite").to_str().unwrap().to_owned(),
    ];
    for (name, entries) in profiles {
        let entries: Vec<Value> = entries
            .iter()
            .map(|(file, flags)| {
                let mut arguments = vec!["clang"];
                arguments.extend_from_slice(flags);
                arguments.extend(["-c", file]);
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
        args.push("--compile-commands".to_owned());
        args.push(format!("{name}={}", database.display()));
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let output = lcm(&args);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

fn functions<'a>(json: &'a Value, path: &str) -> &'a Vec<Value> {
    json["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == path)
        .unwrap_or_else(|| panic!("{path}"))["functions"]
        .as_array()
        .unwrap()
}

/// The value of `metric` of a function in `profile`, as the number or the
/// reason. It has no value without a profile (E only).
fn cell(function: &Value, metric: &str, profile: &str) -> String {
    let found: Vec<_> = function["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["metric_id"] == metric)
        .collect();
    assert!(found.iter().all(|v| v["scope"] == "E"), "{found:?}");
    let found: Vec<_> = found
        .into_iter()
        .filter(|v| v["build_profile_id"] == profile)
        .collect();
    let [value] = found.as_slice() else {
        panic!("{metric} {profile}: {found:?}");
    };
    if value["availability"] == "available" {
        value["value"].to_string()
    } else {
        value["unavailable_reason"].as_str().unwrap().to_owned()
    }
}

/// A function's enumeration as `profile line:column kind flags macro ×count`
/// lines, in the snapshot's order.
fn accesses(function: &Value) -> Vec<String> {
    function["accesses"]
        .as_array()
        .unwrap()
        .iter()
        .map(|access| {
            let mut line = format!(
                "{} {}:{} {}",
                access["build_profile_id"].as_str().unwrap(),
                access["position"][0],
                access["position"][1],
                access["kind"].as_str().unwrap()
            );
            for flag in ["volatile", "register"] {
                if access[flag].as_bool().unwrap() {
                    line.push(' ');
                    line.push_str(flag);
                }
            }
            if let Some(name) = access["macro"].as_str() {
                line.push(' ');
                line.push_str(name);
            }
            line.push_str(&format!(" ×{}", access["count"]));
            line
        })
        .collect()
}

/// (name, VOLATILE_ACCESS_COUNT, REGISTER_ACCESS_COUNT in `profile`, the
/// enumeration).
fn rows(functions: &[Value], profile: &str) -> Vec<(String, String, String, Vec<String>)> {
    functions
        .iter()
        .map(|function| {
            (
                function["name"].as_str().unwrap().to_owned(),
                cell(function, "VOLATILE_ACCESS_COUNT", profile),
                cell(function, "REGISTER_ACCESS_COUNT", profile),
                accesses(function),
            )
        })
        .collect()
}

fn expected(rows: &[(&str, &str, &str, &[&str])]) -> Vec<(String, String, String, Vec<String>)> {
    rows.iter()
        .map(|(name, volatile, register, accesses)| {
            (
                (*name).to_owned(),
                (*volatile).to_owned(),
                (*register).to_owned(),
                accesses.iter().map(|line| (*line).to_owned()).collect(),
            )
        })
        .collect()
}

/// 契約: ADR-065。関数本体の評価される式のアクセス（値の読み出し、`=`の左辺への書き込み、
/// 複合代入・`++`・`--`の読み書き）のうち、対象の型がvolatileのものと、対象が固定アドレス
/// （メンバー参照・添字・`*`・ポインタの`+`・`-`をたどって整数の定数式。ポインタの変数を
/// 通したものは除く）の
/// ものを数え、構成ごとに位置・種類・2つの真偽・最も外側のマクロ名で列挙する（同じものは
/// 数を持つ1件。本体の中の`#include`から来たものはそのディレクティブの位置、`sizeof`の中は
/// 数えない）。Eだけに値を持ち、`lcm report`ではファイルごとに関数の値を足す。
#[test]
fn accesses_per_function_and_profile() {
    let tree = Fixture::new();
    let json = analyze(&tree, &project(""), &[("p", &[("m.c", &[])])]);
    let p = "p";
    assert_eq!(
        rows(functions(&json, "m.c"), p),
        expected(&[
            (
                "cmsis",
                "2",
                "3",
                &[
                    "p 28:3 write volatile register GPIOA ×1",
                    "p 29:3 write register GPIOA ×1",
                    "p 30:10 read volatile register GPIOA ×1",
                ],
            ),
            (
                "fixed",
                "3",
                "3",
                &[
                    "p 34:3 write volatile register ×1",
                    "p 35:3 write volatile register ×1",
                    "p 36:3 read_write volatile register RCC_CR ×1",
                ],
            ),
            (
                "table",
                "1",
                "2",
                &[
                    "p 40:3 write volatile register ×1",
                    "p 41:10 read register ×1",
                ],
            ),
            (
                "through_pointer",
                "2",
                "0",
                &["p 46:3 write volatile ×1", "p 47:3 read_write volatile ×1"],
            ),
            (
                "poll",
                "4",
                "0",
                &[
                    "p 51:3 read_write volatile ×1",
                    "p 52:3 write volatile ×1",
                    "p 52:11 read volatile ×1",
                    "p 54:10 read volatile ×1",
                ],
            ),
            (
                "counters",
                "3",
                "0",
                &[
                    "p 58:3 read_write volatile ×1",
                    "p 59:5 read_write volatile ×1",
                    "p 60:3 read_write volatile ×1",
                ],
            ),
            (
                "macros",
                "5",
                "1",
                &[
                    "p 64:3 write volatile register LED_ON ×1",
                    "p 65:3 read volatile TOGGLE ×1",
                    "p 65:3 write volatile TOGGLE ×1",
                    "p 66:3 read_write volatile TWICE ×2",
                ],
            ),
            (
                "included",
                "2",
                "1",
                &[
                    "p 70:1 write volatile ×1",
                    "p 70:1 write volatile register RCC_CR ×1",
                ],
            ),
            ("in_sizeof", "0", "0", &[]),
            ("none", "0", "0", &[]),
            (
                "arithmetic",
                "4",
                "3",
                &[
                    "p 83:3 write volatile register ×1",
                    "p 84:3 write volatile register ×1",
                    "p 85:3 write volatile register ×1",
                    "p 86:3 write volatile ×1",
                ],
            ),
        ])
    );

    // ADR-065: unique-source additive; a file's row sums its functions.
    let db = tree.0.join("s.sqlite");
    for (metric, sum) in [("VOLATILE_ACCESS_COUNT", 26), ("REGISTER_ACCESS_COUNT", 13)] {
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
        let row = report["result"]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["group"]["path"] == "m.c")
            .unwrap();
        assert_eq!(row["stats"]["sum"], sum, "{metric}");
    }
}

/// 契約: ADR-065（可用性はADR-024）。ヘッダーの関数は、2つの値と列挙が読んだ翻訳単位で
/// 一致すればその値と列挙、列挙だけが違っても`unknown/translation_unit_dependent`で、
/// その構成の列挙を持たない。
#[test]
fn header_functions_agree_on_values_and_enumeration() {
    let tree = Fixture::new();
    let json = analyze(
        &tree,
        &project("headers"),
        &[
            ("p", &[("tu_a.c", &["-DLATE"][..]), ("tu_b.c", &[][..])]),
            ("q", &[("tu_a.c", &["-DLATE"][..])]),
        ],
    );
    let dependent = "translation_unit_dependent";
    let shared = functions(&json, "shared.h");
    assert_eq!(
        rows(shared, "p"),
        expected(&[
            (
                "kick",
                dependent,
                dependent,
                &["q 6:3 write volatile ×1", "q 8:3 write volatile ×1"],
            ),
            (
                "same",
                "1",
                "0",
                &["p 14:48 read volatile ×1", "q 14:48 read volatile ×1"],
            ),
        ])
    );
    let q: Vec<[String; 3]> = shared
        .iter()
        .map(|function| {
            [
                function["name"].as_str().unwrap().to_owned(),
                cell(function, "VOLATILE_ACCESS_COUNT", "q"),
                cell(function, "REGISTER_ACCESS_COUNT", "q"),
            ]
        })
        .collect();
    assert_eq!(
        q,
        [["kick", "2", "0"], ["same", "1", "0"]].map(|row| row.map(str::to_owned))
    );
    assert_eq!(
        rows(functions(&json, "tu_a.c"), "q"),
        expected(&[("a_only", "0", "0", &[])])
    );
    assert_eq!(
        rows(functions(&json, "tu_b.c"), "q"),
        expected(&[(
            "b_only",
            "missing_build_profile",
            "missing_build_profile",
            &[]
        )])
    );
}
