use std::path::PathBuf;
use std::process::Command;

use serde_json::{Value, json};

fn analyze(paths: &[&str]) -> Value {
    let fixtures =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/c/functions");
    let output = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .current_dir(fixtures)
        .arg("analyze")
        .args(paths)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

fn functions(file: &Value) -> &[Value] {
    file["functions"].as_array().unwrap()
}

fn function_metric<'a>(record: &'a Value, id: &str) -> &'a Value {
    let mut matching = record["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|value| value["metric_id"] == id);
    let value = matching.next().expect("missing function metric");
    assert!(matching.next().is_none(), "duplicate {id}");
    value
}

/// ADR-004: start at the declaration, not the name; close inclusively; ignore non-definitions.
#[test]
fn function_records_match_physical_ranges() {
    let envelope = analyze(&["ordinary.c"]);
    assert_eq!(envelope["status"], "complete");
    let records = functions(&envelope["result"]["files"][0]);
    let expected = [
        ("plain", [6, 3], [11, 3], 6),
        ("typed", [12, 1], [12, 27], 1),
        ("empty", [13, 1], [13, 32], 1),
        ("physical", [15, 1], [15, 32], 1),
    ];
    assert_eq!(records.len(), expected.len());
    for (record, (name, start, end, loc)) in records.iter().zip(expected) {
        assert_eq!(record["name"], name);
        assert_eq!(record["source_range"], json!({"start": start, "end": end}));
        assert_eq!(
            *function_metric(record, "FUNCTION_LOC"),
            json!({
                "metric_id": "FUNCTION_LOC", "value": loc, "availability": "available",
                "unavailable_reason": null, "build_profile_id": null, "formula_version": "FUNCTION_LOC/v1",
                "entity_id": record["id"], "entity_kind": "function", "scope": "S"
            })
        );
    }
}

/// ADR-001: do not select arms or merge identical names; common body remains one function.
#[test]
fn choice_arms_have_distinct_stable_ids() {
    let envelope = analyze(&["arms.c", "shared_inner_close.c"]);
    assert_eq!(envelope["status"], "complete");
    let records = functions(&envelope["result"]["files"][0]);
    assert_eq!(records.len(), 6);
    let expected = [
        ("same", 5, 5, 1),
        ("same", 7, 7, 1),
        ("same", 9, 9, 1),
        ("common", 11, 17, 7),
        ("nested", 20, 20, 1),
        ("nested", 22, 22, 1),
    ];
    for (record, (name, start, end, loc)) in records.iter().zip(expected) {
        assert_eq!(record["name"], name);
        assert_eq!(record["source_range"]["start"], json!([start, 1]));
        assert_eq!(record["source_range"]["end"][0], end);
        assert_eq!(function_metric(record, "FUNCTION_LOC")["value"], loc);
    }
    let ids = records
        .iter()
        .map(|f| f["id"].as_str().unwrap())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(ids.len(), 6);
    let shared = &envelope["result"]["files"][1];
    assert_eq!(shared["analysis_status"], "complete");
    assert_eq!(functions(shared).len(), 1);
    let demo = &functions(shared)[0];
    assert_eq!(demo["name"], "demo");
    assert_eq!(
        demo["source_range"],
        json!({"start": [1, 1], "end": [10, 1]})
    );
    assert_eq!(function_metric(demo, "FUNCTION_LOC")["value"], 10);
    assert_eq!(envelope, analyze(&["arms.c", "shared_inner_close.c"]));
}

/// ADR-006, FR-035 and issue #12: partial ranges do not erase independent results.
#[test]
fn partial_results_preserve_independent_functions_and_files() {
    let envelope = analyze(&[
        "ambiguous.c",
        "ordinary.c",
        "unsupported.c",
        "macro_boundary.c",
    ]);
    assert_eq!(envelope["status"], "partial");
    assert!(envelope["error"].is_null());
    let files = envelope["result"]["files"].as_array().unwrap();
    for (file, status, names) in [
        (
            &files[0],
            "partial",
            &[
                "different_end",
                "different_end",
                "independent",
                "different_start",
                "different_start",
                "second",
                "third",
                "implicit_alternative",
            ][..],
        ),
        (
            &files[1],
            "complete",
            &["plain", "typed", "empty", "physical"][..],
        ),
        (
            &files[2],
            "partial",
            &["attributed", "old", "unknown", "independent"][..],
        ),
        (&files[3], "partial", &["kept"][..]),
    ] {
        assert_eq!(file["analysis_status"], status);
        let actual: Vec<&str> = functions(file)
            .iter()
            .map(|f| f["name"].as_str().unwrap())
            .collect();
        assert_eq!(actual, names);
    }
    let counts: Vec<_> = files[0]["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| ["LOC", "BLOC", "CLOC", "SLOC"].contains(&v["metric_id"].as_str().unwrap()))
        .map(|v| {
            (
                v["metric_id"].as_str().unwrap(),
                v["value"].as_i64().unwrap(),
                v["availability"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        counts,
        [
            ("LOC", 29, "available"),
            ("BLOC", 29, "available"),
            ("CLOC", 0, "available"),
            ("SLOC", 29, "available")
        ]
    );
    let diagnostics = envelope["diagnostics"].as_array().unwrap();
    // ADR-025 R2: only the split parameter list (16-22) and the arm that a
    // block left open (26) stay ambiguous in ambiguous.c.
    assert_eq!(
        diagnostics
            .iter()
            .filter(|d| d["path"] == "ambiguous.c" && d["code"] == "ambiguous_source_range")
            .count(),
        2,
        "{diagnostics:?}"
    );
    for (path, code, start_line, end_line) in [
        ("ambiguous.c", "ambiguous_source_range", 16, 22),
        ("ambiguous.c", "ambiguous_source_range", 26, 26),
        (
            "unsupported.c",
            "unsupported_source_function_declarator",
            5,
            5,
        ),
        (
            "unsupported.c",
            "unsupported_source_function_declarator",
            7,
            7,
        ),
        ("macro_boundary.c", "ambiguous_source_range", 5, 5),
        ("macro_boundary.c", "ambiguous_source_range", 6, 8),
    ] {
        assert!(
            diagnostics.iter().any(|d| d["severity"] == "warning"
                && d["path"] == path
                && d["code"] == code
                && d["source_range"]["start"][0] == start_line
                && d["source_range"]["end"][0] == end_line),
            "missing {path}:{start_line}–{end_line}: {diagnostics:?}"
        );
    }
}

/// Name, first and last line, and the condition path of the ID.
type Function = (&'static str, i64, i64, Value);

/// ADR-025 R2: a function is a (`{`, `}`) pair. Combinations of arms whose
/// braces cannot pair are dropped; an arm that only they enter is ambiguous,
/// and nothing else is lost. The ID's condition path is the `}`'s.
#[test]
fn braces_pair_across_arms_and_only_unentered_arms_are_ambiguous() {
    let envelope = analyze(&[
        "pairs_do_while.c",
        "pairs_elif_blocks.c",
        "pairs_shared_tail.c",
        "pairs_dead_arm.c",
        "stray_paren.c",
        "ambiguous.c",
    ]);
    assert_eq!(envelope["status"], "partial");
    let files = envelope["result"]["files"].as_array().unwrap();
    let summary = |file: &Value| -> Vec<(String, i64, i64, Value)> {
        functions(file)
            .iter()
            .map(|f| {
                let id: Value = serde_json::from_str(f["id"].as_str().unwrap()).unwrap();
                (
                    f["name"].as_str().unwrap().to_string(),
                    f["source_range"]["start"][0].as_i64().unwrap(),
                    f["source_range"]["end"][0].as_i64().unwrap(),
                    id[3].clone(),
                )
            })
            .collect()
    };
    let expected: [(&str, &str, Vec<Function>); 6] = [
        (
            "pairs_do_while.c",
            "partial",
            vec![("guarded", 1, 11, json!([])), ("after", 12, 12, json!([]))],
        ),
        (
            "pairs_elif_blocks.c",
            "partial",
            vec![("pick", 1, 12, json!([])), ("after", 13, 13, json!([]))],
        ),
        (
            // The `}` of line 4 closes `send` in the arm; the `}` of line 8
            // closes `send` (arm not taken) and `send_chk`.
            "pairs_shared_tail.c",
            "partial",
            vec![
                ("send", 1, 4, json!([[2, 1]])),
                ("send", 1, 8, json!([])),
                ("send_chk", 5, 8, json!([])),
                ("after", 9, 9, json!([])),
            ],
        ),
        (
            "pairs_dead_arm.c",
            "partial",
            vec![("check", 1, 9, json!([])), ("after", 10, 10, json!([]))],
        ),
        (
            "stray_paren.c",
            "partial",
            vec![("before", 1, 1, json!([])), ("after", 5, 5, json!([]))],
        ),
        (
            "ambiguous.c",
            "partial",
            vec![
                ("different_end", 1, 3, json!([[2, 1]])),
                ("different_end", 1, 5, json!([[4, 1]])),
                ("independent", 7, 7, json!([])),
                ("different_start", 9, 14, json!([])),
                ("different_start", 11, 14, json!([])),
                ("second", 15, 15, json!([])),
                ("third", 23, 23, json!([])),
                ("implicit_alternative", 24, 29, json!([])),
            ],
        ),
    ];
    for (file, (path, status, names)) in files.iter().zip(expected) {
        assert_eq!(file["path"], path);
        assert_eq!(file["analysis_status"], status, "{path}");
        let names: Vec<_> = names
            .into_iter()
            .map(|(name, start, end, path)| (name.to_string(), start, end, path))
            .collect();
        assert_eq!(summary(file), names, "{path}");
    }
    // The arm only a dropped combination enters (the `if` block opened under
    // `#if 0`) and the `)` that closes nothing, which no state of its arm can
    // go past.
    let diagnostics = envelope["diagnostics"].as_array().unwrap();
    let ambiguous: Vec<_> = diagnostics
        .iter()
        .filter(|d| d["code"] == "ambiguous_source_range")
        .filter(|d| d["path"] != "ambiguous.c")
        .map(|d| {
            (
                d["path"].as_str().unwrap(),
                d["source_range"]["start"].clone(),
                d["source_range"]["end"].clone(),
            )
        })
        .collect();
    assert_eq!(
        ambiguous,
        [
            ("pairs_dead_arm.c", json!([3, 3]), json!([3, 12])),
            ("stray_paren.c", json!([3, 1]), json!([3, 29])),
        ]
    );
}

/// Issue #12: limit distinct structural states, not the number of conditional alternatives.
#[test]
fn choice_limit_counts_only_distinct_structure_states() {
    let paths = ["equivalent_states.c", "state_limit.c", "ordinary.c"];
    let envelope = analyze(&paths);
    assert_eq!(envelope["status"], "partial");
    let files = envelope["result"]["files"].as_array().unwrap();
    assert_eq!(files[0]["analysis_status"], "complete");
    assert_eq!(functions(&files[0]).len(), 1);
    assert_eq!(functions(&files[0])[0]["name"], "demo");
    assert_eq!(
        function_metric(&functions(&files[0])[0], "FUNCTION_LOC")["value"],
        46
    );
    assert_eq!(files[1]["analysis_status"], "partial");
    assert_eq!(files[1]["values"][0]["metric_id"], "LOC");
    assert_eq!(files[1]["values"][0]["value"], 73);
    // #13: six additional opening directives follow the function-state limit.
    let pp: Vec<_> = files[1]["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["scope"] == "P" && v["metric_id"] != "PP_DIRECTIVE_DENSITY")
        .map(|v| {
            (
                v["metric_id"].as_str().unwrap(),
                v["value"].as_i64().unwrap(),
                v["availability"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        pp,
        [
            ("PP_BRANCH_COUNT", 13, "available"),
            ("PP_ELIF_COUNT", 0, "available"),
            ("PP_DEPTH", 1, "available"),
            ("P_COMPLEXITY", 14, "available"),
            // The conditions name A..G (seven distinct), each repeated.
            ("PP_DEPENDENCY_COUNT", 7, "available")
        ]
    );
    assert_eq!(functions(&files[1]).len(), 1);
    assert_eq!(functions(&files[1])[0]["name"], "kept");
    assert_eq!(files[2]["analysis_status"], "complete");
    assert_eq!(functions(&files[2]).len(), 4);
    let diagnostics = envelope["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 1);
    let limit = &diagnostics[0];
    assert_eq!(limit["code"], "source_structure_state_limit");
    assert_eq!(limit["path"], "state_limit.c");
    assert_eq!(
        limit["source_range"],
        json!({"start": [2, 1], "end": [73, 34]})
    );
    assert!(limit["message"].as_str().unwrap().contains("38:1"));
    assert_eq!(analyze(&paths), envelope);
}

/// Issue #12 review: equivalent spelling is one state, but not proof of a
/// unique written signature; a balanced recovery block cannot prefix a new declaration.
#[test]
fn equivalent_headers_and_balanced_recovery_preserve_later_definitions() {
    let paths = ["equivalent_headers.c", "macro_recovery.c"];
    let envelope = analyze(&paths);
    assert_eq!(envelope["status"], "partial");
    let files = envelope["result"]["files"].as_array().unwrap();
    for (file, name, line, end) in [(&files[0], "kept", 38, 28), (&files[1], "ok", 3, 26)] {
        assert_eq!(file["analysis_status"], "partial");
        let functions = functions(file);
        assert_eq!(functions.len(), 1);
        assert_eq!(functions[0]["name"], name);
        assert_eq!(
            functions[0]["source_range"],
            json!({"start": [line, 1], "end": [line, end]})
        );
        assert_eq!(function_metric(&functions[0], "FUNCTION_LOC")["value"], 1);
    }
    let warnings = envelope["diagnostics"].as_array().unwrap();
    assert_eq!(warnings.len(), 5);
    for (warning, (file, start, end)) in warnings.iter().zip([
        ("equivalent_headers.c", [1, 1], [37, 21]),
        ("equivalent_headers.c", [40, 1], [44, 20]),
        ("macro_recovery.c", [2, 1], [2, 16]),
        ("macro_recovery.c", [4, 1], [4, 27]),
        ("macro_recovery.c", [4, 29], [5, 36]),
    ]) {
        assert_eq!(warning["path"], file);
        assert_eq!(warning["code"], "ambiguous_source_range");
        assert_eq!(warning["source_range"], json!({"start": start, "end": end}));
    }
}

/// ADR-001 and issue #12 review: local role ambiguity/choice need not make
/// the enclosing physical function range ambiguous after the frames converge.
#[test]
fn differing_inner_brace_roles_can_have_a_common_outer_range() {
    let envelope = analyze(&["brace_roles.c"]);
    // ADR-018: braces with differing roles are opaque runs, so S is proven.
    assert_eq!(envelope["status"], "complete");
    assert_eq!(envelope["diagnostics"].as_array().unwrap().len(), 0);
    let file = &envelope["result"]["files"][0];
    assert_eq!(file["analysis_status"], "complete");
    let records = functions(file);
    let expected = [
        ("different_roles", 1, 9),
        ("pending_roles", 10, 19),
        ("opaque_brace", 22, 25),
    ];
    assert_eq!(records.len(), expected.len());
    for (record, (name, first, last)) in records.iter().zip(expected) {
        assert_eq!(record["name"], name);
        assert_eq!(
            record["source_range"],
            json!({"start": [first, 1], "end": [last, 1]})
        );
        assert_eq!(
            function_metric(record, "FUNCTION_LOC")["value"],
            last - first + 1
        );
        assert_eq!(function_metric(record, "S_COMPLEXITY")["value"], 1);
    }
}

/// ADR-001: leading identifiers inside a closed conditional group are not part
/// of the declaration; other differences between arms keep the range unknown.
#[test]
fn leading_words_of_a_closed_group_do_not_split_the_start() {
    let envelope = analyze(&["leading_word.c"]);
    let file = &envelope["result"]["files"][0];
    let ranges: Vec<_> = functions(file)
        .iter()
        .map(|f| (f["name"].as_str().unwrap(), f["source_range"].clone()))
        .collect();
    assert_eq!(
        ranges,
        [
            ("found", json!({"start": [4, 1], "end": [4, 29]})),
            ("common", json!({"start": [18, 1], "end": [20, 1]})),
        ]
    );
    let ambiguous: Vec<_> = envelope["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["code"] == "ambiguous_source_range")
        .map(|d| {
            (
                d["source_range"]["start"][0].clone(),
                d["source_range"]["end"][0].clone(),
            )
        })
        .collect();
    assert_eq!(ambiguous, [(json!(6), json!(8)), (json!(10), json!(14))]);
}
