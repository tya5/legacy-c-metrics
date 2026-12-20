#[path = "../tests/support/capture_fixture.rs"]
mod capture_fixture;

use std::fs;

use serde_json::{Value, json};

use super::{Engine, project_source};
use capture_fixture::Fixture;

/// ADR-001/004/006: the display name keys S/P, not the input mechanism.
/// Expected physical ranges, IDs and warning are from the pre-refactor CLI
/// for these BOM + CRLF bytes, with no newline following the last directive.
#[test]
fn v2_and_fixed_v3_share_the_source_projection() {
    const DISPLAY: &str = "proj/arms.c";
    let bytes = b"\xef\xbb\xbf#if FLAG\r\nint both(void) { if (1) return 1; return 0; }\r\n\
                  #else\r\nint both(void) { __extension__ (0); return 0; }\r\n#endif";
    let tree = Fixture::new();
    let file = tree.write(DISPLAY, bytes);
    let engine = Engine::load().unwrap();
    let from_path = engine.analyze_source_only(&file).unwrap();
    let fixed = fs::read(&file).unwrap();
    assert_eq!(fixed, bytes);
    fs::rename(
        tree.write("replacement.c", b"int unrelated(void) { return 9; }"),
        &file,
    )
    .unwrap();
    let from_snapshot = engine
        .analyze_source_snapshot(std::str::from_utf8(&fixed).unwrap())
        .unwrap();
    assert_ne!(
        engine.analyze_source_only(&file).unwrap().input_hash,
        from_snapshot.input_hash
    );

    let project = |source| {
        let (file, diagnostics) = project_source(DISPLAY.into(), source).unwrap();
        (json!(file), json!(diagnostics))
    };
    let projected = project(from_snapshot);
    assert_eq!(projected, project(from_path));
    let (file, diagnostics) = projected;
    assert_eq!(file["path"], DISPLAY);
    assert_eq!(file["analysis_status"], "partial");
    assert_eq!(
        file["input_hash"],
        "sha256:fdf0dde420b713e7f0bc7c7cdb3db129a2f3f17ba26809dd7c8aea075379ff3f"
    );
    let functions = file["functions"].as_array().unwrap();
    assert_eq!(functions.len(), 2);
    for (function, start, end, id) in [
        (
            &functions[0],
            [2, 1],
            [2, 45],
            r#"["proj/arms.c",[2,1],"int both ( void )",[[1,4]]]"#,
        ),
        (
            &functions[1],
            [4, 1],
            [4, 47],
            r#"["proj/arms.c",[4,1],"int both ( void )",[[3,1]]]"#,
        ),
    ] {
        assert_eq!(function["id"], id);
        assert_eq!(
            function["source_range"],
            json!({"start": start, "end": end})
        );
        assert_eq!(function["values"][0]["metric_id"], "FUNCTION_LOC");
        assert_eq!(function["values"][0]["value"], 1);
        assert_eq!(function["values"][1]["metric_id"], "S_COMPLEXITY");
        assert_eq!(function["values"][1]["formula_version"], "LCM-BC-v1");
    }
    assert_eq!(functions[0]["values"][1]["value"], 2);
    let unknown = &functions[1]["values"][1];
    assert_eq!(unknown["value"], Value::Null);
    assert_eq!(unknown["availability"], "unknown");
    assert_eq!(unknown["unavailable_reason"], "unproven_source_structure");
    let p_values: Vec<_> = file["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["scope"] == "P")
        .map(|m| json!([m["metric_id"], m["value"]]))
        .collect();
    assert_eq!(
        p_values,
        json!([
            ["PP_BRANCH_COUNT", 1],
            ["PP_ELIF_COUNT", 0],
            ["PP_DEPTH", 1],
            ["P_COMPLEXITY", 2]
        ])
        .as_array()
        .unwrap()
        .as_slice()
    );
    assert_eq!(
        diagnostics,
        json!([{
            "severity": "warning",
            "code": "source_complexity_unproven_syntax",
            "message": "Cannot prove S_COMPLEXITY for this function's source syntax",
            "path": DISPLAY,
            "source_range": {"start": [4, 18], "end": [4, 30]}
        }])
    );
}
