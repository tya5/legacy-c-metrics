//! E/D through `lcm analyze --compile-commands` (ADR-016, ADR-002 verification
//! examples). Expected values are hand-derived in
//! `tests/fixtures/c/profiles/README.md` and ADR-002, not taken from a run.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const METRICS: [&str; 7] = [
    "E_COMPLEXITY",
    "E_SOURCE",
    "E_MACRO_BODY",
    "E_BUILTIN_OR_GENERATED",
    "E_UNRESOLVED",
    "E_CONDITIONAL_ACTIVE_COUNT",
    "D_COMPLEXITY",
];

fn fixture_dir(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c")
        .join(name)
}

/// Writes a database whose entries are `(file, argv)` compiled in `directory`.
fn database(tree: &Fixture, name: &str, directory: &Path, entries: &[(&str, &[&str])]) -> String {
    let entries: Vec<Value> = entries
        .iter()
        .map(|(file, argv)| {
            json!({"directory": directory.to_str().unwrap(), "file": file, "arguments": argv})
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

fn lcm(root: &Path, args: &[&str]) -> Output {
    let cache_tree = capture_fixture::Fixture::new();
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(["analyze", "--cache-dir", cache_tree.0.to_str().unwrap()])
        .arg("--root")
        .arg(root)
        .args(args)
        .output()
        .unwrap()
}

fn ok(out: Output) -> Value {
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn file<'a>(json: &'a Value, path: &str) -> &'a Value {
    json["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == path)
        .unwrap_or_else(|| panic!("{path} is missing"))
}

/// The cell of one metric of one function in one profile.
type Cell = (Option<i64>, &'static str, Option<&'static str>);

fn values(function: &Value, profile: &str) -> Vec<Cell> {
    cells(function, profile, &METRICS)
}

/// E only: an `effective_only` function has no S and no D.
fn e_values(function: &Value, profile: &str) -> Vec<Cell> {
    cells(function, profile, &METRICS[..6])
}

fn cells(function: &Value, profile: &str, metrics: &[&str]) -> Vec<Cell> {
    metrics
        .iter()
        .map(|metric| {
            let value = function["values"]
                .as_array()
                .unwrap()
                .iter()
                .find(|v| v["metric_id"] == *metric && v["build_profile_id"] == profile)
                .unwrap_or_else(|| panic!("{metric} for {profile} is missing"));
            let text = |key: &str| {
                value[key]
                    .as_str()
                    .map(|s| &*Box::leak(s.to_owned().into()))
            };
            (
                value["value"].as_i64(),
                text("availability").unwrap(),
                text("unavailable_reason"),
            )
        })
        .collect()
}

/// `[E, source, macro_body, builtin, unresolved, conditional_active, D]`.
/// (file, function index, S, profile a, profile b)
type Expected = (&'static str, usize, i64, Vec<Cell>, Vec<Cell>);

/// `[E, source, macro_body, builtin, unresolved, conditional_active, D]`.
fn counts(e: [i64; 7]) -> Vec<Cell> {
    e.iter().map(|&n| (Some(n), "available", None)).collect()
}

fn none(availability: &'static str, reason: &'static str) -> Vec<Cell> {
    vec![(None, availability, Some(reason)); 7]
}

fn s_complexity(function: &Value) -> i64 {
    function["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["metric_id"] == "S_COMPLEXITY")
        .unwrap()["value"]
        .as_i64()
        .unwrap()
}

fn sha256(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

/// The profile-independent value of `metric` (`--profile-stats`), if any.
fn statistic(function: &Value, metric: &str) -> Option<Value> {
    function["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["metric_id"] == metric && v["build_profile_id"].is_null())
        .map(|v| v["value"].clone())
}

/// 契約: ADR-020、ADR-022。本体の`{` `}`がファイルに書かれたeffective_only関数は、
/// 構成をまたいで1つのレコード（波括弧の位置から作る同じID）になる。ファイルを解析した構成に現れなければ
/// not_applicable、エラーでファイルのEが得られない構成はその理由、DBにエントリが無い構成は
/// missing_build_profile。マクロで生じる関数は構成ごとのレコードのまま。--profile-statsは
/// source関数と同じ集合規則（Dが無いのでD統計も無い）。値は`profiles/README.md`で手で導いた。
#[test]
fn written_effective_only_functions_are_one_record_across_profiles() {
    let tree = Fixture::new();
    let dir = fixture_dir("profiles");
    let file_name = "effective_only.c";
    let profile = |name: &str, argv: &[&str]| {
        format!(
            "{name}={}",
            database(&tree, name, &dir, &[(file_name, argv)])
        )
    };
    let a = profile("a", &["clang", "-DWIDE=1", "-c", file_name]);
    let b = profile("b", &["clang", "-c", file_name]);
    let json = ok(lcm(
        &dir,
        &[
            "--compile-commands",
            &a,
            "--compile-commands",
            &b,
            "--profile-stats",
        ],
    ));
    let functions = file(&json, file_name)["functions"].as_array().unwrap();
    let records: Vec<(&str, &str)> = functions
        .iter()
        .map(|f| {
            assert_eq!(f["origin"], "effective_only");
            (f["name"].as_str().unwrap(), f["id"].as_str().unwrap())
        })
        .collect();
    assert_eq!(
        records,
        [
            (
                "both",
                r#"["effective_only","effective_only.c",[[7,19],[13,1]]]"#
            ),
            (
                "wide",
                r#"["effective_only","effective_only.c",[[16,19],[18,1]]]"#
            ),
            (
                "generated",
                r#"["effective_only","a","effective_only.c",[21,1],"generated",2]"#
            ),
            (
                "generated",
                r#"["effective_only","b","effective_only.c",[21,1],"generated",1]"#
            ),
        ]
    );
    let not_applicable = vec![(None, "not_applicable", Some("not_applicable")); 6];
    assert_eq!(
        e_values(&functions[0], "a"),
        counts([3, 3, 0, 0, 0, 1, 0])[..6]
    );
    assert_eq!(
        e_values(&functions[0], "b"),
        counts([2, 2, 0, 0, 0, 0, 0])[..6]
    );
    assert_eq!(
        e_values(&functions[1], "a"),
        counts([1, 1, 0, 0, 0, 1, 0])[..6]
    );
    assert_eq!(e_values(&functions[1], "b"), not_applicable);
    assert_eq!(
        e_values(&functions[2], "a"),
        counts([2, 0, 2, 0, 0, 0, 0])[..6]
    );
    assert_eq!(
        e_values(&functions[3], "b"),
        counts([2, 0, 2, 0, 0, 0, 0])[..6]
    );
    // A per-profile record has values of its own profile only.
    for (function, other) in [(&functions[2], "b"), (&functions[3], "a")] {
        assert!(
            function["values"]
                .as_array()
                .unwrap()
                .iter()
                .all(|v| v["build_profile_id"] != other)
        );
    }
    let stats = |function: &Value| {
        [
            "E_MAX",
            "E_MIN",
            "E_AVERAGE",
            "E_RANGE",
            "E_CONFIG_COUNT",
            "D_POSITIVE_COUNT",
            "D_NEGATIVE_COUNT",
        ]
        .map(|metric| statistic(function, metric))
    };
    assert_eq!(
        stats(&functions[0]),
        [
            Some(json!(3)),
            Some(json!(2)),
            Some(json!(2.5)),
            Some(json!(1)),
            Some(json!(2)),
            None,
            None
        ]
    );
    assert_eq!(
        stats(&functions[1]),
        [
            Some(json!(1)),
            Some(json!(1)),
            Some(json!(1.0)),
            Some(json!(0)),
            Some(json!(1)),
            None,
            None
        ]
    );
    assert_eq!(
        stats(&functions[2]),
        [None, None, None, None, None, None, None]
    );

    // An error withholds the file's E in profile c; profile d has no entry.
    let c = profile(
        "c",
        &["clang", "-DWIDE=1", "-include", "absent.h", "-c", file_name],
    );
    let d = format!(
        "d={}",
        database(
            &tree,
            "d",
            &dir,
            &[("update.c", &["clang", "-c", "update.c"])]
        )
    );
    let json = ok(lcm(
        &dir,
        &[
            "--compile-commands",
            &a,
            "--compile-commands",
            &c,
            "--compile-commands",
            &d,
        ],
    ));
    let both = &file(&json, file_name)["functions"][0];
    assert_eq!(both["name"], "both");
    assert_eq!(e_values(both, "a"), counts([3, 3, 0, 0, 0, 1, 0])[..6]);
    assert_eq!(
        e_values(both, "c"),
        vec![(None, "not_available", Some("missing_header")); 6]
    );
    assert_eq!(
        e_values(both, "d"),
        vec![(None, "not_available", Some("missing_build_profile")); 6]
    );
}

/// 契約: ADR-022。関数の同一性は本体の`{` `}`の物理位置だけで決まる。名前がマクロで生じる
/// `static TASK_FUNCTION(idle, arg) {`（portTASK_FUNCTION型）と、名前を`##`で貼り合わせる
/// `DECLARE(stop) {`は、source関数と対応してDが出て、Clangの名前が`effective_name`になる。
/// 構成によってClangの名前が異なる関数は、source関数ならeffective_nameがnull、
/// effective_onlyなら最初の構成の名前で、どちらも警告の診断が付く。値は`profiles/README.md`で
/// 手で導いた。
#[test]
fn functions_are_identified_by_their_written_braces() {
    let tree = Fixture::new();
    let dir = fixture_dir("profiles");
    let file_name = "brace_identity.c";
    let profile = |name: &str, argv: &[&str]| {
        format!(
            "{name}={}",
            database(&tree, name, &dir, &[(file_name, argv)])
        )
    };
    let a = profile("a", &["clang", "-DSUFFIX=a", "-c", file_name]);
    let b = profile("b", &["clang", "-DSUFFIX=b", "-c", file_name]);
    let json = ok(lcm(
        &dir,
        &[
            "--compile-commands",
            &a,
            "--compile-commands",
            &b,
            "--profile-stats",
        ],
    ));
    let functions = file(&json, file_name)["functions"].as_array().unwrap();
    let records: Vec<(&str, &str, Value)> = functions
        .iter()
        .map(|f| {
            (
                f["name"].as_str().unwrap(),
                f["origin"].as_str().unwrap(),
                f["effective_name"].clone(),
            )
        })
        .collect();
    assert_eq!(
        records,
        [
            ("TASK_FUNCTION", "source", json!("idle")),
            ("DECLARE", "source", json!("stop_impl")),
            ("VARIANT", "source", Value::Null),
            ("f_a", "effective_only", Value::Null),
        ]
    );
    for profile in ["a", "b"] {
        assert_eq!(
            values(&functions[0], profile),
            counts([3, 2, 1, 0, 0, 0, 1])
        );
        assert_eq!(
            values(&functions[1], profile),
            counts([2, 2, 0, 0, 0, 0, 0])
        );
        assert_eq!(
            values(&functions[2], profile),
            counts([1, 1, 0, 0, 0, 0, 0])
        );
        assert_eq!(
            e_values(&functions[3], profile),
            counts([1, 1, 0, 0, 0, 0, 0])[..6]
        );
    }
    assert_eq!(
        functions[3]["id"],
        r#"["effective_only","brace_identity.c",[[25,19],[27,1]]]"#
    );
    let stats = |function: &Value| {
        [
            "E_MAX",
            "E_MIN",
            "E_AVERAGE",
            "E_RANGE",
            "E_CONFIG_COUNT",
            "D_POSITIVE_COUNT",
            "D_NEGATIVE_COUNT",
        ]
        .map(|metric| statistic(function, metric))
    };
    assert_eq!(
        stats(&functions[0]),
        [
            Some(json!(3)),
            Some(json!(3)),
            Some(json!(3.0)),
            Some(json!(0)),
            Some(json!(1)),
            Some(json!(2)),
            Some(json!(0))
        ]
    );
    assert_eq!(
        stats(&functions[3]),
        [
            Some(json!(1)),
            Some(json!(1)),
            Some(json!(1.0)),
            Some(json!(0)),
            Some(json!(1)),
            None,
            None
        ]
    );
    let warnings: Vec<&Value> = json["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["code"] == "inconsistent_effective_name")
        .collect();
    assert_eq!(
        warnings,
        [
            &json!({
                "severity": "warning",
                "code": "inconsistent_effective_name",
                "message": "this function has different Clang names (a: run_a, b: run_b)",
                "path": file_name,
                "build_profile_id": null,
                "source_range": {"start": [21, 1], "end": [23, 1]},
                "location": null,
            }),
            &json!({
                "severity": "warning",
                "code": "inconsistent_effective_name",
                "message": "this function has different Clang names (a: f_a, b: f_b)",
                "path": file_name,
                "build_profile_id": null,
                "source_range": {"start": [25, 1], "end": [27, 1]},
                "location": null,
            }),
        ]
    );
}

/// 契約: ADR-020 `--system-include [NAME=]DIR`。NAME付きはその構成だけに効き、
/// 別の構成ではそのヘッダーが見つからずmissing_headerになる。NAMEなしは全構成に効く。
/// `host.c`は`<stdio.h>`を`profiles/system`から読む（S=1、E=1、D=0）。
#[test]
fn named_system_include_applies_to_its_profile_only() {
    let tree = Fixture::new();
    let dir = fixture_dir("profiles");
    let argv: &[&str] = &["clang", "-c", "host.c"];
    let a = format!("a={}", database(&tree, "a", &dir, &[("host.c", argv)]));
    let b = format!("b={}", database(&tree, "b", &dir, &[("host.c", argv)]));
    let system = dir.join("system").to_str().unwrap().to_owned();
    let run = |include: &str| {
        ok(lcm(
            &dir,
            &[
                "--compile-commands",
                &a,
                "--compile-commands",
                &b,
                "--system-include",
                include,
            ],
        ))
    };
    let found = counts([1, 1, 0, 0, 0, 0, 0]);

    let named = run(&format!("a={system}"));
    let function = &file(&named, "host.c")["functions"][0];
    assert_eq!(values(function, "a"), found);
    assert_eq!(
        values(function, "b"),
        none("not_available", "missing_header")
    );

    let unnamed = run(&system);
    let function = &file(&unnamed, "host.c")["functions"][0];
    assert_eq!(values(function, "a"), found);
    assert_eq!(values(function, "b"), found);
}

/// 契約: ADR-016 値・出力、ADR-002 検証例。2つの構成それぞれのE/Dを関数に付け、
/// 除外アームはnot_applicable、missing_headerはその構成だけ利用不可でS/Pは残り、
/// データベースにないファイルはmissing_build_profile。Dは両方がavailableのときだけ。
#[test]
fn profiles_give_each_function_e_and_d_per_profile() {
    let tree = Fixture::new();
    let dir = fixture_dir("profiles");
    let a = database(
        &tree,
        "a",
        &dir,
        &[
            ("update.c", &["clang", "-DTARGET_A=1", "-c", "update.c"]),
            ("check.c", &["clang", "-DENABLE_EXTRA=1", "-c", "check.c"]),
            ("arms.c", &["clang", "-DTARGET_A=1", "-c", "arms.c"]),
            ("missing.c", &["clang", "-c", "missing.c"]),
        ],
    );
    let b = database(
        &tree,
        "b",
        &dir,
        &[
            ("update.c", &["clang", "-c", "update.c"]),
            ("check.c", &["clang", "-c", "check.c"]),
            ("arms.c", &["clang", "-c", "arms.c"]),
        ],
    );
    let json = ok(lcm(
        &dir,
        &[
            "--compile-commands",
            &format!("a={a}"),
            "--compile-commands",
            &format!("b={b}"),
        ],
    ));

    assert_eq!(json["status"], "partial");
    assert_eq!(json["result"]["snapshot_schema_version"], 45);
    let paths: Vec<_> = json["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, ["update.c", "check.c", "arms.c", "missing.c"]);

    let not_applicable = || none("not_applicable", "not_applicable");
    // (file, function index, S, profile a, profile b)
    let functions: Vec<Expected> = vec![
        (
            "update.c",
            0,
            4,
            counts([3, 3, 0, 0, 0, 1, -1]),
            counts([3, 3, 0, 0, 0, 1, -1]),
        ),
        (
            "check.c",
            0,
            2,
            counts([3, 2, 1, 0, 0, 1, 1]),
            counts([2, 1, 1, 0, 0, 0, 0]),
        ),
        (
            "arms.c",
            0,
            2,
            counts([2, 2, 0, 0, 0, 2, 0]),
            not_applicable(),
        ),
        (
            "arms.c",
            1,
            1,
            not_applicable(),
            counts([1, 1, 0, 0, 0, 1, 0]),
        ),
        (
            "missing.c",
            0,
            2,
            none("not_available", "missing_header"),
            none("not_available", "missing_build_profile"),
        ),
    ];
    for (path, index, s, expected_a, expected_b) in functions {
        let function = &file(&json, path)["functions"][index];
        assert_eq!(function["origin"], "source", "{path}");
        assert_eq!(s_complexity(function), s, "{path}[{index}]: S");
        assert_eq!(values(function, "a"), expected_a, "{path}[{index}] a");
        assert_eq!(values(function, "b"), expected_b, "{path}[{index}] b");
    }

    // Per-file profile records: status and the two hashes.
    // The engine reports dependency paths with native separators.
    let main = |path: &str| {
        let path = dir.join(path).to_str().unwrap().to_owned();
        if cfg!(windows) {
            path.replace('/', "\\")
        } else {
            path
        }
    };
    let update = file(&json, "update.c");
    assert_eq!(
        update["profiles"],
        json!([
            {
                "build_profile_id": "a",
                "analysis_status": "complete",
                "command_hash": "sha256:ecb8aa8e65781f36f90da111c62ff8cdcba025af3a63a24c7ad33f945ffdaec9",
                "dependency_hash": sha256(
                    format!("{}\0{}\n", main("update.c"), update["input_hash"].as_str().unwrap()).as_bytes()
                ),
                "translation_units": null,
            },
            {
                "build_profile_id": "b",
                "analysis_status": "complete",
                "command_hash": "sha256:e785439d126214acb4e16548ab63ef8635e83a80901f18d213d1b2549d3c0718",
                "dependency_hash": sha256(
                    format!("{}\0{}\n", main("update.c"), update["input_hash"].as_str().unwrap()).as_bytes()
                ),
                "translation_units": null,
            },
        ])
    );
    for path in ["check.c", "arms.c"] {
        let records = file(&json, path)["profiles"].as_array().unwrap();
        assert_eq!(records.len(), 2, "{path}");
        for record in records {
            assert_eq!(record["analysis_status"], "complete", "{path}");
            assert!(
                record["command_hash"]
                    .as_str()
                    .unwrap()
                    .starts_with("sha256:")
            );
            assert!(
                record["dependency_hash"]
                    .as_str()
                    .unwrap()
                    .starts_with("sha256:")
            );
        }
        assert_eq!(file(&json, path)["analysis_status"], "complete", "{path}");
    }
    let missing = file(&json, "missing.c");
    assert_eq!(missing["analysis_status"], "partial");
    assert_eq!(missing["profiles"][0]["analysis_status"], "partial");
    assert_eq!(missing["profiles"][1]["analysis_status"], "not_analyzed");
    assert_eq!(missing["profiles"][1]["command_hash"], Value::Null);
    assert_eq!(missing["profiles"][1]["dependency_hash"], Value::Null);
    // S/P stay available although the profile could not be analyzed.
    assert!(
        missing["values"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["metric_id"] == "LOC" && v["availability"] == "available")
    );

    // The one profile error is a diagnostic with the file and the profile.
    let diagnostics = json["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0]["code"], "missing_header");
    assert_eq!(diagnostics[0]["severity"], "error");
    assert_eq!(diagnostics[0]["path"], "missing.c");
    assert_eq!(diagnostics[0]["build_profile_id"], "a");
    // Clang reported the missing header at the #include line of the main file
    // (the file name token `"nothere.h"` starts at column 10).
    assert_eq!(
        diagnostics[0]["location"],
        json!({"path": "missing.c", "line": 1, "column": 10})
    );
}

/// 契約: agent-integration §2.2 `location`。Clangが報告した位置（ヘッダー内も）。
/// `path`は`--root`配下ならルート相対、それ以外は絶対パス。
#[test]
fn a_diagnostic_location_names_the_header_clang_reported() {
    let tree = Fixture::new();
    let dir = fixture_dir("profiles");
    let db = database(
        &tree,
        "p",
        &dir,
        &[("badheader.c", &["clang", "-c", "badheader.c"])],
    );
    let json = ok(lcm(&dir, &["--compile-commands", &format!("p={db}")]));
    let diagnostics = json["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0]["code"], "frontend_error");
    assert_eq!(diagnostics[0]["path"], "badheader.c");
    // The `error` token of `#error x`.
    assert_eq!(
        diagnostics[0]["location"],
        json!({"path": "bad.h", "line": 1, "column": 2})
    );
    assert_eq!(diagnostics[0]["source_range"], Value::Null);

    // The same header reached from a root that does not contain it: absolute.
    let header = dir.join("bad.h").to_str().unwrap().to_owned();
    let outside = Fixture::new();
    outside.write("outside.c", format!("#include \"{header}\"\n").as_bytes());
    let root = outside.0.clone();
    let db = database(
        &tree,
        "q",
        &root,
        &[("outside.c", &["clang", "-c", "outside.c"])],
    );
    let json = ok(lcm(&root, &["--compile-commands", &format!("q={db}")]));
    let location = &json["diagnostics"][0]["location"];
    let native = if cfg!(windows) {
        header.replace('/', "\\")
    } else {
        header
    };
    assert_eq!(location["path"], native.as_str());
    assert_eq!(location["line"], 1);
}

/// 契約: ADR-016 入力。FILEにデータベースにないファイルを指定しても、S/Pは出て、
/// 各構成のE/Dはmissing_build_profile、構成の記録はnot_analyzed。
#[test]
fn a_file_in_no_database_has_s_p_and_missing_build_profile() {
    let tree = Fixture::new();
    let dir = fixture_dir("profiles");
    let db = database(
        &tree,
        "a",
        &dir,
        &[("update.c", &["clang", "-c", "update.c"])],
    );
    let json = ok(lcm(
        &dir,
        &[
            "--compile-commands",
            &format!("a={db}"),
            dir.join("host.c").to_str().unwrap(),
        ],
    ));
    let host = file(&json, "host.c");
    assert_eq!(host["analysis_status"], "complete");
    assert_eq!(
        host["profiles"],
        json!([{"build_profile_id": "a", "analysis_status": "not_analyzed", "command_hash": null, "dependency_hash": null, "translation_units": null}])
    );
    assert_eq!(
        values(&host["functions"][0], "a"),
        none("not_available", "missing_build_profile")
    );
    // The file is not built in profile a: its E/D are not_available, but that is
    // outside the required scope (ADR-006), so the result is complete.
    assert_eq!(json["status"], "complete");
    assert_eq!(json["diagnostics"], json!([]));
}

/// 契約: ADR-101。戻り値の型をマクロで包んだ定義は、Clangの関数と同じ1件の`source`の
/// レコードになり、`effective_only`は出ない。IDは頭の最初の字句からの署名を持つ（ADR-022）。
/// 値は`function_shapes/README.md`で手で導いた（どれもマクロは型だけなのでE = S）。
#[test]
fn a_wrapped_return_type_gives_one_record_per_function() {
    let tree = Fixture::new();
    let dir = fixture_dir("function_shapes");
    let name = "wrapped_type.c";
    let db = database(&tree, "p", &dir, &[(name, &["clang", "-c", name])]);
    let json = ok(lcm(&dir, &["--compile-commands", &format!("p={db}")]));
    let records: Vec<_> = file(&json, name)["functions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            assert_eq!(f["origin"], "source");
            let id: Vec<Value> = serde_json::from_str(f["id"].as_str().unwrap()).unwrap();
            let e = f["values"]
                .as_array()
                .unwrap()
                .iter()
                .find(|v| v["metric_id"] == "E_COMPLEXITY")
                .unwrap();
            (id[2].as_str().unwrap().to_owned(), e["value"].as_i64())
        })
        .collect();
    let expected = [
        ("EXPORT ( int ) plain ( void )", 1),
        ("static EXPORT ( const char * ) text ( int a )", 2),
        ("EXPORT ( void ) empty ( )", 1),
        (
            "extern __attribute__ ( ( cold ) ) EXPORT ( T ) marked ( T a , T b ) \
             __attribute__ ( ( used ) )",
            2,
        ),
        ("POOL ( a ) static EXPORT ( int ) pooled ( void )", 1),
    ]
    .map(|(signature, e)| (signature.to_owned(), Some(e)));
    assert_eq!(records, expected);
}

/// 契約: ADR-108。マクロで包んだK&R形式の定義は展開前の名前と値を持たないが、構成が
/// あればClangの名前の関数とEの値が出る。`old_list`は`if`が1つでE 2、`old_t`はE 1。
#[test]
fn a_wrapped_old_style_definition_keeps_its_effective_function() {
    let tree = Fixture::new();
    tree.write(
        "old.c",
        b"#define EXPORT(type) type\ntypedef int T;\n\
          EXPORT(int) old_list(a) int a; { if (a) return 1; return 0; }\n\
          EXPORT(T) old_t(a) T a; { return a; }\n",
    );
    let root = tree.0.canonicalize().unwrap();
    let db = database(&tree, "p", &root, &[("old.c", &["clang", "-c", "old.c"])]);
    let json = ok(lcm(&root, &["--compile-commands", &format!("p={db}")]));
    let found: Vec<_> = file(&json, "old.c")["functions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let e = f["values"]
                .as_array()
                .unwrap()
                .iter()
                .find(|v| v["metric_id"] == "E_COMPLEXITY")
                .unwrap();
            (
                f["name"].as_str().unwrap(),
                f["origin"].as_str().unwrap(),
                e["value"].as_i64(),
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            ("old_list", "effective_only", Some(2)),
            ("old_t", "effective_only", Some(1)),
        ]
    );
}

/// 契約: ADR-016 値。S関数に対応しないE関数は`origin: "effective_only"`の関数
/// レコードで、その構成のE値だけを持つ（S・Dは出さない）。
/// braces.cは波括弧をマクロが作るので、どちらの関数も対応せず、基準点1（ソース宣言）だけ。
#[test]
fn macro_generated_functions_are_effective_only_records() {
    let tree = Fixture::new();
    let dir = fixture_dir("profile/correspondence");
    let db = database(
        &tree,
        "p",
        &dir,
        &[("braces.c", &["clang", "-c", "braces.c"])],
    );
    let json = ok(lcm(&dir, &["--compile-commands", &format!("p={db}")]));
    let braces = file(&json, "braces.c");
    let only: Vec<&Value> = braces["functions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["origin"] == "effective_only")
        .collect();
    let mut names: Vec<_> = only.iter().map(|f| f["name"].as_str().unwrap()).collect();
    names.sort_unstable();
    assert_eq!(names, ["close_macro", "open_macro"]);
    for function in only {
        let ids: Vec<_> = function["values"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["metric_id"].as_str().unwrap())
            .collect();
        let mut expected_ids = METRICS[..6].to_vec();
        expected_ids.extend([
            "STATEMENT_COUNT",
            "COGNITIVE_COMPLEXITY",
            "NESTING_DEPTH",
            "STATE_MUTATION_COUNT",
            "POINTER_DEREFERENCE_COUNT",
            "GLOBAL_ACCESS_COUNT",
            "CONTINUATION_COUNT",
            "LOCAL_VARIABLE_COUNT",
            "EXIT_POINT_COUNT",
            "BITWISE_EXPRESSION_COUNT",
            "VOLATILE_ACCESS_COUNT",
            "REGISTER_ACCESS_COUNT",
            "D_MACRO_SHARE",
            "D_CONDITION_SHARE",
            "MACRO_TRACE_COVERAGE",
            "ISR_COMPLEXITY",
            "STACK_ALLOCATION_ESTIMATE",
            "COVERAGE_LINES",
            "COVERAGE_BRANCHES",
            "FAN_OUT",
            "FAN_IN",
            "RECURSIVE_CALL_COUNT",
            "HEAP_API_COUNT",
            "BLOCKING_CALL_COUNT",
            "CALL_CHAIN_DEPTH",
            "REALTIME_PATH_DEPTH",
            "STACK_PATH_ESTIMATE",
        ]);
        assert_eq!(ids, expected_ids, "E values only");
        assert!(
            function["id"]
                .as_str()
                .unwrap()
                .starts_with(r#"["effective_only","p","braces.c","#)
        );
        // ADR-002: the base point's origin is the body's `{`, which OPEN
        // writes for open_macro and the source writes for close_macro.
        let expected = match function["name"].as_str().unwrap() {
            "open_macro" => [Some(1), Some(0), Some(1), Some(0), Some(0), Some(0)],
            _ => [Some(1), Some(1), Some(0), Some(0), Some(0), Some(0)],
        };
        assert_eq!(values_of(function, "p"), expected);
        // open_macro's base point is macro_body: 1/1; close_macro has no macro point.
        let coverage = match function["name"].as_str().unwrap() {
            "open_macro" => ratio(Some((1, 1))),
            _ => ratio(None),
        };
        assert_eq!(coverage_of(function, "p"), coverage);
    }
}

/// The six E values of ADR-002 (STATEMENT_COUNT, COGNITIVE_COMPLEXITY and
/// CONTINUATION_COUNT are the contracts of `statement_count.rs`,
/// `cognitive_complexity.rs` and `continuation_count.rs`).
fn values_of(function: &Value, profile: &str) -> Vec<Option<i64>> {
    function["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| {
            v["build_profile_id"] == profile
                && METRICS[..6].contains(&v["metric_id"].as_str().unwrap())
        })
        .map(|v| v["value"].as_i64())
        .collect()
}

/// A MACRO_TRACE_COVERAGE record: (value, numerator, denominator, availability, reason).
type Coverage = (
    Option<f64>,
    Option<i64>,
    Option<i64>,
    String,
    Option<String>,
);

/// The coverage of a numerator/denominator pair, or null (not_applicable).
fn ratio(counts: Option<(i64, i64)>) -> Coverage {
    match counts {
        Some((n, d)) => (
            Some(n as f64 / d as f64),
            Some(n),
            Some(d),
            "available".into(),
            None,
        ),
        None => (
            None,
            None,
            None,
            "not_applicable".into(),
            Some("not_applicable".into()),
        ),
    }
}

fn coverage_of(function: &Value, profile: &str) -> Coverage {
    let value = function["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["metric_id"] == "MACRO_TRACE_COVERAGE" && v["build_profile_id"] == profile)
        .unwrap_or_else(|| panic!("MACRO_TRACE_COVERAGE for {profile} is missing"));
    assert_eq!(value["scope"], "E");
    assert_eq!(value["entity_kind"], "function");
    (
        value["value"].as_f64(),
        value["numerator"].as_i64(),
        value["denominator"].as_i64(),
        value["availability"].as_str().unwrap().to_owned(),
        value["unavailable_reason"].as_str().map(str::to_owned),
    )
}

/// The `M_UNRESOLVED_EXPANSION_COUNT` of a file in a profile: (value, availability, reason).
fn unresolved_expansions(file: &Value, profile: &str) -> (Option<i64>, String, Option<String>) {
    let value = file["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| {
            v["metric_id"] == "M_UNRESOLVED_EXPANSION_COUNT" && v["build_profile_id"] == profile
        })
        .unwrap_or_else(|| panic!("M_UNRESOLVED_EXPANSION_COUNT for {profile} is missing"));
    assert_eq!(value["scope"], "E");
    assert_eq!(value["entity_kind"], "file");
    assert_eq!(value["entity_id"], file["path"]);
    (
        value["value"].as_i64(),
        value["availability"].as_str().unwrap().to_owned(),
        value["unavailable_reason"].as_str().map(str::to_owned),
    )
}

fn functions_named<'a>(file: &'a Value, name: &str) -> &'a Value {
    file["functions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == name)
        .unwrap_or_else(|| panic!("function {name} is missing"))
}

/// 契約: ADR-002 追跡率、カタログ MACRO_TRACE_COVERAGE / M_UNRESOLVED_EXPANSION_COUNT。
/// 追跡率は関数（sourceもeffective_onlyも）ごと・構成ごとの比率で、分子分母を保持し、
/// 分母0はnull（not_applicable）。Eが得られない構成では同じ状態・理由。
/// 未解決展開数はファイルごと・構成ごとで、エラーでEが出ない構成ではそのエラーが理由、
/// エントリのない構成はmissing_build_profile。値はtests/fixtures/c/profiles/README.mdの手導出値:
/// nested.cとgenerated.cは2/2、check.cは両構成で1/1、update.cはnull、未解決は完全な構成で0。
#[test]
fn macro_trace_coverage_and_unresolved_expansions_per_profile() {
    let tree = Fixture::new();
    let dir = fixture_dir("profiles");
    let a = database(
        &tree,
        "a",
        &dir,
        &[
            ("nested.c", &["clang", "-c", "nested.c"]),
            ("generated.c", &["clang", "-c", "generated.c"]),
            ("check.c", &["clang", "-DENABLE_EXTRA=1", "-c", "check.c"]),
            ("update.c", &["clang", "-c", "update.c"]),
            ("missing.c", &["clang", "-c", "missing.c"]),
        ],
    );
    let b = database(
        &tree,
        "b",
        &dir,
        &[
            ("check.c", &["clang", "-c", "check.c"]),
            ("update.c", &["clang", "-c", "update.c"]),
        ],
    );
    let json = ok(lcm(
        &dir,
        &[
            "--compile-commands",
            &format!("a={a}"),
            "--compile-commands",
            &format!("b={b}"),
        ],
    ));

    let nested = file(&json, "nested.c");
    for name in ["nested", "argument"] {
        assert_eq!(
            coverage_of(functions_named(nested, name), "a"),
            ratio(Some((2, 2))),
            "{name}"
        );
        // Profile b has no entry for the file: not available, like E.
        assert_eq!(
            coverage_of(functions_named(nested, name), "b"),
            (
                None,
                None,
                None,
                "not_available".into(),
                Some("missing_build_profile".into())
            ),
            "{name}"
        );
    }
    // generated.c has no source function; both are effective_only records.
    let generated = file(&json, "generated.c");
    let only: Vec<&Value> = generated["functions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["origin"] == "effective_only")
        .collect();
    let mut names: Vec<_> = only.iter().map(|f| f["name"].as_str().unwrap()).collect();
    names.sort_unstable();
    assert_eq!(names, ["get_a", "get_b"]);
    for function in only {
        assert_eq!(coverage_of(function, "a"), ratio(Some((2, 2))));
    }
    let check = file(&json, "check.c");
    for profile in ["a", "b"] {
        assert_eq!(
            coverage_of(&check["functions"][0], profile),
            ratio(Some((1, 1))),
            "{profile}"
        );
    }
    // No macro point at all: the denominator is 0, so null.
    let update = file(&json, "update.c");
    for profile in ["a", "b"] {
        assert_eq!(
            coverage_of(&update["functions"][0], profile),
            ratio(None),
            "{profile}"
        );
    }
    // E is unavailable: the coverage has the same availability and reason as E.
    let missing = file(&json, "missing.c");
    assert_eq!(
        coverage_of(&missing["functions"][0], "a"),
        (
            None,
            None,
            None,
            "not_available".into(),
            Some("missing_header".into())
        )
    );

    let count = |file: &Value, profile: &str| unresolved_expansions(file, profile);
    let zero = (Some(0), "available".to_owned(), None);
    let no_entry = (
        None,
        "not_available".to_owned(),
        Some("missing_build_profile".to_owned()),
    );
    assert_eq!(count(nested, "a"), zero);
    assert_eq!(count(nested, "b"), no_entry);
    assert_eq!(count(check, "a"), zero);
    assert_eq!(count(check, "b"), zero);
    assert_eq!(count(update, "b"), zero);
    assert_eq!(
        count(missing, "a"),
        (
            None,
            "not_available".to_owned(),
            Some("missing_header".to_owned())
        )
    );
    assert_eq!(count(missing, "b"), no_entry);
}

const STATISTICS: [&str; 7] = [
    "E_MAX",
    "E_MIN",
    "E_AVERAGE",
    "E_RANGE",
    "E_CONFIG_COUNT",
    "D_POSITIVE_COUNT",
    "D_NEGATIVE_COUNT",
];

/// The statistics of one function (no build profile): (value, availability, reason).
fn statistics(function: &Value) -> Vec<(Option<f64>, String, Option<String>)> {
    STATISTICS
        .iter()
        .map(|metric| {
            let value = function["values"]
                .as_array()
                .unwrap()
                .iter()
                .find(|v| v["metric_id"] == *metric)
                .unwrap_or_else(|| panic!("{metric} is missing"));
            assert_eq!(
                value["build_profile_id"],
                Value::Null,
                "{metric} spans the profiles"
            );
            (
                value["value"].as_f64(),
                value["availability"].as_str().unwrap().to_owned(),
                value["unavailable_reason"].as_str().map(str::to_owned),
            )
        })
        .collect()
}

/// 契約: FR-030/カタログ §11（profile statistic）。`--profile-stats`で、関数ごとに
/// 構成をまたぐ7つの統計を、そのEが得られた構成の集合だけで出す。値は
/// `profiles_give_each_function_e_and_d_per_profile`の手導出値から導く:
/// check.c: E 3と2、D +1と0 → max 3, min 2, 平均2.5, 幅1, 異なる値2, D>0が1, D<0が0。
/// update.c: E 3と3、D -1と-1。arms.c: 除外された構成を除き1構成だけ。
/// missing.c: 構成aはエントリがありmissing_headerなので、部分集合では計算せず全てnot_available（構成bはエントリがなく集合に入らない）。
/// target.c: 構成aだけが構築する → その1構成の統計。
#[test]
fn profile_stats_span_the_profiles_that_compile_the_function() {
    let tree = Fixture::new();
    let dir = fixture_dir("profiles");
    let a = database(
        &tree,
        "a",
        &dir,
        &[
            ("update.c", &["clang", "-DTARGET_A=1", "-c", "update.c"]),
            ("check.c", &["clang", "-DENABLE_EXTRA=1", "-c", "check.c"]),
            ("arms.c", &["clang", "-DTARGET_A=1", "-c", "arms.c"]),
            ("missing.c", &["clang", "-c", "missing.c"]),
            // Built for this configuration only.
            ("target.c", &["gcc", "-c", "target.c"]),
        ],
    );
    let b = database(
        &tree,
        "b",
        &dir,
        &[
            ("update.c", &["clang", "-c", "update.c"]),
            ("check.c", &["clang", "-c", "check.c"]),
            ("arms.c", &["clang", "-c", "arms.c"]),
        ],
    );
    let args = [
        "--compile-commands".to_owned(),
        format!("a={a}"),
        "--compile-commands".to_owned(),
        format!("b={b}"),
    ];
    let with_stats: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .chain(["--profile-stats"])
        .collect();
    let json = ok(lcm(&dir, &with_stats));

    let known = |numbers: [f64; 7]| -> Vec<(Option<f64>, String, Option<String>)> {
        numbers
            .iter()
            .map(|&n| (Some(n), "available".to_owned(), None))
            .collect()
    };
    let unavailable = |availability: &str, reason: &str| {
        vec![(None, availability.to_owned(), Some(reason.to_owned())); 7]
    };
    // [max, min, average, range, config count, D > 0, D < 0]
    let rows = [
        ("update.c", 0, known([3.0, 3.0, 3.0, 0.0, 1.0, 0.0, 2.0])),
        ("check.c", 0, known([3.0, 2.0, 2.5, 1.0, 2.0, 1.0, 0.0])),
        ("arms.c", 0, known([2.0, 2.0, 2.0, 0.0, 1.0, 0.0, 0.0])),
        ("arms.c", 1, known([1.0, 1.0, 1.0, 0.0, 1.0, 0.0, 0.0])),
        (
            "missing.c",
            0,
            unavailable("not_available", "missing_header"),
        ),
        // target.c is built by profile a only (E 2, S 4, D -2): the statistics are
        // over that one profile, and profile b's missing entry does not make them
        // unavailable. (missing.c above: profile a has an entry and failed, so it
        // decides; profile b has no entry and is not part of the set.)
        ("target.c", 0, known([2.0, 2.0, 2.0, 0.0, 1.0, 0.0, 1.0])),
    ];
    for (path, index, expected) in rows {
        let function = &file(&json, path)["functions"][index];
        assert_eq!(statistics(function), expected, "{path}[{index}]");
    }

    // Without the option nothing changes: no statistic is output.
    let plain = ok(lcm(
        &dir,
        &args.iter().map(String::as_str).collect::<Vec<_>>(),
    ));
    for file in plain["result"]["files"].as_array().unwrap() {
        for function in file["functions"].as_array().unwrap() {
            assert!(
                function["values"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|v| !STATISTICS.contains(&v["metric_id"].as_str().unwrap()))
            );
        }
    }
}

/// 契約: `--profile-stats`は`--compile-commands`が前提（使用法エラー、終了コード10）。
#[test]
fn profile_stats_without_compile_commands_is_a_usage_error() {
    let dir = fixture_dir("profiles");
    let out = lcm(
        &dir,
        &["--profile-stats", dir.join("update.c").to_str().unwrap()],
    );
    assert_eq!(out.status.code(), Some(10), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(envelope["error"]["code"], "usage_error");
}
