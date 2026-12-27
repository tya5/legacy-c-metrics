//! ADR-051: PUBLIC_API_COUNT and STATIC_FUNCTION_RATIO of each file per
//! profile, from Clang's linkage in the expanded AST. Expected values are
//! hand-derived in `tests/fixtures/c/linkage/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

#[path = "support/csv_table.rs"]
mod csv_table;

fn project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/linkage")
}

/// The fixture analyzed in profiles `p` (all four units) and `q` (`main.c`
/// with `-DWITH_EXTRA`, and `other.c`).
fn analyze(extra_arguments: &[&str]) -> Value {
    let cache_tree = capture_fixture::Fixture::new();
    let project = project();
    let tree = Fixture::new();
    let mut command = Command::new(env!("CARGO_BIN_EXE_lcm"));
    command
        .args(["analyze", "--cache-dir", cache_tree.0.to_str().unwrap()])
        .args(["--root", project.to_str().unwrap()])
        .args(extra_arguments);
    for (name, units) in [
        ("p", &["main.c", "other.c", "data.c", "broken.c"][..]),
        ("q", &["main.c", "other.c"][..]),
    ] {
        let entries: Vec<Value> = units
            .iter()
            .map(|unit| {
                let mut arguments = vec!["clang"];
                if name == "q" && *unit == "main.c" {
                    arguments.push("-DWITH_EXTRA");
                }
                arguments.extend(["-c", unit]);
                json!({
                    "directory": project.to_str().unwrap(),
                    "file": unit,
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
    for unit in ["main.c", "other.c", "data.c", "broken.c"] {
        command.arg(project.join(unit));
    }
    let output = command.output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

/// What one file-level value of a profile states: `availability`, then the
/// reason when there is no number, else the value, then the counts when kept.
fn state(file: &Value, metric: &str, profile: &str) -> String {
    let found: Vec<_> = file["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["metric_id"] == metric && v["build_profile_id"] == profile)
        .collect();
    assert_eq!(found.len(), 1, "{metric} {profile}");
    let value = found[0];
    let mut text = value["availability"].as_str().unwrap().to_owned();
    if let Some(reason) = value["unavailable_reason"].as_str() {
        text += &format!(" {reason}");
    } else {
        text += &format!(" {}", value["value"]);
    }
    if !value["numerator"].is_null() {
        text += &format!(" {}/{}", value["numerator"], value["denominator"]);
    }
    text
}

fn file<'a>(envelope: &'a Value, path: &str) -> &'a Value {
    envelope["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == path)
        .unwrap_or_else(|| panic!("{path} is not in the result"))
}

/// 契約: ADR-051。ファイルごと・構成ごとに、関数の定義はClangの外部リンケージ（`static`・マクロで
/// 隠れた`static`は内部）で、ファイルスコープの変数の定義（仮定義は1つ、`extern`だけの宣言は数えない）
/// は外部リンケージのものを数える。可用性は同じファイル・構成の`FUNCTION_COUNT`のEと同じ。
#[test]
fn public_api_and_static_function_ratio_per_file_and_profile() {
    let envelope = analyze(&[]);
    // (file, [PUBLIC_API_COUNT p, q], [STATIC_FUNCTION_RATIO p, q])
    let expected = [
        (
            "main.c",
            ["available 8", "available 9"],
            ["available 0.5 3/6", "available 0.42857142857142855 3/7"],
        ),
        (
            "other.c",
            ["available 1", "available 1"],
            ["available 0.0 0/1", "available 0.0 0/1"],
        ),
        (
            "data.c",
            ["available 2", "not_available missing_build_profile"],
            [
                "not_applicable not_applicable 0/0",
                "not_available missing_build_profile",
            ],
        ),
        (
            "broken.c",
            [
                "not_available missing_header",
                "not_available missing_build_profile",
            ],
            [
                "not_available missing_header",
                "not_available missing_build_profile",
            ],
        ),
        (
            "shared.h",
            ["available 2", "available 2"],
            ["available 0.5 1/2", "available 0.5 1/2"],
        ),
        (
            "varying.h",
            [
                "unknown translation_unit_dependent",
                "unknown translation_unit_dependent",
            ],
            [
                "unknown translation_unit_dependent",
                "unknown translation_unit_dependent",
            ],
        ),
        (
            "vars.h",
            [
                "unknown translation_unit_dependent",
                "unknown translation_unit_dependent",
            ],
            [
                "not_applicable not_applicable 0/0",
                "not_applicable not_applicable 0/0",
            ],
        ),
    ];
    for (path, public_api, static_ratio) in expected {
        let file = file(&envelope, path);
        for (index, profile) in ["p", "q"].into_iter().enumerate() {
            assert_eq!(
                state(file, "PUBLIC_API_COUNT", profile),
                public_api[index],
                "{path} {profile} PUBLIC_API_COUNT"
            );
            assert_eq!(
                state(file, "STATIC_FUNCTION_RATIO", profile),
                static_ratio[index],
                "{path} {profile} STATIC_FUNCTION_RATIO"
            );
        }
    }
}

/// 契約: ADR-051。分母は同じファイル・構成の`FUNCTION_COUNT`のEで数える関数の数、可用性もそれと同じ
/// （ヘッダーの翻訳単位依存を除く）。
#[test]
fn the_denominator_and_the_availability_follow_function_count_in_e() {
    let envelope = analyze(&[]);
    for file in envelope["result"]["files"].as_array().unwrap() {
        for profile in ["p", "q"] {
            let functions = state(file, "FUNCTION_COUNT", profile);
            let ratio = state(file, "STATIC_FUNCTION_RATIO", profile);
            let public_api = state(file, "PUBLIC_API_COUNT", profile);
            match functions.strip_prefix("available ") {
                Some(count) if !ratio.starts_with("unknown") => {
                    let denominator = ratio.rsplit('/').next().unwrap();
                    assert_eq!(count, denominator, "{} {profile}", file["path"]);
                }
                Some(_) => {}
                None => {
                    assert_eq!(ratio, functions, "{} {profile}", file["path"]);
                    assert_eq!(public_api, functions, "{} {profile}", file["path"]);
                }
            }
        }
    }
}

/// 契約: ADR-051とADR-024。ヘッダーを読む翻訳単位が違うリンケージ・違う変数の集合を出す構成では、
/// 値を選ばず`unknown`にし、翻訳単位を示す警告を出す。
#[test]
fn translation_units_that_disagree_are_named() {
    let envelope = analyze(&[]);
    let warnings: Vec<(&str, &str)> = envelope["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["code"] == "translation_unit_dependent")
        .map(|d| (d["path"].as_str().unwrap(), d["message"].as_str().unwrap()))
        .collect();
    let in_file = |path: &str, needles: &[&str]| {
        assert!(
            warnings
                .iter()
                .any(|(at, message)| *at == path && needles.iter().all(|n| message.contains(n))),
            "no warning for {path} with {needles:?} in {warnings:?}"
        );
    };
    in_file(
        "varying.h",
        &["internal linkage in main.c", "external linkage in other.c"],
    );
    in_file(
        "vars.h",
        &["0 external-linkage variable definitions", "only_here"],
    );
}

/// 契約: ADR-051とADR-040。`PUBLIC_API_COUNT`は構成ごとにファイルの値の和（unique-source
/// additive）、`STATIC_FUNCTION_RATIO`は分子・分母の和から再計算する。
#[test]
fn report_sums_the_counts_and_recomputes_the_ratio() {
    let tree = Fixture::new();
    let db = tree.0.join("lcm.sqlite");
    analyze(&["--db", db.to_str().unwrap()]);
    let report = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(["report", "--db", db.to_str().unwrap()])
        .args([
            "--group-by",
            "file",
            "--metric",
            "PUBLIC_API_COUNT,STATIC_FUNCTION_RATIO",
            "--format",
            "csv",
        ])
        .output()
        .unwrap();
    assert_eq!(report.status.code(), Some(0), "{report:?}");
    let table = csv_table::parse(&report.stdout);
    let column = |name: &str| table.column(name);
    let rows: Vec<[&str; 6]> = (0..table.rows.len())
        .filter(|&row| column("group_path")[row] == "main.c")
        .map(|row| {
            [
                column("metric_id")[row],
                column("group_build_profile_id")[row],
                column("stats_sum")[row],
                column("stats_ratio")[row],
                column("evidence_numerator_sum")[row],
                column("evidence_denominator_sum")[row],
            ]
        })
        .collect();
    assert_eq!(
        rows,
        [
            ["PUBLIC_API_COUNT", "p", "8", "", "", ""],
            ["PUBLIC_API_COUNT", "q", "9", "", "", ""],
            ["STATIC_FUNCTION_RATIO", "p", "", "0.5", "3", "6"],
            [
                "STATIC_FUNCTION_RATIO",
                "q",
                "",
                "0.42857142857142855",
                "3",
                "7"
            ],
        ]
    );
}
