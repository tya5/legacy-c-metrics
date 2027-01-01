//! ADR-026/029/032: the macro values of a header that several units read.
//! Expected values are hand-derived in `tests/fixtures/c/macro_units/README.md`.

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
        .join("tests/fixtures/c/macro_units")
}

/// A compilation database of `(file, extra flags)` entries, in this order.
fn database(tree: &Fixture, name: &str, entries: &[(&str, &[&str])]) -> String {
    let entries: Vec<Value> = entries
        .iter()
        .map(|(file, flags)| {
            let mut arguments = vec!["clang"];
            arguments.extend_from_slice(flags);
            arguments.extend(["-c", file]);
            json!({
                "directory": project().to_str().unwrap(),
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

/// `p`: the two units that read `mh.h`; `x`: the two that fail, in `failed`'s order.
fn analyze(tree: &Fixture, failed: [&str; 2], jobs: &str) -> Output {
    let p = database(
        tree,
        "p",
        &[("u1.c", &["-DEXTRA=1"]), ("u2.c", &["-DEXTRA=(1+2)"])],
    );
    let x = database(tree, "x", &[(failed[0], &[]), (failed[1], &[])]);
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(["analyze", "--no-cache", "--jobs", jobs, "--root"])
        .arg(project())
        .args(["--compile-commands", &format!("p={p}")])
        .args(["--compile-commands", &format!("x={x}")])
        .output()
        .unwrap()
}

/// One value in short: the count, `numerator/denominator`, or the reason.
fn cell(entity: &Value, metric: &str, profile: &str) -> String {
    let found: Vec<_> = entity["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["metric_id"] == metric && v["build_profile_id"] == profile)
        .collect();
    assert_eq!(found.len(), 1, "{metric} {profile}");
    let value = found[0];
    if value["availability"] != "available" {
        return value["unavailable_reason"].as_str().unwrap().to_owned();
    }
    if value["denominator"].is_null() {
        value["value"].to_string()
    } else {
        format!("{}/{}", value["numerator"], value["denominator"])
    }
}

/// `mh.h`'s definitions' values: (definition, profile, `M_REFERENCE_COUNT`,
/// `M_EXPANSION_TOKENS`, `M_SOURCE_EXPANSION_RATIO`, `M_EXPANSION_DEPTH`), and the file's
/// `M_UNUSED_COUNT` per profile.
fn header(json: &Value) -> (Vec<String>, Vec<String>) {
    let file = json["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == "mh.h")
        .unwrap();
    let mut rows = Vec::new();
    for definition in file["macros"].as_array().unwrap() {
        let name = definition["name"].as_str().unwrap();
        if !["TWICE", "ONCE", "NEVER"].contains(&name) {
            continue;
        }
        for profile in ["p", "x"] {
            rows.push(format!(
                "{name} {profile} | {} | {} | {} | {}",
                cell(definition, "M_REFERENCE_COUNT", profile),
                cell(definition, "M_EXPANSION_TOKENS", profile),
                cell(definition, "M_SOURCE_EXPANSION_RATIO", profile),
                cell(definition, "M_EXPANSION_DEPTH", profile),
            ));
        }
    }
    let unused = ["p", "x"]
        .iter()
        .map(|profile| format!("{profile} {}", cell(file, "M_UNUSED_COUNT", profile)))
        .collect();
    (rows, unused)
}

/// 契約: ADR-026/029。ヘッダーの定義の参照は、それを読む翻訳単位をまたいだ和集合（同じ
/// 位置は1つ）で、ソース呼び出しは位置ごとに1つ数える（同じ位置を何単位が読んでも1つ）。
/// 後の単位が同じ位置で違う展開を見れば、先の単位が見たものと違うので
/// `translation_unit_dependent`。
#[test]
fn a_header_macro_is_the_union_over_the_units_that_read_it() {
    let tree = Fixture::new();
    let out = analyze(&tree, ["bad1.c", "bad2.c"], "4");
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    let (rows, unused) = header(&json);
    let tud = "translation_unit_dependent";
    // Neither failed unit is the header's own (ADR-115).
    let failed = "incomplete_translation_unit";
    assert_eq!(
        rows,
        [
            format!("TWICE p | 3 | {tud} | {tud} | {tud}"),
            format!("TWICE x | {failed} | {failed} | {failed} | {failed}"),
            "ONCE p | 3 | 21 | 21/12 | 1".to_owned(),
            format!("ONCE x | {failed} | {failed} | {failed} | {failed}"),
            "NEVER p | 0 | 0 | not_applicable | 0".to_owned(),
            format!("NEVER x | {failed} | {failed} | {failed} | {failed}"),
        ]
    );
    assert_eq!(unused, ["p 1", &format!("x {failed}")]);
}

/// 契約: ADR-035。ヘッダーの`INCLUDE_COUNT`は読んだ単位の値なので、読んだ単位が失敗して
/// いれば入力順で最初の失敗の理由を持ち、単位の並びを入れ替えれば理由も入れ替わる。マクロの
/// 値は、どちらもヘッダー自身の単位ではないので、並びによらない（ADR-115）。
#[test]
fn the_first_failed_unit_in_input_order_gives_the_reason() {
    for (failed, reason) in [
        (["bad1.c", "bad2.c"], "missing_header"),
        (["bad2.c", "bad1.c"], "frontend_error"),
    ] {
        let tree = Fixture::new();
        let out = analyze(&tree, failed, "4");
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let json: Value = serde_json::from_slice(&out.stdout).unwrap();
        let file = json["result"]["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|file| file["path"] == "mh.h")
            .unwrap();
        assert_eq!(cell(file, "INCLUDE_COUNT", "x"), reason);
        let other = "incomplete_translation_unit";
        assert_eq!(
            header(&json).0[1],
            format!("TWICE x | {other} | {other} | {other} | {other}")
        );
    }
}

/// 契約: 台帳の値は`--jobs`にもジョブの完了順にもよらない（NFR-004）。
#[test]
fn macro_values_do_not_depend_on_jobs() {
    let tree = Fixture::new();
    let one = analyze(&tree, ["bad1.c", "bad2.c"], "1");
    let many = analyze(&tree, ["bad1.c", "bad2.c"], "6");
    assert_eq!(one.status.code(), Some(0), "{one:?}");
    assert_eq!(many.status.code(), Some(0), "{many:?}");
    assert_eq!(one.stdout, many.stdout);
}
