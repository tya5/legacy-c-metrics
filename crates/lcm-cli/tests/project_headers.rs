//! ADR-024: the files under the root that the analyzed translation units read
//! are files of the snapshot, and the units of a profile decide the E of their
//! functions together. Expected values are hand-derived in
//! `tests/fixtures/c/headers/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

const METRICS: [&str; 7] = [
    "E_COMPLEXITY",
    "E_SOURCE",
    "E_MACRO_BODY",
    "E_BUILTIN_OR_GENERATED",
    "E_UNRESOLVED",
    "E_CONDITIONAL_ACTIVE_COUNT",
    "D_COMPLEXITY",
];

/// The fixture project, by a plain absolute path: on Windows a canonical
/// (`\\?\`) directory would not resolve the units' `/`-separated includes.
fn project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/headers/project")
}

/// A database whose entries are `(file, argv)` compiled in `directory`.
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

fn lcm(root: &Path, args: &[&str]) -> Value {
    let cache_tree = capture_fixture::Fixture::new();
    let out: Output = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(["analyze", "--cache-dir", cache_tree.0.to_str().unwrap()])
        .arg("--root")
        .arg(root)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn function<'a>(file: &'a Value, name: &str) -> &'a Value {
    file["functions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|function| function["name"] == name)
        .unwrap_or_else(|| panic!("{name} is missing"))
}

type Cell = (Option<i64>, String, Option<String>);

/// One cell per metric of `metrics` in `profile`.
fn cells(entity: &Value, profile: &str, metrics: &[&str]) -> Vec<Cell> {
    metrics
        .iter()
        .map(|metric| {
            let value = entity["values"]
                .as_array()
                .unwrap()
                .iter()
                .find(|v| v["metric_id"] == *metric && v["build_profile_id"] == profile)
                .unwrap_or_else(|| panic!("{metric} for {profile} is missing"));
            (
                value["value"].as_i64(),
                value["availability"].as_str().unwrap().to_owned(),
                value["unavailable_reason"].as_str().map(str::to_owned),
            )
        })
        .collect()
}

/// `[E, source, macro_body, builtin, unresolved, conditional_active, D]`.
fn counts(values: &[i64]) -> Vec<Cell> {
    values
        .iter()
        .map(|&n| (Some(n), "available".to_owned(), None))
        .collect()
}

fn none(count: usize, availability: &str, reason: &str) -> Vec<Cell> {
    vec![(None, availability.to_owned(), Some(reason.to_owned())); count]
}

/// 契約: ADR-024。構成付きの解析は、翻訳単位が読んだ`--root`配下のファイルを、入力の後に
/// パス順で加える（`--root`外のヘッダーは加えない）。ヘッダーの構成の記録は読んだ翻訳単位の
/// 一覧を持ち、ハッシュを持たない。読んだ翻訳単位がない構成はnot_analyzedで、E/Dは
/// missing_build_profile。ヘッダーの関数のEは構成ごとに、コンパイルした翻訳単位で一致すれば
/// その値、違えばunknown/translation_unit_dependentと警告、どの翻訳単位でも除外アームなら
/// not_applicable。マクロが生む関数は構成の中で1つのレコード。include guardは条件アーム
/// ではない（ADR-002）ので、ほかの条件の外にある`same`の点はconditionalに数えない。
/// 値は`headers/README.md`で手で導いた。
#[test]
fn headers_read_by_the_units_are_files_whose_e_the_units_decide_together() {
    let tree = Fixture::new();
    let root = project();
    let p = database(
        &tree,
        "p",
        &root,
        &[
            ("a.c", &["clang", "-I../vendor", "-c", "a.c"]),
            ("b.c", &["clang", "-c", "b.c"]),
        ],
    );
    let q = database(&tree, "q", &root, &[("c.c", &["clang", "-c", "c.c"])]);
    let json = lcm(
        &root,
        &[
            "--compile-commands",
            &format!("p={p}"),
            "--compile-commands",
            &format!("q={q}"),
        ],
    );
    let files = json["result"]["files"].as_array().unwrap();
    let paths: Vec<&str> = files.iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(
        paths,
        ["a.c", "b.c", "c.c", "include/shared.h"],
        "{}",
        json["diagnostics"]
    );

    let header = &files[3];
    assert_eq!(header["analysis_status"], "complete");
    assert_eq!(
        header["profiles"],
        json!([
            {"build_profile_id": "p", "analysis_status": "complete", "command_hash": null,
             "dependency_hash": null, "translation_units": ["a.c", "b.c"]},
            {"build_profile_id": "q", "analysis_status": "not_analyzed", "command_hash": null,
             "dependency_hash": null, "translation_units": null},
        ])
    );
    let unresolved = |profile| cells(header, profile, &["M_UNRESOLVED_EXPANSION_COUNT"]);
    assert_eq!(unresolved("p"), counts(&[0]));
    assert_eq!(
        unresolved("q"),
        none(1, "not_available", "missing_build_profile")
    );

    for (name, expected) in [
        ("same", counts(&[2, 2, 0, 0, 0, 0, 0])),
        ("varies", none(7, "unknown", "translation_unit_dependent")),
        ("only_a", counts(&[2, 2, 0, 0, 0, 2, 0])),
        ("never", none(7, "not_applicable", "not_applicable")),
    ] {
        let function = function(header, name);
        assert_eq!(function["origin"], "source", "{name}");
        assert_eq!(cells(function, "p", &METRICS), expected, "{name}");
        assert_eq!(
            cells(function, "q", &METRICS),
            none(7, "not_available", "missing_build_profile"),
            "{name}"
        );
    }
    assert_eq!(
        function(header, "varies")["source_range"],
        json!({"start": [12, 1], "end": [20, 1]})
    );

    // One record of profile p for both units.
    let generated: Vec<&Value> = header["functions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["origin"] == "effective_only")
        .collect();
    assert_eq!(generated.len(), 1, "{generated:?}");
    let get = generated[0];
    assert_eq!(get["name"], "get_1");
    assert_eq!(
        get["id"],
        r#"["effective_only","p","include/shared.h",[34,1],"get_1"]"#
    );
    assert_eq!(
        get["source_range"],
        json!({"start": [34, 1], "end": [34, 9]})
    );
    assert_eq!(cells(get, "p", &METRICS[..6]), counts(&[1, 0, 1, 0, 0, 0]));
    let coverage = get["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["metric_id"] == "MACRO_TRACE_COVERAGE")
        .unwrap();
    assert_eq!(
        (&coverage["numerator"], &coverage["denominator"]),
        (&json!(1), &json!(1))
    );

    // The units' disagreement is a warning on the header naming both units.
    let dependent: Vec<&Value> = json["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["code"] == "translation_unit_dependent")
        .collect();
    assert_eq!(dependent.len(), 1, "{dependent:?}");
    let warning = dependent[0];
    assert_eq!(warning["severity"], "warning");
    assert_eq!(warning["path"], "include/shared.h");
    assert_eq!(warning["build_profile_id"], "p");
    assert_eq!(
        warning["source_range"],
        json!({"start": [12, 1], "end": [20, 1]})
    );
    let message = warning["message"].as_str().unwrap();
    assert!(
        message.contains("E_COMPLEXITY 3") && message.contains("in a.c"),
        "{message}"
    );
    assert!(
        message.contains("E_COMPLEXITY 2") && message.contains("in b.c"),
        "{message}"
    );
    // An unknown value makes the result partial (ADR-006).
    assert_eq!(json["status"], "partial");
}

/// 契約: ADR-024 補足。FILEに書いたヘッダーも、構成ごとに役割が決まる: 解析する翻訳単位が
/// 読んでいればヘッダーの記録（ここでは`a.c`だけ）で、値はその翻訳単位のもの。
#[test]
fn a_header_named_as_a_file_is_a_header_of_the_units_that_read_it() {
    let tree = Fixture::new();
    let root = project();
    let p = database(
        &tree,
        "p",
        &root,
        &[
            ("a.c", &["clang", "-I../vendor", "-c", "a.c"]),
            ("b.c", &["clang", "-c", "b.c"]),
        ],
    );
    let json = lcm(
        &root,
        &[
            "--compile-commands",
            &format!("p={p}"),
            root.join("include/shared.h").to_str().unwrap(),
            root.join("a.c").to_str().unwrap(),
        ],
    );
    let files = json["result"]["files"].as_array().unwrap();
    let paths: Vec<&str> = files.iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(paths, ["include/shared.h", "a.c"]);
    assert!(files[1]["profiles"][0]["command_hash"].is_string());
    let header = &files[0];
    assert_eq!(header["profiles"][0]["translation_units"], json!(["a.c"]));
    assert_eq!(
        cells(function(header, "varies"), "p", &METRICS),
        counts(&[3, 3, 0, 0, 0, 1, 0])
    );
}

/// 契約: ADR-024 補足。結果が待つファイルどうしでも、ヘッダーの翻訳単位は入力順の番号で
/// 名指しされる: 入力の先頭に書いたヘッダー（どの構成にも単位がない）を、後ろに書いた
/// 一部の構成にしか単位がないファイル（`a.c`、`b.c`）が読む。ヘッダーの値は
/// `headers_read_by_the_units_are_files_whose_e_the_units_decide_together`と同じで、
/// 警告は両方の単位を名指しし、構成`q`だけの`c.c`は`p`ではヘッダーでも単位でもない。
#[test]
fn files_that_wait_for_each_other_name_their_units_by_input_order() {
    let tree = Fixture::new();
    let root = project();
    let p = database(
        &tree,
        "p",
        &root,
        &[
            ("a.c", &["clang", "-I../vendor", "-c", "a.c"]),
            ("b.c", &["clang", "-c", "b.c"]),
        ],
    );
    let q = database(&tree, "q", &root, &[("c.c", &["clang", "-c", "c.c"])]);
    let named = ["include/shared.h", "a.c", "b.c", "c.c"].map(|file| root.join(file));
    let mut args = vec![
        "--compile-commands".to_owned(),
        format!("p={p}"),
        "--compile-commands".to_owned(),
        format!("q={q}"),
    ];
    args.extend(named.iter().map(|file| file.to_str().unwrap().to_owned()));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let json = lcm(&root, &args);
    let files = json["result"]["files"].as_array().unwrap();
    let paths: Vec<&str> = files.iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(
        paths,
        ["include/shared.h", "a.c", "b.c", "c.c"],
        "{}",
        json["diagnostics"]
    );
    let header = &files[0];
    assert_eq!(
        header["profiles"],
        json!([
            {"build_profile_id": "p", "analysis_status": "complete", "command_hash": null,
             "dependency_hash": null, "translation_units": ["a.c", "b.c"]},
            {"build_profile_id": "q", "analysis_status": "not_analyzed", "command_hash": null,
             "dependency_hash": null, "translation_units": null},
        ])
    );
    for (name, expected) in [
        ("same", counts(&[2, 2, 0, 0, 0, 0, 0])),
        ("varies", none(7, "unknown", "translation_unit_dependent")),
        ("only_a", counts(&[2, 2, 0, 0, 0, 2, 0])),
    ] {
        assert_eq!(
            cells(function(header, name), "p", &METRICS),
            expected,
            "{name}"
        );
    }
    let dependent: Vec<&Value> = json["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["code"] == "translation_unit_dependent")
        .collect();
    assert_eq!(dependent.len(), 1, "{dependent:?}");
    let message = dependent[0]["message"].as_str().unwrap();
    assert!(
        message.contains("E_COMPLEXITY 3") && message.contains("in a.c"),
        "{message}"
    );
    assert!(
        message.contains("E_COMPLEXITY 2") && message.contains("in b.c"),
        "{message}"
    );
    // `a.c` and `b.c` are units in `p` only; `c.c` is a unit in `q` only.
    for (file, unit_in, missing) in [
        (&files[1], "p", "q"),
        (&files[2], "p", "q"),
        (&files[3], "q", "p"),
    ] {
        let profiles = file["profiles"].as_array().unwrap();
        let status = |id: &str| {
            profiles
                .iter()
                .find(|profile| profile["build_profile_id"] == id)
                .unwrap()["command_hash"]
                .is_string()
        };
        assert!(status(unit_in), "{}", file["path"]);
        assert!(!status(missing), "{}", file["path"]);
    }
}

/// 契約: ADR-024（ADR-023の`exclude`）。翻訳単位が読んだファイルにも`exclude`を適用し、
/// 外したファイルは`excluded_file_count`に1度だけ数える（入力に書いて外したファイルを
/// 翻訳単位が読んでも、2度数えない）。翻訳単位のEは変わらない。
#[test]
fn exclude_leaves_out_the_headers_the_units_read() {
    let tree = Fixture::new();
    let root = project();
    let p = database(
        &tree,
        "p",
        &root,
        &[
            ("a.c", &["clang", "-I../vendor", "-c", "a.c"]),
            ("b.c", &["clang", "-c", "b.c"]),
        ],
    );
    let config = tree.write("lcm.toml", b"[analysis]\nexclude = [\"include/**\"]\n");
    let profiles = [
        "--config",
        config.to_str().unwrap(),
        "--compile-commands",
        &format!("p={p}"),
    ];
    let named = ["include/shared.h", "a.c", "b.c"].map(|file| root.join(file));
    let named = named.each_ref().map(|file| file.to_str().unwrap());
    for (mode, files) in [
        ("the database's files", &[][..]),
        ("named files", &named[..]),
    ] {
        let args: Vec<&str> = profiles
            .iter()
            .copied()
            .chain(files.iter().copied())
            .collect();
        let json = lcm(&root, &args);
        let files = json["result"]["files"].as_array().unwrap();
        let paths: Vec<&str> = files.iter().map(|f| f["path"].as_str().unwrap()).collect();
        assert_eq!(paths, ["a.c", "b.c"], "{mode}");
        assert_eq!(json["result"]["excluded_file_count"], 1, "{mode}");
        assert_eq!(
            cells(function(&files[0], "a"), "p", &METRICS[..1]),
            counts(&[1]),
            "{mode}"
        );
    }
}

/// 契約: ADR-002（2026-12-26明確化）。ファイル全体を囲んでいても、制御マクロでない条件
/// （`#if FEATURE`）は条件アームなので、その中の関数の点はE_CONDITIONAL_ACTIVE_COUNTに入る。
/// 同じ翻訳単位が読むヘッダーのinclude guardは条件アームではない。
#[test]
fn a_feature_condition_around_a_file_is_a_conditional_arm_and_a_guard_is_not() {
    let tree = Fixture::new();
    let root = project();
    let r = database(
        &tree,
        "r",
        &root,
        &[("feature.c", &["clang", "-DFEATURE=1", "-c", "feature.c"])],
    );
    let json = lcm(&root, &["--compile-commands", &format!("r={r}")]);
    let files = json["result"]["files"].as_array().unwrap();
    let paths: Vec<&str> = files.iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(
        paths,
        ["feature.c", "include/shared.h"],
        "{}",
        json["diagnostics"]
    );
    assert_eq!(
        cells(function(&files[0], "feature"), "r", &METRICS),
        counts(&[2, 2, 0, 0, 0, 2, 0])
    );
    assert_eq!(
        cells(function(&files[1], "same"), "r", &METRICS),
        counts(&[2, 2, 0, 0, 0, 0, 0])
    );
}
