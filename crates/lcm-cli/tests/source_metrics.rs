//! Source-only function and file metrics through `lcm analyze`. Every expected
//! value is derived by hand in `tests/fixtures/c/source_metrics/README.md`.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/c")
}

fn analyze(paths: &[String]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .current_dir(fixtures())
        .arg("analyze")
        .args(paths)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(envelope["result"]["snapshot_schema_version"], 6);
    envelope
}

#[derive(Clone, Copy)]
enum Expect {
    Int(i64),
    Real(f64),
    /// Empty set or zero denominator: `null`, `not_applicable` (ADR-004).
    NotApplicable,
    /// Unproven input (ADR-006): `null`, `unknown` with this reason.
    Unknown(&'static str),
}
use Expect::{Int, NotApplicable, Real, Unknown};

fn assert_value(entity: &Value, id: &str, expect: Expect) -> Value {
    let mut matching = entity["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|value| value["metric_id"] == id);
    let value = matching.next().unwrap_or_else(|| panic!("missing {id}"));
    assert!(matching.next().is_none(), "duplicate {id}");
    let (number, availability, reason) = match expect {
        Int(n) => (json!(n), "available", Value::Null),
        Real(x) => (json!(x), "available", Value::Null),
        NotApplicable => (Value::Null, "not_applicable", json!("not_applicable")),
        Unknown(reason) => (Value::Null, "unknown", json!(reason)),
    };
    let actual = (
        &value["value"],
        &value["availability"],
        &value["unavailable_reason"],
    );
    assert_eq!(
        actual,
        (&number, &json!(availability), &reason),
        "{} {id}",
        entity["name"]
            .as_str()
            .unwrap_or(&entity["path"].to_string())
    );
    value.clone()
}

/// FUNCTION_LOC, S_COMPLEXITY, S_BRANCH_COUNT, S_LOOP_COUNT, S_CONDITION_COUNT,
/// NESTING_DEPTH, RETURN_COUNT, PARAMETER_COUNT.
const FUNCTION_METRICS: [&str; 8] = [
    "FUNCTION_LOC",
    "S_COMPLEXITY",
    "S_BRANCH_COUNT",
    "S_LOOP_COUNT",
    "S_CONDITION_COUNT",
    "NESTING_DEPTH",
    "RETURN_COUNT",
    "PARAMETER_COUNT",
];

/// loc, s, branches, loops, conditions, nesting, returns, parameters.
fn known(row: [i64; 8]) -> [Expect; 8] {
    row.map(Int)
}

struct Case {
    path: &'static str,
    functions: Vec<(&'static str, [Expect; 8])>,
    /// FUNCTION_COUNT, S_TOTAL, S_MAX, S_AVERAGE, MAX_FUNCTION_LOC, AVG_FUNCTION_LOC.
    file: [Expect; 6],
    /// PP_DIRECTIVE_DENSITY with its numerator and denominator.
    density: (Expect, i64, i64),
}

fn cases() -> Vec<Case> {
    let unproven = Unknown("unproven_source_structure");
    let unknown_function = |loc, parameters| {
        [
            Int(loc),
            unproven,
            unproven,
            unproven,
            unproven,
            unproven,
            unproven,
            Int(parameters),
        ]
    };
    vec![
        // README: control.c
        Case {
            path: "source_metrics/control.c",
            functions: vec![
                ("nest", known([23, 9, 5, 3, 0, 3, 2, 2])),
                ("elseif_chain", known([3, 4, 3, 0, 0, 1, 4, 1])),
                ("else_block", known([4, 3, 2, 0, 0, 2, 3, 1])),
                ("flat", known([1, 1, 0, 0, 0, 0, 0, 0])),
            ],
            file: [Int(4), Int(17), Int(9), Real(4.25), Int(23), Real(7.75)],
            density: (Real(0.0), 0, 31),
        },
        // README: conditions.c
        Case {
            path: "source_metrics/conditions.c",
            functions: vec![
                ("cond", known([9, 10, 3, 1, 5, 1, 2, 3])),
                ("sw", known([7, 4, 3, 0, 0, 1, 2, 1])),
            ],
            file: [Int(2), Int(14), Int(10), Real(7.0), Int(9), Real(8.0)],
            density: (Real(0.0), 0, 16),
        },
        // README: params.c
        Case {
            path: "source_metrics/params.c",
            functions: [
                ("p_void", 0),
                ("p_empty", 0),
                ("p_named", 2),
                ("p_unnamed", 2),
                ("p_variadic", 1),
                ("p_fnptr", 2),
                ("p_array", 2),
            ]
            .map(|(name, parameters)| (name, known([1, 1, 0, 0, 0, 0, 1, parameters])))
            .to_vec(),
            file: [Int(7), Int(7), Int(1), Real(1.0), Int(1), Real(1.0)],
            density: (Real(0.0), 0, 7),
        },
        // README: arms.c (ADR-001: all arms counted, nesting is the maximum)
        Case {
            path: "source_metrics/arms.c",
            functions: vec![("arms", known([15, 7, 4, 2, 0, 3, 2, 2]))],
            file: [Int(1), Int(7), Int(7), Real(7.0), Int(15), Real(15.0)],
            density: (Real(0.2), 3, 15),
        },
        // README: zero_functions.c
        Case {
            path: "source_metrics/zero_functions.c",
            functions: vec![],
            file: [
                Int(0),
                Int(0),
                NotApplicable,
                NotApplicable,
                NotApplicable,
                NotApplicable,
            ],
            density: (Real(0.5), 2, 4),
        },
        // README: comment_only.c
        Case {
            path: "source_metrics/comment_only.c",
            functions: vec![],
            file: [
                Int(0),
                Int(0),
                NotApplicable,
                NotApplicable,
                NotApplicable,
                NotApplicable,
            ],
            density: (NotApplicable, 0, 0),
        },
        // README: unknown propagation; FUNCTION_LOC 7, 11, 9, 1 x 6.
        Case {
            path: "source_complexity/unknown.c",
            functions: vec![
                ("varying_while", unknown_function(7, 1)),
                ("varying_case", unknown_function(11, 1)),
                ("varying_and", unknown_function(9, 1)),
                ("typedef_decl", known([1, 2, 0, 0, 1, 0, 0, 1])),
                ("typedef_cast", unknown_function(1, 0)),
                ("statement_expr", unknown_function(1, 1)),
                ("complex_declarator", known([1, 2, 0, 0, 1, 0, 0, 1])),
                ("incomplete_do", unknown_function(1, 1)),
                ("kept", known([1, 1, 0, 0, 0, 0, 0, 0])),
            ],
            file: [
                Int(9),
                unproven,
                unproven,
                unproven,
                Int(11),
                Real(33.0 / 9.0),
            ],
            density: (Real(10.0 / 33.0), 10, 33),
        },
    ]
}

/// metric-catalog §3-§6 rows, ADR-001/004/006: one table owns the values.
#[test]
fn source_metric_values_match_the_hand_derivation() {
    let cases = cases();
    let paths: Vec<_> = cases.iter().map(|case| case.path.to_string()).collect();
    let envelope = analyze(&paths);
    let files = envelope["result"]["files"].as_array().unwrap();
    assert_eq!(files.len(), cases.len());
    for (file, case) in files.iter().zip(&cases) {
        assert_eq!(file["path"], case.path);
        let aggregates = [
            "FUNCTION_COUNT",
            "S_TOTAL",
            "S_MAX",
            "S_AVERAGE",
            "MAX_FUNCTION_LOC",
            "AVG_FUNCTION_LOC",
        ];
        for (id, expect) in aggregates.into_iter().zip(case.file) {
            assert_value(file, id, expect);
        }
        let density = assert_value(file, "PP_DIRECTIVE_DENSITY", case.density.0);
        assert_eq!(density["numerator"], case.density.1, "{}", case.path);
        assert_eq!(density["denominator"], case.density.2, "{}", case.path);
        assert_eq!(density["scope"], "P");

        let functions = file["functions"].as_array().unwrap();
        assert_eq!(functions.len(), case.functions.len(), "{}", case.path);
        for (function, (name, row)) in functions.iter().zip(&case.functions) {
            assert_eq!(function["name"], *name);
            let ids: Vec<_> = function["values"]
                .as_array()
                .unwrap()
                .iter()
                .map(|value| value["metric_id"].as_str().unwrap())
                .collect();
            // The function-level P values follow the S values (their numbers are
            // owned by function_p_metrics.rs).
            let (s_ids, p_ids) = ids.split_at(FUNCTION_METRICS.len());
            assert_eq!(s_ids, FUNCTION_METRICS, "{name}");
            assert_eq!(
                p_ids,
                [
                    "PP_BRANCH_COUNT",
                    "PP_ELIF_COUNT",
                    "PP_DEPTH",
                    "P_COMPLEXITY"
                ],
                "{name}"
            );
            for (id, expect) in FUNCTION_METRICS.into_iter().zip(*row) {
                let value = assert_value(function, id, expect);
                assert_eq!(value["scope"], "S");
                assert_eq!(value["entity_kind"], "function");
                assert_eq!(value["entity_id"], function["id"]);
                assert!(value.get("numerator").is_none());
            }
        }
    }
}

fn c_files(dir: &Path, root: &Path, out: &mut Vec<String>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            // profile/ holds multi-file build inputs, not source-only subjects.
            if path.file_name().unwrap() != "profile" {
                c_files(&path, root, out);
            }
        } else if path.extension().is_some_and(|ext| ext == "c") {
            let relative = path.strip_prefix(root).unwrap();
            out.push(relative.to_str().unwrap().replace('\\', "/"));
        }
    }
}

/// ADR-004: S_COMPLEXITY = 1 + S_BRANCH_COUNT + S_LOOP_COUNT + S_CONDITION_COUNT
/// for every function of every source-only fixture where all four are known.
#[test]
fn complexity_partition_holds_for_every_fixture_function() {
    let root = fixtures();
    let mut paths = Vec::new();
    c_files(&root, &root, &mut paths);
    let envelope = analyze(&paths);
    let mut checked = 0;
    for file in envelope["result"]["files"].as_array().unwrap() {
        for function in file["functions"].as_array().unwrap() {
            let value = |id| {
                let record = function["values"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|value| value["metric_id"] == id)
                    .unwrap();
                record["value"].as_i64()
            };
            if let (Some(s), Some(b), Some(l), Some(c)) = (
                value("S_COMPLEXITY"),
                value("S_BRANCH_COUNT"),
                value("S_LOOP_COUNT"),
                value("S_CONDITION_COUNT"),
            ) {
                assert_eq!(s, 1 + b + l + c, "{} {}", file["path"], function["name"]);
                checked += 1;
            }
        }
    }
    assert!(checked >= 30, "only {checked} functions were checked");
}
