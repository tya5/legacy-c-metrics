#[path = "support/capture_fixture.rs"]
mod capture_fixture;
use std::path::PathBuf;
use std::process::Command;

use serde_json::{Value, json};

fn analyze(paths: &[&str]) -> Value {
    let cache_tree = capture_fixture::Fixture::new();
    let fixtures =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/c/functions");
    let output = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .current_dir(fixtures)
        .args(["analyze", "--cache-dir", cache_tree.0.to_str().unwrap()])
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
                "split",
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
    // ADR-025 R2/R3: only the arm that a block left open (26) stays ambiguous
    // in ambiguous.c; the split parameter list (16-22) is one function.
    assert_eq!(
        diagnostics
            .iter()
            .filter(|d| d["path"] == "ambiguous.c" && d["code"] == "ambiguous_source_range")
            .count(),
        1,
        "{diagnostics:?}"
    );
    for (path, code, start_line, end_line) in [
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
    // ADR-103: the warning says what the function lacks.
    assert!(diagnostics.iter().all(|d| {
        d["code"] != "unsupported_source_function_declarator"
            || d["message"]
                .as_str()
                .unwrap()
                .ends_with("this function has no source (S, P) values")
    }));
}

/// ADR-025 (Issue #72), derived by hand in `functions/README.md`: the functions of one
/// `{` with two `}` have distinct IDs, also when nothing but the `}` tells them apart.
#[test]
fn functions_that_share_a_head_have_distinct_ids() {
    let envelope = analyze(&["two_ends.c", "ambiguous.c"]);
    let files = envelope["result"]["files"].as_array().unwrap();
    let ids = |file: &Value, count: usize| -> Vec<Value> {
        functions(file)[..count]
            .iter()
            .map(|f| serde_json::from_str(f["id"].as_str().unwrap()).unwrap())
            .collect()
    };
    let pick = |close: u32| {
        json!([
            "two_ends.c",
            [1, 1],
            "int pick ( int x )",
            [],
            [[1, 17], [close, 1]]
        ])
    };
    let tail = json!([
        "two_ends.c",
        [8, 1],
        "int tail ( int x )",
        [],
        [[8, 17], [11, 1]]
    ]);
    assert_eq!(ids(&files[0], 3), [pick(6), pick(11), tail]);
    let different_end = |arm: u32, close: u32| {
        json!([
            "ambiguous.c",
            [1, 1],
            "int different_end ( void )",
            [[arm, 1]],
            [[1, 25], [close, 13]]
        ])
    };
    assert_eq!(
        ids(&files[1], 2),
        [different_end(2, 3), different_end(4, 5)]
    );
}

/// ADR-025 supplement (Issue #114), derived by hand in `functions/README.md`: groups
/// with the same directives and no macro changed between choose the same arm, so a
/// `{` pairs with no `}` that only a combination taking different arms reaches. A
/// `#define` between, or `__LINE__` in the condition, leaves the groups free (R2).
#[test]
fn groups_of_the_same_condition_choose_the_same_arm() {
    let envelope = analyze(&[
        "bound_conditions.c",
        "bound_changed.c",
        "bound_line.c",
        "bound_dropped.c",
    ]);
    assert_eq!(envelope["status"], "complete");
    let files = envelope["result"]["files"].as_array().unwrap();
    let ranges = |file: &Value| -> Vec<(String, i64, i64, Value)> {
        functions(file)
            .iter()
            .map(|f| {
                (
                    f["name"].as_str().unwrap().to_owned(),
                    f["source_range"]["start"][0].as_i64().unwrap(),
                    f["source_range"]["end"][0].as_i64().unwrap(),
                    function_metric(f, "FUNCTION_LOC")["value"].clone(),
                )
            })
            .collect()
    };
    let expected: [&[(&str, i64, i64, i64)]; 4] = [
        &[
            ("reset", 1, 10, 10),
            ("reject", 12, 29, 18),
            ("request", 31, 42, 12),
        ],
        &[
            ("first", 1, 10, 10),
            ("first", 1, 21, 21),
            ("second", 12, 21, 10),
        ],
        &[("one", 1, 9, 9), ("one", 1, 19, 19), ("two", 11, 19, 9)],
        &[("f", 1, 15, 15), ("f", 1, 22, 22), ("g", 18, 22, 5)],
    ];
    for (file, expected) in files.iter().zip(expected) {
        let expected: Vec<_> = expected
            .iter()
            .map(|&(name, start, end, loc)| (name.to_owned(), start, end, json!(loc)))
            .collect();
        assert_eq!(ranges(file), expected, "{}", file["path"]);
    }
    assert!(
        envelope["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .all(|d| d["code"] != "ambiguous_source_range"),
        "{}",
        envelope["diagnostics"]
    );
}

/// ADR-025 supplement (Issue #114): bindings over the same braces do not multiply
/// structure states; seven bound conditions, or seven nested pairs, would
/// otherwise make 128 > 64.
#[test]
fn bound_conditions_over_the_same_braces_stay_one_state() {
    for (file, end) in [("bound_many.c", 46), ("bound_nested.c", 74)] {
        let envelope = analyze(&[file]);
        assert_eq!(envelope["status"], "complete", "{envelope}");
        let functions = functions(&envelope["result"]["files"][0]);
        assert_eq!(functions.len(), 1, "{file}");
        assert_eq!(functions[0]["source_range"]["end"][0], end, "{file}");
        assert_eq!(function_metric(&functions[0], "FUNCTION_LOC")["value"], end);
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
            "complete",
            vec![("guarded", 1, 11, json!([])), ("after", 12, 12, json!([]))],
        ),
        (
            "pairs_elif_blocks.c",
            "complete",
            vec![("pick", 1, 12, json!([])), ("after", 13, 13, json!([]))],
        ),
        (
            // The `}` of line 4 closes `send` in the arm; the `}` of line 8
            // closes `send` (arm not taken) and `send_chk`.
            "pairs_shared_tail.c",
            "complete",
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
                ("split", 16, 22, json!([])),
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
        .filter(|v| {
            v["scope"] == "P"
                && v["metric_id"] != "PP_DIRECTIVE_DENSITY"
                && v["metric_id"] != "PP_CONDITIONAL_RATIO"
        })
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

/// Issue #12 review and ADR-025 R3: heads that are spelled the same in every
/// arm are one function, from the first token of any arm to its `}`; a balanced
/// recovery block cannot prefix a new declaration.
#[test]
fn equivalent_headers_and_balanced_recovery_preserve_later_definitions() {
    let paths = ["equivalent_headers.c", "macro_recovery.c"];
    let envelope = analyze(&paths);
    assert_eq!(envelope["status"], "partial");
    let files = envelope["result"]["files"].as_array().unwrap();
    assert_eq!(files[0]["analysis_status"], "complete");
    let ranges: Vec<_> = functions(&files[0])
        .iter()
        .map(|f| {
            (
                f["name"].as_str().unwrap(),
                f["source_range"].clone(),
                function_metric(f, "FUNCTION_LOC")["value"].clone(),
            )
        })
        .collect();
    assert_eq!(
        ranges,
        [
            ("f", json!({"start": [1, 1], "end": [37, 21]}), json!(37)),
            ("kept", json!({"start": [38, 1], "end": [38, 28]}), json!(1)),
            (
                "alternate",
                json!({"start": [40, 1], "end": [44, 20]}),
                json!(5)
            ),
        ]
    );
    // The ID's signature is the tokens of every arm's head, in order.
    assert_eq!(
        functions(&files[0])[0]["id"],
        json!(
            r#"["equivalent_headers.c",[1,1],"int const const const const const const const const const const const const const const f ( void )",[],[[37,9],[37,21]]]"#
        )
    );
    assert_eq!(files[1]["analysis_status"], "partial");
    let recovered = functions(&files[1]);
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0]["name"], "ok");
    assert_eq!(
        recovered[0]["source_range"],
        json!({"start": [3, 1], "end": [3, 26]})
    );
    let warnings = envelope["diagnostics"].as_array().unwrap();
    assert_eq!(warnings.len(), 4);
    let ambiguous = "ambiguous_source_range";
    // ADR-108: the body after the unread head of `f` is reported too.
    let headless = "unsupported_source_function_declarator";
    for (warning, (code, start, end)) in warnings.iter().zip([
        (ambiguous, [2, 1], [2, 16]),
        (headless, [2, 18], [2, 30]),
        (ambiguous, [4, 1], [4, 27]),
        (ambiguous, [4, 29], [5, 36]),
    ]) {
        assert_eq!(warning["path"], "macro_recovery.c");
        assert_eq!(warning["code"], code);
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

/// ADR-001 and ADR-025 R3: heads that differ only by leading identifiers of a
/// closed group start at the common head (`found`, `common`, `packed_after`);
/// the other heads that the arms give one `{` are one function from the first
/// token of any head, keeping the name they share.
#[test]
fn heads_that_differ_by_arm_start_per_the_adr() {
    let envelope = analyze(&["leading_word.c"]);
    assert_eq!(envelope["status"], "complete");
    assert_eq!(envelope["diagnostics"], json!([]));
    let file = &envelope["result"]["files"][0];
    assert_eq!(file["analysis_status"], "complete");
    let ranges: Vec<_> = functions(file)
        .iter()
        .map(|f| (f["name"].as_str().unwrap(), f["source_range"].clone()))
        .collect();
    assert_eq!(
        ranges,
        [
            ("found", json!({"start": [4, 1], "end": [4, 29]})),
            ("not_word", json!({"start": [6, 1], "end": [8, 32]})),
            ("type_arms", json!({"start": [10, 1], "end": [14, 29]})),
            ("common", json!({"start": [18, 1], "end": [20, 1]})),
            ("packed_after", json!({"start": [28, 1], "end": [28, 35]})),
        ]
    );
    let signatures: Vec<_> = functions(file)
        .iter()
        .map(|f| {
            let id: Vec<Value> = serde_json::from_str(f["id"].as_str().unwrap()).unwrap();
            id[2].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(
        signatures,
        [
            "int found ( void )",
            "static int not_word ( void )",
            "long int type_arms ( void )",
            "int common ( int a )",
            "void packed_after ( void )",
        ]
    );
}

/// ADR-025 R3 and R4, derived by hand in `functions/README.md`: one function per
/// `{`, whatever the heads of its arms; a macro call before the head is part of
/// its declaration.
#[test]
fn heads_name_parameters_and_leading_calls_follow_the_adr() {
    let envelope = analyze(&["heads.c"]);
    let file = &envelope["result"]["files"][0];
    assert_eq!(file["analysis_status"], "complete");
    // A name that differs by arm is a warning, not a lost function.
    assert_eq!(
        envelope["diagnostics"],
        json!([{
            "build_profile_id": null,
            "code": "function_name_varies",
            "location": null,
            "message": "The heads of this function name it differently: first_name, second_name",
            "path": "heads.c",
            "severity": "warning",
            "source_range": {"start": [2, 1], "end": [10, 1]},
        }])
    );
    let rows: Vec<_> = functions(file)
        .iter()
        .map(|f| {
            let id: Vec<Value> = serde_json::from_str(f["id"].as_str().unwrap()).unwrap();
            (
                f["name"].clone(),
                f["source_range"]["start"][0].clone(),
                f["source_range"]["end"][0].clone(),
                function_metric(f, "PARAMETER_COUNT")["value"].clone(),
                function_metric(f, "PARAMETER_COUNT")["unavailable_reason"].clone(),
                id[2].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    let known = |name: &str, start, end, parameters: i64, signature: &str| {
        (
            json!(name),
            json!(start),
            json!(end),
            json!(parameters),
            Value::Null,
            signature.to_owned(),
        )
    };
    let unknown = |name: Value, start, end, signature: &str| {
        (
            name,
            json!(start),
            json!(end),
            Value::Null,
            json!("ambiguous_source_range"),
            signature.to_owned(),
        )
    };
    assert_eq!(
        rows,
        [
            known("before", 1, 1, 0, "int before ( void )"),
            unknown(
                Value::Null,
                2,
                10,
                "static void * first_name ( int a ) second_name ( long a , int b )"
            ),
            known("kept_name", 12, 17, 0, "static int kept_name ( void )"),
            unknown(
                json!("list_fork"),
                18,
                27,
                "int list_fork ( int a , int b int a )"
            ),
            unknown(
                json!("whole"),
                29,
                35,
                "int whole ( int a ) int whole ( int a , int b )"
            ),
            known(
                "after_macro",
                36,
                40,
                0,
                "MEMPOOL_DECLARE ( pool , 4 ) int after_macro ( void )"
            ),
            known("after", 41, 41, 0, "int after ( void )"),
        ]
    );
}

/// ADR-025 supplement (Issue #65), derived by hand in `functions/README.md`: a
/// pair counts the arms of a group that it passes through; its other arms
/// belong to other pairs.
#[test]
fn pairs_that_cut_a_group_count_the_arms_they_pass_through() {
    let envelope = analyze(&["cut_groups.c"]);
    let file = &envelope["result"]["files"][0];
    let rows: Vec<_> = functions(file)
        .iter()
        .map(|f| {
            let metric = |id| {
                let value = function_metric(f, id);
                (value["value"].clone(), value["unavailable_reason"].clone())
            };
            (
                f["name"].as_str().unwrap().to_owned(),
                f["source_range"].clone(),
                metric("FUNCTION_LOC"),
                metric("S_COMPLEXITY"),
                metric("STATEMENT_COUNT"),
            )
        })
        .collect();
    let known = |value: i64| (json!(value), Value::Null);
    assert_eq!(
        rows,
        [
            (
                "output".to_owned(),
                json!({"start": [1, 1], "end": [5, 1]}),
                known(5),
                known(1),
                known(1)
            ),
            (
                "output".to_owned(),
                json!({"start": [1, 1], "end": [20, 1]}),
                known(20),
                known(3),
                known(7)
            ),
            (
                "output_opt".to_owned(),
                json!({"start": [7, 1], "end": [20, 1]}),
                known(14),
                known(3),
                known(7)
            ),
            (
                "unmatched".to_owned(),
                json!({"start": [22, 1], "end": [31, 1]}),
                known(10),
                known(2),
                known(2)
            ),
        ]
    );
}

/// ADR-018 and ADR-025 R2, derived by hand in `functions/README.md`: a state
/// that no translation unit can read is not a state of the range, and a
/// `#define` in a body is not structure.
#[test]
fn combinations_of_arms_that_cannot_exist_do_not_make_s_unproven() {
    let envelope = analyze(&[
        "arms_closed.c",
        "arms_chain.c",
        "body_defines.c",
        "macro_blocks.c",
    ]);
    assert_eq!(envelope["status"], "complete");
    let rows: Vec<_> = envelope["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(functions)
        .map(|f| {
            let metric = |id| function_metric(f, id)["value"].clone();
            (
                f["name"].as_str().unwrap().to_owned(),
                metric("S_COMPLEXITY"),
                metric("RETURN_COUNT"),
                metric("NESTING_DEPTH"),
                metric("STATEMENT_COUNT"),
            )
        })
        .collect();
    let row = |name: &str, s, returns, nesting, statements| {
        (
            name.to_owned(),
            json!(s),
            json!(returns),
            json!(nesting),
            json!(statements),
        )
    };
    assert_eq!(
        rows,
        [
            row("closed_by_arms", 2, 2, 1, 4),
            row("chain", 2, 3, 1, 4),
            row("defines", 1, 1, 0, 3),
            row("each", 3, 3, 1, 5),
            row("other", 1, 1, 0, 3),
            row("nested", 3, 2, 2, 4),
        ]
    );
}

/// ADR-018: dropping the combinations that cannot exist never drops an arm. An
/// arm whose every combination was dropped is not counted, so S is unproven;
/// the function's range and LOC stay.
#[test]
fn an_arm_that_no_remaining_combination_reads_makes_s_unproven() {
    let envelope = analyze(&["arms_unread.c"]);
    assert_eq!(envelope["status"], "partial");
    let function = &functions(&envelope["result"]["files"][0])[0];
    assert_eq!(function["name"], "unread");
    assert_eq!(
        function["source_range"],
        json!({"start": [1, 1], "end": [13, 1]})
    );
    assert_eq!(function_metric(function, "FUNCTION_LOC")["value"], 13);
    let s = function_metric(function, "S_COMPLEXITY");
    assert_eq!(s["availability"], "unknown");
    assert_eq!(s["unavailable_reason"], "unproven_source_structure");
}
