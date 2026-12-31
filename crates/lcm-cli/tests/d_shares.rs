//! ADR-053: D_MACRO_SHARE and D_CONDITION_SHARE of each function and file per
//! profile, ratios of E_MACRO_BODY and E_CONDITIONAL_ACTIVE_COUNT to
//! E_COMPLEXITY. Expected values are hand-derived in
//! `tests/fixtures/c/d-shares/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;
#[path = "support/csv_table.rs"]
mod csv_table;

use std::path::{Path, PathBuf};
use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

const UNITS: [&str; 2] = ["shares.c", "broken.c"];

fn project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/d-shares")
}

/// The fixture analyzed in profile `p` (all units) and `q` (`shares.c` with
/// `-DA`).
fn analyze(extra_arguments: &[&str]) -> Value {
    let cache_tree = capture_fixture::Fixture::new();
    let project = project();
    let tree = Fixture::new();
    let mut command = Command::new(env!("CARGO_BIN_EXE_lcm"));
    command
        .args(["analyze", "--cache-dir", cache_tree.0.to_str().unwrap()])
        .args(["--root", project.to_str().unwrap()])
        .args(extra_arguments);
    for (name, units) in [("p", &UNITS[..]), ("q", &["shares.c"][..])] {
        let entries: Vec<Value> = units
            .iter()
            .map(|unit| {
                let mut arguments = vec!["clang"];
                if name == "q" && *unit == "shares.c" {
                    arguments.push("-DA");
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
    for unit in UNITS {
        command.arg(project.join(unit));
    }
    let output = command.output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

fn file<'a>(envelope: &'a Value, path: &str) -> &'a Value {
    envelope["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == path)
        .unwrap_or_else(|| panic!("{path} is not in the result"))
}

fn function<'a>(file: &'a Value, name: &str) -> &'a Value {
    file["functions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|function| function["name"] == name)
        .unwrap_or_else(|| panic!("{name} is not in the file"))
}

fn value<'a>(entity: &'a Value, metric: &str, profile: &str) -> &'a Value {
    let found: Vec<_> = entity["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["metric_id"] == metric && v["build_profile_id"] == profile)
        .collect();
    assert_eq!(found.len(), 1, "{metric} {profile}");
    found[0]
}

/// What a value states: `availability` and the reason when there is no number,
/// else `numerator/denominator` (checking that the number is their quotient).
fn state(entity: &Value, metric: &str, profile: &str) -> String {
    let value = value(entity, metric, profile);
    let availability = value["availability"].as_str().unwrap();
    if let Some(reason) = value["unavailable_reason"].as_str() {
        return format!("{availability} {reason}");
    }
    let (numerator, denominator) = (&value["numerator"], &value["denominator"]);
    assert!(!numerator.is_null(), "{metric} {profile}: counts are kept");
    let text = format!("{numerator}/{denominator}");
    let quotient = numerator.as_f64().unwrap() / denominator.as_f64().unwrap();
    // serde_json reads a float with one unit of last-place error.
    assert!(
        (value["value"].as_f64().unwrap() - quotient).abs() < 1e-12,
        "{metric} {profile}"
    );
    text
}

/// 契約: ADR-053。関数の比率は同じ構成の`E_MACRO_BODY`・`E_CONDITIONAL_ACTIVE_COUNT`を
/// `E_COMPLEXITY`で割ったもの。マクロの本体の点と条件アームの点は重なりうる（`both`の`q`）。
#[test]
fn function_shares_are_the_ratios_of_the_e_values() {
    let envelope = analyze(&[]);
    let shares = file(&envelope, "shares.c");
    let rows: Vec<[String; 5]> = ["plain", "checked", "armed", "guarded", "both"]
        .iter()
        .map(|name| {
            let function = function(shares, name);
            [
                state(function, "D_MACRO_SHARE", "p"),
                state(function, "D_CONDITION_SHARE", "p"),
                state(function, "D_MACRO_SHARE", "q"),
                state(function, "D_CONDITION_SHARE", "q"),
                name.to_string(),
            ]
        })
        .collect();
    let expected = [
        ["0/2", "0/2", "0/2", "0/2", "plain"],
        ["1/2", "0/2", "1/2", "0/2", "checked"],
        ["1/2", "0/2", "1/3", "1/3", "armed"],
        ["", "", "0/2", "2/2", "guarded"],
        ["0/1", "0/1", "1/2", "1/2", "both"],
    ];
    for (row, expected) in rows.iter().zip(expected) {
        let mut expected = expected.map(str::to_owned);
        if expected[0].is_empty() {
            // A function the profile does not compile has the availability of
            // its E_COMPLEXITY there.
            let function = function(shares, &expected[4]);
            let reason = state(function, "E_COMPLEXITY", "p");
            expected[0] = reason.clone();
            expected[1] = reason;
        }
        assert_eq!(row, &expected);
    }
}

/// 契約: ADR-053。ASTのないユニットの関数（`missing_header`）や、その構成にないファイルの
/// 関数（`missing_build_profile`）の比率は、同じ構成の`E_COMPLEXITY`と同じ可用性。
#[test]
fn unavailable_e_makes_both_shares_unavailable_with_its_reason() {
    let envelope = analyze(&[]);
    let broken = function(file(&envelope, "broken.c"), "broken_fn");
    for (profile, reason) in [
        ("p", "not_available missing_header"),
        ("q", "not_available missing_build_profile"),
    ] {
        assert_eq!(state(broken, "E_COMPLEXITY", profile), reason);
        for metric in ["D_MACRO_SHARE", "D_CONDITION_SHARE"] {
            assert_eq!(state(broken, metric, profile), reason, "{metric} {profile}");
        }
    }
}

/// 契約: ADR-053とADR-040。ファイルの値はなく、`lcm report`が関数の分子・分母の和から
/// ファイル（グループ）の比率を再計算する。
#[test]
fn report_recomputes_the_file_ratio_from_the_functions_counts() {
    let tree = Fixture::new();
    let db = tree.0.join("lcm.sqlite");
    analyze(&["--db", db.to_str().unwrap()]);
    let report = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(["report", "--db", db.to_str().unwrap()])
        .args([
            "--group-by",
            "file",
            "--metric",
            "D_MACRO_SHARE,D_CONDITION_SHARE",
            "--format",
            "csv",
        ])
        .output()
        .unwrap();
    assert_eq!(report.status.code(), Some(0), "{report:?}");
    let table = csv_table::parse(&report.stdout);
    let column = |name: &str| table.column(name);
    // One row per profile; the columns of each metric side by side (ADR-113).
    let rows: Vec<[&str; 7]> = (0..table.rows.len())
        .filter(|&row| column("group_path")[row] == "shares.c")
        .map(|row| {
            [
                column("build_profile_id")[row],
                column("D_MACRO_SHARE_ratio")[row],
                column("D_MACRO_SHARE_evidence_numerator_sum")[row],
                column("D_MACRO_SHARE_evidence_denominator_sum")[row],
                column("D_CONDITION_SHARE_ratio")[row],
                column("D_CONDITION_SHARE_evidence_numerator_sum")[row],
                column("D_CONDITION_SHARE_evidence_denominator_sum")[row],
            ]
        })
        .collect();
    assert_eq!(
        rows,
        [
            ["p", "0.2857142857142857", "2", "7", "0.0", "0", "7"],
            [
                "q",
                "0.2727272727272727",
                "3",
                "11",
                "0.36363636363636365",
                "4",
                "11"
            ],
        ]
    );
}
