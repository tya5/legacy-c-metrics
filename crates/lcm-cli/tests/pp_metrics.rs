use std::path::PathBuf;
use std::process::Command;

use serde_json::{Value, json};

fn analyze(paths: &[&str]) -> Value {
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/c");
    let output = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .current_dir(fixtures)
        .arg("analyze")
        .args(paths)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

fn check_values(file: &Value, counts: [Result<i64, &str>; 4]) {
    let actual = file["values"].as_array().unwrap();
    for ((id, formula), count) in [
        ("PP_BRANCH_COUNT", "PP_BRANCH_COUNT/v1"),
        ("PP_ELIF_COUNT", "PP_ELIF_COUNT/v1"),
        ("PP_DEPTH", "PP_DEPTH/v1"),
        ("P_COMPLEXITY", "LCM-PC-v1"),
    ]
    .into_iter()
    .zip(counts)
    {
        let (value, availability, reason) = match count {
            Ok(n) => (Some(n), "available", None),
            Err(reason) => (None, "unknown", Some(reason)),
        };
        assert_eq!(actual.iter().filter(|v| v["metric_id"] == id).count(), 1);
        assert_eq!(
            actual.iter().find(|v| v["metric_id"] == id).unwrap(),
            &json!({
                "metric_id": id, "scope": "P", "entity_kind": "file", "entity_id": file["path"],
                "build_profile_id": null, "value": value, "formula_version": formula,
                "availability": availability, "unavailable_reason": reason
            }),
            "{}: {id}",
            file["path"]
        );
    }
}

/// ADR-001/004/006: count written conditional tokens once, not selected arms or
/// expansion tokens; a logical CRLF continuation is not a directive boundary.
#[test]
fn counts_written_directives_in_all_arms() {
    let crlf = include_bytes!("../../../tests/fixtures/c/pp/conditional_crlf.c");
    assert!(crlf.windows(3).any(|bytes| bytes == b"\\\r\n"));
    assert!(
        crlf.split_inclusive(|&b| b == b'\n')
            .all(|line| line.ends_with(b"\r\n"))
    );
    let cases = [
        ("pp/conditional_crlf.c", [3, 1, 2, 7]),
        ("lines/empty.c", [0, 0, 0, 1]),
        ("functions/ordinary.c", [0, 0, 0, 1]),
        ("pp/pragma.c", [0, 0, 0, 1]),
        ("pp/macro.c", [1, 0, 1, 2]),
        ("pp/not_validated.c", [2, 1, 1, 5]),
    ];
    let paths: Vec<_> = cases.iter().map(|(path, _)| *path).collect();
    let envelope = analyze(&paths);
    assert_eq!(envelope["status"], "complete");
    assert_eq!(envelope["diagnostics"], json!([]));
    let files = envelope["result"]["files"].as_array().unwrap();
    assert_eq!(files.len(), cases.len());
    for (file, (path, counts)) in files.iter().zip(cases) {
        assert_eq!(file["path"], path);
        assert_eq!(file["analysis_status"], "complete");
        check_values(file, counts.map(Ok));
    }
}

/// FR-035 and #13: invalid structure and missing operands invalidate only
/// the affected values, preserving warning positions and independent results.
#[test]
fn unavailable_metrics_preserve_counts_and_diagnostic_causes() {
    let malformed = Err("ambiguous_source_range");
    let unsupported = Err("unsupported_language_extension");
    let cases = [
        ("pp/orphan_elif.c", [Ok(0), Ok(1), malformed, malformed], 1),
        (
            "pp/orphan_else_endif.c",
            [Ok(0), Ok(0), malformed, malformed],
            2,
        ),
        ("pp/arm_order.c", [Ok(1), Ok(1), malformed, malformed], 5),
        ("pp/unclosed.c", [Ok(1), Ok(0), malformed, malformed], 2),
        ("pp/missing_operands.c", [Ok(3), Ok(1), Ok(1), malformed], 7),
        (
            "pp/unsupported_arms.c",
            [Ok(1), Ok(0), unsupported, unsupported],
            4,
        ),
        (
            "pp/mixed_structure.c",
            [Ok(1), Ok(0), malformed, malformed],
            4,
        ),
        (
            "pp/mixed_operand.c",
            [Ok(1), Ok(0), unsupported, malformed],
            3,
        ),
        ("lines/empty.c", [Ok(0), Ok(0), Ok(0), Ok(1)], 0),
    ];
    let paths: Vec<_> = cases.iter().map(|(path, _, _)| *path).collect();
    let envelope = analyze(&paths);
    assert_eq!(envelope["status"], "partial");
    assert!(envelope["error"].is_null());
    let files = envelope["result"]["files"].as_array().unwrap();
    assert_eq!(files.len(), cases.len());
    for (file, (path, counts, loc)) in files.iter().zip(cases) {
        assert_eq!(file["path"], path);
        assert_eq!(
            file["analysis_status"],
            if counts.iter().any(Result::is_err) {
                "partial"
            } else {
                "complete"
            }
        );
        check_values(file, counts);
        let line_values = file["values"].as_array().unwrap().iter().filter(|v| {
            ["LOC", "BLOC", "CLOC", "SLOC"].contains(&v["metric_id"].as_str().unwrap())
        });
        assert_eq!(line_values.clone().count(), 4);
        for value in line_values {
            assert_eq!(value["availability"], "available");
            if value["metric_id"] == "LOC" {
                assert_eq!(value["value"], loc);
            }
        }
    }
    let kept = &files[3]["functions"][0];
    assert_eq!(kept["name"], "kept");
    assert_eq!(kept["values"][0]["value"], 1);

    let actual = envelope["diagnostics"].as_array().unwrap();
    let expected = [
        ("pp/orphan_elif.c", false, [1, 1], [1, 7]),
        ("pp/orphan_else_endif.c", false, [1, 1], [1, 5]),
        ("pp/orphan_else_endif.c", false, [2, 1], [2, 6]),
        ("pp/arm_order.c", false, [3, 1], [3, 5]),
        ("pp/arm_order.c", false, [4, 1], [4, 7]),
        ("pp/unclosed.c", false, [1, 1], [2, 28]),
        ("pp/missing_operands.c", false, [1, 1], [1, 3]),
        ("pp/missing_operands.c", false, [2, 1], [2, 5]),
        ("pp/missing_operands.c", false, [4, 1], [4, 10]),
        ("pp/missing_operands.c", false, [6, 1], [6, 7]),
        ("pp/unsupported_arms.c", true, [2, 1], [2, 10]),
        ("pp/unsupported_arms.c", true, [3, 1], [3, 11]),
        ("pp/mixed_structure.c", false, [1, 1], [1, 6]),
        ("pp/mixed_structure.c", true, [3, 1], [3, 10]),
        ("pp/mixed_operand.c", false, [1, 1], [1, 3]),
        ("pp/mixed_operand.c", true, [2, 1], [2, 11]),
    ];
    assert_eq!(actual.len(), expected.len(), "{actual:?}");
    for (warning, (path, extension, start, end)) in actual.iter().zip(expected) {
        assert_eq!(warning["path"], path);
        assert_eq!(warning["severity"], "warning");
        assert_eq!(
            warning["code"],
            if extension {
                "unsupported_pp_conditional"
            } else {
                "malformed_pp_conditional"
            }
        );
        assert_eq!(
            warning["source_range"],
            json!({"start":start,"end":end}),
            "{warning:?}"
        );
    }
}
