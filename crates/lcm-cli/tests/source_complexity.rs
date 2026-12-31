#[path = "support/capture_fixture.rs"]
mod capture_fixture;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/c/source_complexity")
}

fn analyze(root: &Path, paths: &[&str]) -> Value {
    let cache_tree = capture_fixture::Fixture::new();
    let output = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .current_dir(root)
        .args(["analyze", "--cache-dir", cache_tree.0.to_str().unwrap()])
        .args(paths)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(envelope["lcm_output_version"], 1);
    assert_eq!(envelope["result"]["snapshot_schema_version"], 46);
    assert_eq!(envelope["error"], Value::Null);
    envelope
}

fn metric<'a>(entity: &'a Value, id: &str) -> &'a Value {
    let mut matching = entity["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|value| value["metric_id"] == id);
    let found = matching.next().expect("missing metric");
    assert!(matching.next().is_none(), "duplicate {id}");
    found
}

fn assert_s(function: &Value, value: Value, reason: Option<&str>) {
    assert_eq!(
        *metric(function, "S_COMPLEXITY"),
        json!({
            "metric_id": "S_COMPLEXITY", "scope": "S", "entity_kind": "function",
            "entity_id": function["id"], "build_profile_id": null, "value": value,
            "formula_version": "LCM-BC-v1", "unavailable_reason": reason,
            "availability": if reason.is_some() { "unknown" } else { "available" },
        })
    );
}

/// ADR-001/004: hand-derived formula terms in the existing core fixtures.
#[test]
fn exact_source_complexity_has_the_full_public_value_record() {
    let envelope = analyze(&fixtures(), &["choices.c", "formula.c"]);
    assert_eq!(envelope["status"], "complete");
    assert_eq!(envelope["diagnostics"], json!([]));
    let files = &envelope["result"]["files"];
    let update = &files[0]["functions"][0];
    assert_eq!(update["name"], "update");
    assert_s(update, json!(4), None);
    assert_eq!(metric(&files[0], "P_COMPLEXITY")["value"], 2);
    let all = &files[1]["functions"][0];
    assert_eq!(all["name"], "all");
    assert_s(all, json!(10), None);
}

/// ADR-006: unsuccessful S measurements are local, not failed function records.
#[test]
fn unproven_source_is_partial_without_erasing_independent_values() {
    let envelope = analyze(&fixtures(), &["unknown.c", "choices.c"]);
    assert_eq!(envelope["status"], "partial");
    let files = &envelope["result"]["files"];
    let affected = &files[0];
    assert_eq!(affected["analysis_status"], "partial");
    assert_eq!(files[1]["analysis_status"], "complete");
    assert_s(&files[1]["functions"][0], json!(4), None);
    assert_eq!(metric(affected, "LOC")["value"], 36);
    assert_eq!(metric(affected, "P_COMPLEXITY")["value"], 5);
    let functions = affected["functions"].as_array().unwrap();
    assert_eq!(functions.len(), 9);
    let warnings = envelope["diagnostics"].as_array().unwrap();
    assert_eq!(warnings.len(), 5);
    let mut warned = 0;
    for (i, (name, start, end, at)) in [
        ("varying_while", [1, 1], [7, 1], Some([6, 5])),
        // ADR-018: `case` outside a `switch` is a combination of arms that
        // cannot exist, so S is the two arms read together (README).
        ("varying_case", [9, 1], [19, 1], None),
        ("varying_and", [21, 1], [29, 1], Some([27, 5])),
        // ADR-018: a typedef-name declaration is an opaque run.
        ("typedef_decl", [31, 1], [31, 42], None),
        ("typedef_cast", [32, 1], [32, 57], Some([32, 38])),
        ("statement_expr", [33, 1], [33, 58], Some([33, 37])),
        ("complex_declarator", [34, 1], [34, 60], None),
        ("incomplete_do", [35, 1], [35, 37], Some([35, 37])),
    ]
    .into_iter()
    .enumerate()
    {
        let function = &functions[i];
        assert_eq!(function["name"], name);
        assert_eq!(function["source_range"], json!({"start":start,"end":end}));
        assert_eq!(
            metric(function, "FUNCTION_LOC")["value"],
            end[0] - start[0] + 1
        );
        assert_eq!(
            metric(function, "FUNCTION_LOC")["availability"],
            "available"
        );
        let Some(at) = at else {
            assert_s(
                function,
                json!(if name == "varying_case" { 3 } else { 2 }),
                None,
            );
            continue;
        };
        assert_s(function, Value::Null, Some("unproven_source_structure"));
        let warning = &warnings[warned];
        warned += 1;
        assert_eq!(warning["severity"], "warning");
        assert_eq!(warning["path"], "unknown.c");
        assert_eq!(warning["source_range"]["start"], json!(at));
        assert_eq!(
            warning["code"],
            if i < 3 {
                "source_complexity_varying_role"
            } else {
                "source_complexity_unproven_syntax"
            }
        );
    }
    assert_eq!(functions[8]["name"], "kept");
    assert_s(&functions[8], json!(1), None);
}

/// Generate the same boundary cases as the native scanner test without
/// checking in a line containing over 32K characters of parentheses.
#[test]
fn source_budgets_have_distinct_located_warnings_and_keep_following_functions() {
    struct TempDir(PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let dir = std::env::temp_dir().join(format!("lcm-source-budgets-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let dir = TempDir(dir);
    let mut text = String::from("void choice(int x) {\n");
    for _ in 0..7 {
        text.push_str("#if A\nif (x) {\n#else\nswitch (x) {\n#endif\n");
    }
    text.push_str("if (x) ;\n");
    text.push_str(&"}\n".repeat(8));
    text.push_str("void kept(void) {}\n");
    std::fs::write(dir.0.join("states.c"), text).unwrap();
    let text = format!(
        "int groups(void) {{ return {}1{}; }}\nvoid kept(void) {{}}\n",
        "(".repeat(16383),
        ")".repeat(16383)
    );
    std::fs::write(dir.0.join("frames.c"), text).unwrap();
    let envelope = analyze(&dir.0, &["states.c", "frames.c"]);
    assert_eq!(envelope["status"], "partial");
    let warnings = envelope["diagnostics"].as_array().unwrap();
    assert_eq!(warnings.len(), 2);
    for (i, (file, code, pos, loc, p)) in [
        ("states.c", "source_complexity_state_limit", [36, 1], 45, 8),
        (
            "frames.c",
            "source_complexity_frame_limit",
            [1, 16409],
            1,
            1,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let result = &envelope["result"]["files"][i];
        assert_eq!(result["analysis_status"], "partial");
        assert_eq!(metric(result, "P_COMPLEXITY")["value"], p);
        let functions = result["functions"].as_array().unwrap();
        assert_eq!(functions.len(), 2);
        assert_s(&functions[0], Value::Null, Some("analysis_limit_exceeded"));
        assert_eq!(metric(&functions[0], "FUNCTION_LOC")["value"], loc);
        assert_eq!(functions[1]["name"], "kept");
        assert_s(&functions[1], json!(1), None);
        assert_eq!(warnings[i]["code"], code);
        assert_eq!(warnings[i]["path"], file);
        assert_eq!(warnings[i]["severity"], "warning");
        assert_eq!(warnings[i]["source_range"]["start"], json!(pos));
    }
}
