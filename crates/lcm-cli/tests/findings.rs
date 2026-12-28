//! ADR-069: the findings of the rules (`lcm:banned-api` and the Clang warnings
//! of the set), their exclusions, and whether a file was checked. Expected
//! values are hand-derived in `tests/fixtures/c/findings/README.md`.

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
        .join("tests/fixtures/c/findings")
}

/// A compilation database of `files`, each with the extra arguments before `-c`.
fn database(tree: &Fixture, name: &str, files: &[(&str, &[&str])]) -> String {
    let entries: Vec<Value> = files
        .iter()
        .map(|(file, extra)| {
            let mut arguments = vec!["clang"];
            arguments.extend(*extra);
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

fn lcm(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap()
}

/// Analyze the fixture: `p` is every `.c` file as written, `e` is `a.c` with
/// `-Werror` and `n` is `a.c` with `-w`.
fn analyze(config: &str) -> Value {
    let tree = Fixture::new();
    let cache = Fixture::new();
    let p = database(&tree, "p", &[("a.c", &[]), ("b.c", &[]), ("bad.c", &[])]);
    let e = database(&tree, "e", &[("a.c", &["-Werror"])]);
    let n = database(&tree, "n", &[("a.c", &["-w"])]);
    let config = tree.write("lcm.toml", config.as_bytes());
    let out = lcm(&[
        "analyze",
        "--cache-dir",
        cache.0.to_str().unwrap(),
        "--root",
        project().to_str().unwrap(),
        "--db",
        tree.0.join("a.sqlite").to_str().unwrap(),
        "--config",
        config.to_str().unwrap(),
        "--compile-commands",
        &format!("p={p}"),
        "--compile-commands",
        &format!("e={e}"),
        "--compile-commands",
        &format!("n={n}"),
    ]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn file<'a>(json: &'a Value, path: &str) -> &'a Value {
    json["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == path)
        .unwrap()
}

/// `profile line:column standard:rule_id macro function`, in the stored order.
fn rows(json: &Value, path: &str) -> Vec<String> {
    let file = file(json, path);
    file["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|finding| {
            let function = finding["function_id"].as_str().map(|id| {
                let found = file["functions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|function| function["id"] == id)
                    .unwrap();
                found["name"].as_str().unwrap().to_owned()
            });
            assert_eq!(finding["path"], path);
            assert_eq!(finding["severity"], "warning");
            format!(
                "{} {}:{} {}:{} {} {}",
                finding["build_profile_id"].as_str().unwrap(),
                finding["position"][0],
                finding["position"][1],
                finding["rule"]["standard"].as_str().unwrap(),
                finding["rule"]["rule_id"].as_str().unwrap(),
                finding["macro"].as_str().unwrap_or("-"),
                function.as_deref().unwrap_or("-"),
            )
        })
        .collect()
}

/// `profile availability/reason` of the file's `findings_availability`.
fn checked(json: &Value, path: &str) -> Vec<String> {
    file(json, path)["findings_availability"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            format!(
                "{} {}/{}",
                entry["build_profile_id"].as_str().unwrap(),
                entry["availability"].as_str().unwrap(),
                entry["unavailable_reason"].as_str().unwrap_or("-"),
            )
        })
        .collect()
}

const BANNED: &str = "[rules]\nbanned_apis = [\"gets\", \"strcpy\", \"sprintf\"]\n";

/// The rows of `a.c` in one profile.
fn a_rows(profile: &str) -> Vec<String> {
    [
        "11:3 lcm:banned-api - banned",
        "12:3 lcm:banned-api - banned",
        "13:3 lcm:banned-api READ banned",
        "14:3 lcm:banned-api - banned",
        "26:7 clang:-Wsometimes-uninitialized - uninit",
        "27:10 clang:-Wuninitialized - uninit",
        "31:15 clang:-Wformat - formats",
        "32:9 clang:-Wformat-security - formats",
        "33:18 clang:-Wformat-extra-args - formats",
        "34:14 clang:-Wformat-insufficient-args - formats",
        "35:3 clang:-Wformat SHOW formats",
        "41:3 clang:-Warray-bounds - bounds",
        "46:8 clang:-Wnonnull - nulls",
        "52:9 clang:-Wformat-security - pragmas",
        "53:15 clang:-Wformat - pragmas",
    ]
    .iter()
    .map(|row| format!("{profile} {row}"))
    .collect()
}

/// 契約: ADR-069。`banned_apis`の名前の直接の呼び出し1つごとに1件（マクロは展開の位置と最も
/// 外側のマクロ名、関数ポインタを通す呼び出しと関数の値としての参照は含めない）、Clangの
/// 11個の警告は出た1件ずつ。コマンドの`-Werror`・`-w`にかかわらず同じ。解析の状態と
/// `diagnostics`は変えない。ソースの`#pragma diagnostic`でerrorにしてもignoredにしても、
/// 検出は同じで解析は止まらない。ヘッダーの検出は読んだ翻訳単位が複数でも1件。
#[test]
fn findings_record_the_calls_and_warnings_of_the_rules() {
    let json = analyze(BANNED);
    let mut expected = Vec::new();
    for profile in ["e", "n", "p"] {
        expected.extend(a_rows(profile));
    }
    assert_eq!(rows(&json, "a.c"), expected);
    // `h.h` is read by `a.c` and `b.c` in `p`: one finding there, not two.
    assert_eq!(
        rows(&json, "h.h"),
        [
            "e 4:3 lcm:banned-api - in_header",
            "n 4:3 lcm:banned-api - in_header",
            "p 4:3 lcm:banned-api - in_header"
        ]
    );
    assert_eq!(rows(&json, "b.c"), Vec::<String>::new());
    assert_eq!(rows(&json, "bad.c"), Vec::<String>::new());
    // The rules' identity: the edition of `lcm` is 1, of `clang` its version.
    let clang = json["result"]["tool"]["clang_version"].as_str().unwrap();
    for finding in file(&json, "a.c")["findings"].as_array().unwrap() {
        let rule = &finding["rule"];
        let edition = if rule["standard"] == "lcm" {
            "1"
        } else {
            clang
        };
        assert_eq!(rule["edition"], edition, "{finding}");
        assert_eq!(finding["suppression"], Value::Null, "{finding}");
    }
    // Warnings of the rules are no diagnostics and change no status: only the
    // syntax error of `bad.c` is one.
    assert_eq!(file(&json, "a.c")["analysis_status"], "complete");
    let diagnostics = json["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0]["path"], "bad.c");
}

/// 契約: ADR-069。findingの有無は構成・ファイルごとに「調べたか」を持ち、その
/// `FUNCTION_COUNT`のEが利用不可なら調べていない（0件ではない）。
#[test]
fn a_file_that_was_not_checked_has_no_findings_to_read_as_zero() {
    let json = analyze(BANNED);
    assert_eq!(
        checked(&json, "a.c"),
        ["e available/-", "n available/-", "p available/-"]
    );
    // `b.c` was checked in `p` and has none; `e` and `n` have no entry for it.
    assert_eq!(
        checked(&json, "b.c"),
        [
            "e not_available/missing_build_profile",
            "n not_available/missing_build_profile",
            "p available/-"
        ]
    );
    // `bad.c` calls `gets` but its unit has a syntax error: not checked.
    assert_eq!(
        checked(&json, "bad.c"),
        [
            "e not_available/missing_build_profile",
            "n not_available/missing_build_profile",
            "p not_available/frontend_error"
        ]
    );
    assert_eq!(
        checked(&json, "h.h"),
        ["e available/-", "n available/-", "p available/-"]
    );
}

/// 契約: ADR-069。除外に当たったfindingも消さずに記録し、最初に当たった除外の理由と番号を
/// `suppression`に持つ。規則とパスが合わなければnull。
#[test]
fn an_excluded_finding_is_recorded_with_the_reason_and_the_first_exclusion() {
    let json = analyze(&format!(
        "{BANNED}
[[rules.exclusions]]
rule = \"lcm:banned-api\"
paths = [\"h.h\"]
reason = \"legacy header\"

[[rules.exclusions]]
rule = \"clang:-Wformat-security\"
paths = [\"a.c\"]
reason = \"the caller checks the format\"

[[rules.exclusions]]
rule = \"lcm:banned-api\"
paths = [\"h.h\", \"a.c\"]
reason = \"second\"
"
    ));
    let suppressions = |path: &str| -> Vec<(String, Value)> {
        file(&json, path)["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|finding| finding["build_profile_id"] == "p")
            .map(|finding| {
                (
                    format!(
                        "{}:{} {}",
                        finding["position"][0],
                        finding["position"][1],
                        finding["rule"]["rule_id"].as_str().unwrap()
                    ),
                    finding["suppression"].clone(),
                )
            })
            .collect()
    };
    // Nothing is removed: the same findings as without exclusions.
    let mut expected = Vec::new();
    for profile in ["e", "n", "p"] {
        expected.extend(a_rows(profile));
    }
    assert_eq!(rows(&json, "a.c"), expected);
    let a = suppressions("a.c");
    let suppressed: Vec<_> = a
        .iter()
        .filter(|(_, suppression)| !suppression.is_null())
        .cloned()
        .collect();
    assert_eq!(
        suppressed,
        [
            (
                "11:3 banned-api".to_owned(),
                json!({"exclusion": 2, "reason": "second"})
            ),
            (
                "12:3 banned-api".to_owned(),
                json!({"exclusion": 2, "reason": "second"})
            ),
            (
                "13:3 banned-api".to_owned(),
                json!({"exclusion": 2, "reason": "second"})
            ),
            (
                "14:3 banned-api".to_owned(),
                json!({"exclusion": 2, "reason": "second"})
            ),
            (
                "32:9 -Wformat-security".to_owned(),
                json!({"exclusion": 1, "reason": "the caller checks the format"})
            ),
            (
                "52:9 -Wformat-security".to_owned(),
                json!({"exclusion": 1, "reason": "the caller checks the format"})
            ),
        ]
    );
    // `h.h` matches the first and the third exclusion: the first is recorded.
    assert_eq!(
        suppressions("h.h"),
        [(
            "4:3 banned-api".to_owned(),
            json!({"exclusion": 0, "reason": "legacy header"})
        )]
    );
}

/// 契約: ADR-069。`[rules]`がなければ`banned_apis`は空で、`lcm:banned-api`のfindingはない。
/// Clangの警告は設定にかかわらず記録する。
#[test]
fn without_banned_apis_only_the_clang_rules_find() {
    let json = analyze("");
    let found = rows(&json, "a.c");
    assert!(found.iter().all(|row| row.contains(" clang:")), "{found:?}");
    assert_eq!(found.len(), 3 * 11, "{found:?}");
    assert_eq!(rows(&json, "h.h"), Vec::<String>::new());
}
