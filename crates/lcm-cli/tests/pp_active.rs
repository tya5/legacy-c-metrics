//! ADR-027: the preprocessor metrics of a build profile. Expected values are
//! hand-derived in `tests/fixtures/c/pp_active/README.md` and
//! `tests/fixtures/c/pp_undefined/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

/// A fixture project, by a plain absolute path: on Windows a canonical
/// (`\\?\`) directory would not resolve the units' `/`-separated includes.
fn project(fixture: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c")
        .join(fixture)
}

fn database(tree: &Fixture, fixture: &str, name: &str, entries: &[(&str, &[&str])]) -> String {
    let entries: Vec<Value> = entries
        .iter()
        .map(|(file, argv)| {
            json!({"directory": project(fixture).to_str().unwrap(), "file": file, "arguments": argv})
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

/// A value in short: the count or `availability/reason`, with its scope.
fn cell(entity: &Value, metric: &str, profile: &str) -> String {
    let found: Vec<_> = entity["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["metric_id"] == metric && v["build_profile_id"] == profile)
        .collect();
    assert_eq!(found.len(), 1, "{metric} {profile}");
    let value = found[0];
    let shown = if value["availability"] == "available" {
        value["value"].to_string()
    } else {
        format!(
            "{}/{}",
            value["availability"].as_str().unwrap(),
            value["unavailable_reason"].as_str().unwrap()
        )
    };
    format!("{} {shown}", value["scope"].as_str().unwrap())
}

const NA: &str = "E not_applicable/not_applicable";

/// 契約: ADR-027。`PP_ACTIVE_BRANCH_COUNT`（scope E）は構成の中でどれかの翻訳単位が
/// 選んだアームの異なる数（和集合）。選ばれなかった外側のアームの中のアームは数えず、
/// `#elif`の鎖はアームごと、include guardは数える。関数の値は関数の範囲で始まるアーム
/// だけで、全翻訳単位で除外された関数は not_applicable。`PP_UNDEFINED_MACRO_COUNT`
/// （scope M）は`#if`/`#elif`の式に書かれ、Clangが0として評価した名前の異なる数で、
/// `defined`の被演算子、`__has_*`、マクロ呼び出しの引数、短絡評価で評価されなかった
/// 被演算子、評価されなかった式は除く。
/// どの翻訳単位も読まない構成は missing_build_profile。
#[test]
fn active_arms_and_undefined_names_per_profile() {
    let cache_tree = capture_fixture::Fixture::new();
    let tree = Fixture::new();
    let p = database(
        &tree,
        "pp_active",
        "p",
        &[
            ("a.c", &["clang", "-Iinclude", "-c", "a.c"]),
            ("b.c", &["clang", "-Iinclude", "-c", "b.c"]),
        ],
    );
    let q = database(
        &tree,
        "pp_active",
        "q",
        &[(
            "a.c",
            &["clang", "-DTRACE", "-DLEVEL=3", "-Iinclude", "-c", "a.c"],
        )],
    );
    let out = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args([
            "analyze",
            "--cache-dir",
            cache_tree.0.to_str().unwrap(),
            "--root",
            project("pp_active").to_str().unwrap(),
        ])
        .args(["--compile-commands", &format!("p={p}")])
        .args(["--compile-commands", &format!("q={q}")])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    let mut actual = Vec::new();
    for file in json["result"]["files"].as_array().unwrap() {
        let path = file["path"].as_str().unwrap();
        for profile in ["p", "q"] {
            actual.push((
                path.to_owned(),
                profile,
                cell(file, "PP_ACTIVE_BRANCH_COUNT", profile),
                cell(file, "PP_UNDEFINED_MACRO_COUNT", profile),
            ));
        }
        for function in file["functions"].as_array().unwrap() {
            let name = function["name"].as_str().unwrap();
            for profile in ["p", "q"] {
                actual.push((
                    format!("{path} {name}"),
                    profile,
                    cell(function, "PP_ACTIVE_BRANCH_COUNT", profile),
                    String::new(),
                ));
            }
        }
    }
    const MISSING_E: &str = "E not_available/missing_build_profile";
    const MISSING_M: &str = "M not_available/missing_build_profile";
    let expected = [
        ("a.c", "p", "E 2", "M 2"),
        ("a.c", "q", "E 4", "M 1"),
        ("a.c leveled", "p", NA, ""),
        ("a.c leveled", "q", "E 0", ""),
        ("a.c f", "p", "E 1", ""),
        ("a.c f", "q", "E 2", ""),
        ("b.c", "p", "E 0", "M 0"),
        ("b.c", "q", MISSING_E, MISSING_M),
        ("b.c g", "p", "E 0", ""),
        ("b.c g", "q", MISSING_E, ""),
        ("include/guard.h", "p", "E 5", "M 0"),
        ("include/guard.h", "q", "E 3", "M 0"),
        ("include/guard.h other", "p", NA, ""),
        ("include/guard.h other", "q", NA, ""),
        ("include/guard.h pick", "p", "E 2", ""),
        ("include/guard.h pick", "q", "E 1", ""),
    ]
    .map(|(entity, profile, active, undefined)| {
        (
            entity.to_owned(),
            profile,
            active.to_owned(),
            undefined.to_owned(),
        )
    });
    assert_eq!(actual, expected);
}

/// 契約: ADR-027 の補足（2026-12-26）。`PP_UNDEFINED_MACRO_COUNT`は Clang が実際に
/// 評価した名前だけを数える（`defined(X) && X`の X、真の左辺の後の`||`の右辺は数えず、
/// 単独の`#if X`は数える。展開とマクロ呼び出しの引数の中の名前も数えない）。ソースの
/// `#pragma ... diagnostic`で警告を無視しても、エラーにしても数え、E は利用可能のまま。
/// 取得のために解析の診断の扱いは変わらない: `-Werror`、`-Wundef`、`-Werror=undef`、
/// `-Wundef-prefix`のどの構成でも E は利用可能で値は同じ、診断は一つも出ない。
#[test]
fn undefined_names_are_the_ones_clang_evaluated_whatever_the_warning_options() {
    let cache_tree = capture_fixture::Fixture::new();
    let tree = Fixture::new();
    let profiles: [(&str, &[&str]); 5] = [
        ("plain", &["clang", "-c", "u.c"]),
        ("werror", &["clang", "-Werror", "-c", "u.c"]),
        ("wundef", &["clang", "-Wundef", "-c", "u.c"]),
        ("wundef_error", &["clang", "-Werror=undef", "-c", "u.c"]),
        (
            "prefix",
            &["clang", "-Wundef-prefix=ALO", "-Werror", "-c", "u.c"],
        ),
    ];
    let mut command = Command::new(env!("CARGO_BIN_EXE_lcm"));
    command.args([
        "analyze",
        "--cache-dir",
        cache_tree.0.to_str().unwrap(),
        "--root",
        project("pp_undefined").to_str().unwrap(),
    ]);
    for (name, argv) in profiles {
        let path = database(&tree, "pp_undefined", name, &[("u.c", argv)]);
        command.args(["--compile-commands", &format!("{name}={path}")]);
    }
    let out = command.output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    let files = json["result"]["files"].as_array().unwrap();
    assert_eq!(files.len(), 1);
    for (name, _) in profiles {
        assert_eq!(
            (
                cell(&files[0], "PP_ACTIVE_BRANCH_COUNT", name),
                cell(&files[0], "PP_UNDEFINED_MACRO_COUNT", name),
            ),
            ("E 1".to_owned(), "M 3".to_owned()),
            "{name}"
        );
    }
    assert_eq!(json["diagnostics"], json!([]));
}
