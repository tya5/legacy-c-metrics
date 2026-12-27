//! ADR-031: macro-definition values in `lcm report`. The expected values are
//! derived by hand in `tests/fixtures/c/macro_expansion/README.md`
//! ("Report aggregation (ADR-031)"), not taken from a run.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

/// The fixture project, by a plain absolute path: on Windows a canonical
/// (`\\?\`) directory would not resolve the units' `/`-separated includes.
fn project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/macro_expansion")
}

fn compile_commands(tree: &Fixture, name: &str, files: &[&str]) -> String {
    let entries: Vec<Value> = files
        .iter()
        .map(|file| {
            json!({
                "directory": project().to_str().unwrap(),
                "file": file,
                "arguments": ["clang", "-Iinclude", "-c", file],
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

/// The fixture analyzed in profile `p` (`a.c`, `b.c`) and `q` (`b.c`); returns
/// the database path.
fn analyzed(tree: &Fixture) -> PathBuf {
    let cache_tree = capture_fixture::Fixture::new();
    let p = compile_commands(tree, "p", &["a.c", "b.c"]);
    let q = compile_commands(tree, "q", &["b.c"]);
    let db = tree.0.join("m.sqlite");
    let out = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args([
            "analyze",
            "--cache-dir",
            cache_tree.0.to_str().unwrap(),
            "--root",
            project().to_str().unwrap(),
        ])
        .args(["--db", db.to_str().unwrap()])
        .args(["--compile-commands", &format!("p={p}")])
        .args(["--compile-commands", &format!("q={q}")])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    db
}

fn report_output(db: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(["report", "--db", db.to_str().unwrap()])
        .args(args)
        .output()
        .unwrap()
}

fn report(db: &Path, args: &[&str]) -> Vec<Value> {
    let out = report_output(db, args);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    envelope["result"]["rows"].as_array().unwrap().clone()
}

/// The one row of a group: `path`, the macro name (or none), the profile.
fn row<'a>(rows: &'a [Value], path: Option<&str>, name: Option<&str>, profile: &str) -> &'a Value {
    let found: Vec<_> = rows
        .iter()
        .filter(|row| {
            row["group"]["path"].as_str() == path
                && row["group"]["macro"]["name"].as_str() == name
                && (row["group"]["build_profile_id"].as_str() == Some(profile)
                    || (profile == "-" && row["group"]["build_profile_id"].is_null()))
        })
        .collect();
    assert_eq!(found.len(), 1, "{path:?} {name:?} {profile}: {found:?}");
    found[0]
}

/// The statistics of a row that has them: (sum, min, max, mean, entity_count).
type Stats = (i64, i64, i64, f64, i64);

fn assert_stats(row: &Value, expected: Stats) {
    assert_eq!(row["availability"], "available", "{row}");
    let (sum, min, max, mean, count) = expected;
    assert_eq!(row["stats"]["sum"], json!(sum), "{row}");
    assert_eq!(row["stats"]["min"], json!(min), "{row}");
    assert_eq!(row["stats"]["max"], json!(max), "{row}");
    let actual = row["stats"]["mean"].as_f64().unwrap();
    assert!(
        (actual - mean).abs() < 1e-9,
        "mean {actual} != {mean}: {row}"
    );
    assert_eq!(row["stats"]["entity_count"], json!(count), "{row}");
}

/// (measured, unknown, not_available, excluded)
fn assert_evidence(row: &Value, expected: (u64, u64, u64, u64)) {
    let evidence = &row["evidence"];
    assert_eq!(
        (
            evidence["measured_count"].as_u64().unwrap(),
            evidence["unknown_count"].as_u64().unwrap(),
            evidence["not_available_count"].as_u64().unwrap(),
            evidence["excluded_count"].as_u64().unwrap(),
        ),
        expected,
        "{row}"
    );
}

fn assert_unavailable(row: &Value, availability: &str, reason: &str) {
    assert_eq!(row["availability"], availability, "{row}");
    assert_eq!(row["unavailable_reason"], reason, "{row}");
    for (name, value) in row["stats"].as_object().unwrap() {
        assert!(value.is_null(), "{name} of {row}");
    }
}

const TUD: &str = "translation_unit_dependent";

/// 契約: ADR-031。定義の値は定義が書かれたファイルに属し、file・directory・repositoryに
/// 集まる。macro distribution（`M_EXPANSION_TOKENS`）は定義ごとの値のsum/min/max/mean、
/// 欠損（`translation_unit_dependent`）が一つでもあればグループはunavailable、読まれなかった
/// 構成の定義（`missing_build_profile`）は対象集合から外れる。
#[test]
fn macro_distribution_gathers_per_definition_values_by_defining_file() {
    let tree = Fixture::new();
    let db = analyzed(&tree);
    let rows = report(
        &db,
        &["--group-by", "file", "--metric", "M_EXPANSION_TOKENS"],
    );
    // a.c, b.c, e.h, m.h in two profiles.
    assert_eq!(rows.len(), 8);
    for file in ["a.c", "b.c"] {
        assert_stats(row(&rows, Some(file), None, "p"), (0, 0, 0, 0.0, 1));
    }
    // TEST 7, WRAP 9, NOTHING 0, LAST 0.
    let e_p = row(&rows, Some("include/e.h"), None, "p");
    assert_stats(e_p, (16, 0, 9, 4.0, 4));
    assert_evidence(e_p, (4, 0, 0, 0));
    // `e.h` is not read in `q`: the whole set is out of the target set.
    let e_q = row(&rows, Some("include/e.h"), None, "q");
    assert_unavailable(e_q, "not_applicable", "not_applicable");
    assert_evidence(e_q, (0, 0, 0, 4));
    // SIZE and ID have different expansions in `a.c` and `b.c` in `p`.
    let m_p = row(&rows, Some("include/m.h"), None, "p");
    assert_unavailable(m_p, "unknown", TUD);
    assert_evidence(m_p, (13, 2, 0, 0));
    // In `q` only `b.c` reads `m.h`: ONE 1, CHECK 16, SIZE 9, the other 12 are 0.
    let m_q = row(&rows, Some("include/m.h"), None, "q");
    assert_stats(m_q, (26, 0, 16, 26.0 / 15.0, 15));
    assert_evidence(m_q, (15, 0, 0, 0));

    let rows = report(
        &db,
        &["--group-by", "directory", "--metric", "M_EXPANSION_TOKENS"],
    );
    // The directory is the sum of its files' definitions: `include` holds e.h and m.h.
    let include_p = row(&rows, Some("include"), None, "p");
    assert_unavailable(include_p, "unknown", TUD);
    assert_evidence(include_p, (17, 2, 0, 0));
    let include_q = row(&rows, Some("include"), None, "q");
    assert_stats(include_q, (26, 0, 16, 26.0 / 15.0, 15));
    assert_evidence(include_q, (15, 0, 0, 4));

    let rows = report(
        &db,
        &["--group-by", "repository", "--metric", "M_EXPANSION_TOKENS"],
    );
    let all_p = row(&rows, None, None, "p");
    assert_unavailable(all_p, "unknown", TUD);
    assert_evidence(all_p, (19, 2, 0, 0));
    // `q` leaves out a.c's BASE and the four definitions of e.h (5 excluded).
    let all_q = row(&rows, None, None, "q");
    assert_stats(all_q, (26, 0, 16, 26.0 / 16.0, 16));
    assert_evidence(all_q, (16, 0, 0, 5));
}

/// 契約: ADR-031。unique-source additive（`M_REFERENCE_COUNT`、`M_CONTROL_CONTRIBUTION`）は
/// 定義ごとの値のsum。`M_PARAMETER_COUNT`は構成に依らない値で、関数形式でない定義は
/// not_applicableとして対象集合から外れる。
#[test]
fn additive_and_parameter_metrics_sum_the_definitions_of_a_file() {
    let tree = Fixture::new();
    let db = analyzed(&tree);
    let rows = report(
        &db,
        &[
            "--group-by",
            "file",
            "--metric",
            "M_REFERENCE_COUNT,M_CONTROL_CONTRIBUTION",
        ],
    );
    let sum = |metric: &str, path: &str, profile: &str| -> (i64, i64) {
        let found: Vec<&Value> = rows
            .iter()
            .filter(|r| {
                r["metric_id"] == metric
                    && r["group"]["path"] == path
                    && r["group"]["build_profile_id"] == profile
            })
            .collect();
        assert_eq!(found.len(), 1, "{metric} {path} {profile}");
        assert_eq!(found[0]["availability"], "available");
        assert_eq!(found[0]["stats"].as_object().unwrap().len(), 2);
        (
            found[0]["stats"]["sum"].as_i64().unwrap(),
            found[0]["stats"]["entity_count"].as_i64().unwrap(),
        )
    };
    // TEST and WRAP are each called once in a.c.
    assert_eq!(sum("M_REFERENCE_COUNT", "include/e.h", "p"), (2, 4));
    assert_eq!(sum("M_REFERENCE_COUNT", "include/m.h", "p"), (25, 15));
    assert_eq!(sum("M_REFERENCE_COUNT", "include/m.h", "q"), (4, 15));
    // The `if` of TEST (1), and of CHECK (3 in p, 2 in q).
    assert_eq!(sum("M_CONTROL_CONTRIBUTION", "include/e.h", "p"), (1, 4));
    assert_eq!(sum("M_CONTROL_CONTRIBUTION", "include/m.h", "p"), (3, 15));
    assert_eq!(sum("M_CONTROL_CONTRIBUTION", "include/m.h", "q"), (2, 15));

    let rows = report(
        &db,
        &[
            "--group-by",
            "repository",
            "--metric",
            "M_REFERENCE_COUNT,M_CONTROL_CONTRIBUTION",
        ],
    );
    for (metric, p, q) in [
        ("M_REFERENCE_COUNT", (29, 21), (5, 16)),
        ("M_CONTROL_CONTRIBUTION", (4, 21), (2, 16)),
    ] {
        for (profile, (sum, count)) in [("p", p), ("q", q)] {
            let found: Vec<&Value> = rows
                .iter()
                .filter(|r| r["metric_id"] == metric && r["group"]["build_profile_id"] == profile)
                .collect();
            assert_eq!(found.len(), 1);
            assert_eq!(found[0]["stats"]["sum"], json!(sum), "{metric} {profile}");
            assert_eq!(
                found[0]["stats"]["entity_count"],
                json!(count),
                "{metric} {profile}"
            );
        }
    }

    // 12 parameters over the 10 function-like definitions; the 11 object-like
    // definitions are not applicable and one row serves every profile.
    let rows = report(
        &db,
        &["--group-by", "repository", "--metric", "M_PARAMETER_COUNT"],
    );
    assert_eq!(rows.len(), 1);
    assert_stats(&rows[0], (12, 1, 2, 1.2, 10));
    assert_evidence(&rows[0], (10, 0, 0, 11));
    assert!(rows[0]["group"]["build_profile_id"].is_null());
    let rows = report(
        &db,
        &["--group-by", "file", "--metric", "M_PARAMETER_COUNT"],
    );
    assert_stats(
        row(&rows, Some("include/m.h"), None, "-"),
        (10, 1, 2, 1.25, 8),
    );
    assert_stats(
        row(&rows, Some("include/e.h"), None, "-"),
        (2, 1, 1, 1.0, 2),
    );
}

/// 契約: ADR-031。`M_EXPANSION_DEPTH`（extrema）はグループ内の定義の最大値。
/// 欠損の規則はほかの指標と同じ。
#[test]
fn expansion_depth_takes_the_maximum_of_the_group() {
    let tree = Fixture::new();
    let db = analyzed(&tree);
    let rows = report(
        &db,
        &[
            "--group-by",
            "file",
            "--metric",
            "M_EXPANSION_DEPTH",
            "--stats",
            "max,min",
        ],
    );
    // TEST 1, WRAP 2, NOTHING 0, LAST 0.
    let e_p = row(&rows, Some("include/e.h"), None, "p");
    assert_eq!(e_p["stats"], json!({"max": 2, "min": 0, "entity_count": 4}));
    // m.h in `p`: SIZE and ID are translation-unit dependent.
    assert_unavailable(row(&rows, Some("include/m.h"), None, "p"), "unknown", TUD);
    // m.h in `q`: ONE 1, CHECK 1, SIZE 2, the others 0.
    let m_q = row(&rows, Some("include/m.h"), None, "q");
    assert_eq!(
        m_q["stats"],
        json!({"max": 2, "min": 0, "entity_count": 15})
    );

    let rows = report(
        &db,
        &["--group-by", "repository", "--metric", "M_EXPANSION_DEPTH"],
    );
    let all_q = row(&rows, None, None, "q");
    assert_eq!(
        all_q["stats"],
        json!({"max": 2, "min": 0, "entity_count": 16})
    );
    assert_evidence(all_q, (16, 0, 0, 5));
    assert_unavailable(row(&rows, None, None, "p"), "unknown", TUD);

    // The maximum is always given, the minimum only when asked for.
    let rows = report(
        &db,
        &[
            "--group-by",
            "repository",
            "--metric",
            "M_EXPANSION_DEPTH",
            "--stats",
            "sum",
        ],
    );
    assert_eq!(
        row(&rows, None, None, "q")["stats"],
        json!({"max": 2, "entity_count": 16})
    );
}

/// 契約: ADR-031。`--group-by macro`の行は定義一つで、そのentityの値をそのまま出す
/// （`entity_count`は1）。定義が書かれたファイルと名前・IDを持ち、`function`のグループには
/// 定義の値が現れない。
#[test]
fn macro_groups_are_one_row_per_definition() {
    let tree = Fixture::new();
    let db = analyzed(&tree);
    let rows = report(
        &db,
        &["--group-by", "macro", "--metric", "M_EXPANSION_TOKENS"],
    );
    // 21 definitions, two profiles; the order is the files' and, in a file, the source order.
    assert_eq!(rows.len(), 42);
    assert_eq!(rows[0]["group"]["path"], "a.c");
    assert_eq!(rows[0]["group"]["macro"]["name"], "BASE");
    assert_eq!(rows[0]["group"]["entity"], "macro");
    assert!(rows[0]["group"]["function"].is_null());
    assert!(rows[0]["group"]["macro"]["id"].is_string());
    assert_eq!(rows[0]["group"]["build_profile_id"], "p");
    assert_eq!(rows[1]["group"]["build_profile_id"], "q");
    let names: Vec<_> = rows
        .iter()
        .step_by(2)
        .map(|row| row["group"]["macro"]["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "BASE", "BASE", "TEST", "WRAP", "NOTHING", "LAST", "M_H", "ONE", "ADD", "EMPTY", "STR",
            "CAT", "PAIR", "NEG", "B", "LEVEL", "UNUSED", "CHECK", "SIZE", "ID", "APPLY"
        ]
    );
    let check = |profile: &str| row(&rows, Some("include/m.h"), Some("CHECK"), profile);
    assert_eq!(
        check("p")["stats"],
        json!({"sum": 23, "min": 23, "max": 23, "mean": 23.0, "entity_count": 1})
    );
    assert_eq!(check("q")["stats"]["sum"], json!(16));
    assert_eq!(
        row(&rows, Some("include/m.h"), Some("NEG"), "p")["stats"]["sum"],
        json!(17)
    );
    let size = row(&rows, Some("include/m.h"), Some("SIZE"), "p");
    assert_unavailable(size, "unknown", TUD);
    assert_evidence(size, (0, 1, 0, 0));
    assert_eq!(
        row(&rows, Some("include/m.h"), Some("SIZE"), "q")["stats"]["sum"],
        json!(9)
    );
    // WRAP is not read in `q`.
    let wrap = row(&rows, Some("include/e.h"), Some("WRAP"), "q");
    assert_unavailable(wrap, "not_applicable", "not_applicable");
    assert_evidence(wrap, (0, 0, 0, 1));

    // Per-definition rows of the other classes.
    let rows = report(
        &db,
        &[
            "--group-by",
            "macro",
            "--metric",
            "M_EXPANSION_DEPTH,M_PARAMETER_COUNT,M_REFERENCE_COUNT",
        ],
    );
    let of = |metric: &str, name: &str, profile: &str| -> Vec<Value> {
        rows.iter()
            .filter(|r| {
                r["metric_id"] == metric
                    && r["group"]["macro"]["name"] == name
                    && r["group"]["path"] == "include/m.h"
                    && (r["group"]["build_profile_id"] == profile
                        || (profile == "-" && r["group"]["build_profile_id"].is_null()))
            })
            .cloned()
            .collect()
    };
    assert_eq!(
        of("M_EXPANSION_DEPTH", "NEG", "p")[0]["stats"]["max"],
        json!(3)
    );
    assert_eq!(
        of("M_PARAMETER_COUNT", "ADD", "-")[0]["stats"]["sum"],
        json!(2)
    );
    assert_eq!(
        of("M_REFERENCE_COUNT", "CHECK", "p")[0]["stats"]["sum"],
        json!(3)
    );
    assert_eq!(
        of("M_REFERENCE_COUNT", "CHECK", "q")[0]["stats"]["sum"],
        json!(2)
    );

    // A definition is no function: the function groups do not have its values,
    // and a metric the definitions do not have gives no macro rows.
    for (level, metric) in [
        ("function", "M_EXPANSION_TOKENS"),
        ("macro", "S_COMPLEXITY"),
    ] {
        let rows = report(&db, &["--group-by", level, "--metric", metric]);
        assert!(rows.is_empty(), "{level} {metric}: {rows:?}");
    }
}

/// 契約: ADR-031。定義の値と関数・ファイルの値の両方がある指標
/// （`M_UNRESOLVED_EXPANSION_COUNT`）は、file・directory・repositoryでは関数・ファイルの値だけを
/// 使い、定義の値は`macro`のグループにだけ出る（二重に数えない）。比率の指標は
/// 分子・分母の和から計算する（ADR-040）。
#[test]
fn definition_values_are_not_counted_with_the_file_values() {
    let tree = Fixture::new();
    let db = analyzed(&tree);
    // Four files are read in `p`, two in `q`; no definition adds to them.
    let rows = report(
        &db,
        &[
            "--group-by",
            "repository",
            "--metric",
            "M_UNRESOLVED_EXPANSION_COUNT",
        ],
    );
    let p = row(&rows, None, None, "p");
    assert_eq!(p["stats"], json!({"sum": 0, "entity_count": 4}));
    assert_evidence(p, (4, 0, 0, 0));
    let q = row(&rows, None, None, "q");
    assert_eq!(q["stats"], json!({"sum": 0, "entity_count": 2}));
    assert_evidence(q, (2, 0, 0, 2));
    // The definitions' own values are on the macro rows: 21 definitions in `p`.
    let rows = report(
        &db,
        &[
            "--group-by",
            "macro",
            "--metric",
            "M_UNRESOLVED_EXPANSION_COUNT",
        ],
    );
    assert_eq!(rows.len(), 42);
    assert_eq!(
        row(&rows, Some("include/m.h"), Some("CHECK"), "p")["stats"]["entity_count"],
        json!(1)
    );

    // A ratio is recomputed from the sums of the counts (ADR-040, README): in `q`
    // the definitions with a ratio are ONE 1/1, CHECK 16/10 and SIZE 9/1, so
    // (1+16+9)/(1+10+1) = 26/12 over 3 values (the mean of the ratios would be
    // 3.87). The other 18 of the 21 definitions have none or are not in `q`.
    let ratios = report(
        &db,
        &[
            "--group-by",
            "repository",
            "--metric",
            "M_SOURCE_EXPANSION_RATIO",
        ],
    );
    let q = row(&ratios, None, None, "q");
    assert_eq!(q["stats"], json!({"ratio": 26.0 / 12.0, "entity_count": 3}));
    assert_evidence(q, (3, 0, 0, 18));
    assert_eq!(
        (
            &q["evidence"]["numerator_sum"],
            &q["evidence"]["denominator_sum"]
        ),
        (&json!(26), &json!(12))
    );
    // In `e.h`, `p`: TEST 7/4 and WRAP 9/4; NOTHING and LAST have no ratio.
    let by_file = report(
        &db,
        &["--group-by", "file", "--metric", "M_SOURCE_EXPANSION_RATIO"],
    );
    let header = row(&by_file, Some("include/e.h"), None, "p");
    assert_eq!(header["stats"], json!({"ratio": 2.0, "entity_count": 2}));
    assert_eq!(header["evidence"]["numerator_sum"], 16);
    assert_eq!(header["evidence"]["denominator_sum"], 8);
    // CHECK's trace coverage, per definition: 3/3 in `p`, 2/2 in `q`.
    let coverage = report(
        &db,
        &["--group-by", "macro", "--metric", "MACRO_TRACE_COVERAGE"],
    );
    for (profile, counts) in [("p", 3), ("q", 2)] {
        let check = row(&coverage, Some("include/m.h"), Some("CHECK"), profile);
        assert_eq!(check["stats"]["ratio"], json!(1.0), "{profile}");
        assert_eq!(check["evidence"]["numerator_sum"], counts, "{profile}");
        assert_eq!(check["evidence"]["denominator_sum"], counts, "{profile}");
    }
}

/// 契約: ADR-031は`--worst-profile`をADR-021と同じ規則にする。ある構成で値がunavailable
/// なら、そのグループのworst profileもunavailable。読まれない構成の行（対象集合が空）は
/// 比べない。
#[test]
fn worst_profile_follows_the_group_rules() {
    let tree = Fixture::new();
    let db = analyzed(&tree);
    let rows = report(
        &db,
        &[
            "--group-by",
            "file",
            "--metric",
            "M_EXPANSION_TOKENS",
            "--stats",
            "sum",
            "--worst-profile",
        ],
    );
    // e.h is read in `p` only: `p` is the worst profile, with the sum 16.
    let e = row(&rows, Some("include/e.h"), None, "q");
    let worst = &e["worst_profile"][0];
    assert_eq!(worst["stat"], "sum");
    assert_eq!(worst["value"], json!(16));
    assert_eq!(worst["build_profile_id"], "p");
    // m.h: `p` has no sum (unknown), so the group has no worst profile either.
    let m = row(&rows, Some("include/m.h"), None, "q");
    let worst = &m["worst_profile"][0];
    assert!(worst["value"].is_null());
    assert_eq!(worst["availability"], "unknown");
    assert_eq!(worst["unavailable_reason"], TUD);
}
