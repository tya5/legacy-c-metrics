//! Source-only function and file metrics through `lcm analyze`. Every expected
//! value is derived by hand in `tests/fixtures/c/source_metrics/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/c")
}

fn analyze(paths: &[String]) -> Value {
    let cache_tree = capture_fixture::Fixture::new();
    let output = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .current_dir(fixtures())
        .args(["analyze", "--cache-dir", cache_tree.0.to_str().unwrap()])
        .args(paths)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(envelope["result"]["snapshot_schema_version"], 48);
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
        // README: unknown propagation; the unknown functions have FUNCTION_LOC 7, 9, 1, 1, 1; varying_case is S 3.
        Case {
            path: "source_complexity/unknown.c",
            functions: vec![
                ("varying_while", unknown_function(7, 1)),
                ("varying_case", known([11, 3, 2, 0, 0, 1, 1, 1])),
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
        // source_scan README: asm_plain
        Case {
            path: "source_scan/asm_plain.c",
            functions: vec![("f", known([4, 1, 0, 0, 0, 0, 1, 0]))],
            file: [Int(1), Int(1), Int(1), Real(1.0), Int(4), Real(4.0)],
            density: (Real(0.0), 0, 4),
        },
        // source_scan README: decl_typedef
        Case {
            path: "source_scan/decl_typedef.c",
            functions: vec![("f", known([5, 1, 0, 0, 0, 0, 1, 0]))],
            file: [Int(1), Int(1), Int(1), Real(1.0), Int(5), Real(5.0)],
            density: (Real(0.0), 0, 5),
        },
        // source_scan README: array_decl
        Case {
            path: "source_scan/array_decl.c",
            functions: vec![("f", known([4, 1, 0, 0, 0, 0, 1, 0]))],
            file: [Int(1), Int(1), Int(1), Real(1.0), Int(4), Real(4.0)],
            density: (Real(0.0), 0, 4),
        },
        // source_scan README: sizeof_struct_plain
        Case {
            path: "source_scan/sizeof_struct_plain.c",
            functions: vec![("f", known([3, 1, 0, 0, 0, 0, 1, 0]))],
            file: [Int(1), Int(1), Int(1), Real(1.0), Int(3), Real(3.0)],
            density: (Real(0.0), 0, 4),
        },
        // source_scan README: cast_struct
        Case {
            path: "source_scan/cast_struct.c",
            functions: vec![("f", known([4, 1, 0, 0, 0, 0, 1, 1]))],
            file: [Int(1), Int(1), Int(1), Real(1.0), Int(4), Real(4.0)],
            density: (Real(0.0), 0, 4),
        },
        // source_scan README: cast_typedef_only
        Case {
            path: "source_scan/cast_typedef_only.c",
            functions: vec![("f", known([4, 1, 0, 0, 0, 0, 1, 1]))],
            file: [Int(1), Int(1), Int(1), Real(1.0), Int(4), Real(4.0)],
            density: (Real(0.0), 0, 4),
        },
        // source_scan README: state_limit_struct
        Case {
            path: "source_scan/state_limit_struct.c",
            functions: vec![("f", known([3, 1, 0, 0, 0, 0, 1, 0]))],
            file: [Int(1), Int(1), Int(1), Real(1.0), Int(3), Real(3.0)],
            density: (Real(14.0 / 26.0), 14, 26),
        },
        // source_scan README: opaque_counts
        Case {
            path: "source_scan/opaque_counts.c",
            functions: vec![("opaque", known([11, 7, 3, 0, 3, 1, 1, 3]))],
            file: [Int(1), Int(7), Int(7), Real(7.0), Int(11), Real(11.0)],
            density: (Real(0.0), 0, 11),
        },
        // source_scan README: macro_body
        Case {
            path: "source_scan/macro_body.c",
            functions: vec![
                ("macro_body", unknown_function(4, 1)),
                ("after", known([3, 2, 1, 0, 0, 0, 1, 1])),
            ],
            file: [Int(2), unproven, unproven, unproven, Int(4), Real(3.5)],
            density: (Real(0.0), 0, 7),
        },
        // source_scan README: control_in_run
        Case {
            path: "source_scan/control_in_run.c",
            functions: vec![
                ("control_in_call", unknown_function(4, 1)),
                ("control_in_group", unknown_function(4, 1)),
                ("kept", known([1, 1, 0, 0, 0, 0, 1, 1])),
            ],
            file: [Int(3), unproven, unproven, unproven, Int(4), Real(3.0)],
            density: (Real(0.0), 0, 9),
        },
        // function_shapes README: attributes
        Case {
            path: "function_shapes/attributes.c",
            functions: vec![
                ("weak_fn", known([1, 1, 0, 0, 0, 0, 1, 1])),
                ("exported", known([1, 1, 0, 0, 0, 0, 0, 0])),
                ("helper", known([1, 2, 0, 0, 1, 0, 1, 2])),
                ("plain_inline", known([1, 1, 0, 0, 0, 0, 1, 0])),
            ],
            file: [Int(4), Int(5), Int(2), Real(1.25), Int(1), Real(1.0)],
            density: (Real(0.0), 0, 4),
        },
        // function_shapes README: macro_words
        Case {
            path: "function_shapes/macro_words.c",
            functions: vec![
                ("secure_init", known([1, 1, 0, 0, 0, 0, 0, 0])),
                ("priv", known([1, 2, 1, 0, 0, 1, 2, 1])),
                ("keep", known([1, 1, 0, 0, 0, 0, 0, 0])),
                ("thread_main", known([1, 1, 0, 0, 0, 0, 1, 1])),
                ("portTASK_FUNCTION", known([1, 2, 0, 1, 0, 1, 0, 2])),
            ],
            file: [Int(5), Int(7), Int(2), Real(1.4), Int(1), Real(1.0)],
            density: (Real(0.0), 0, 5),
        },
        // function_shapes README: knr
        Case {
            path: "function_shapes/knr.c",
            functions: vec![
                ("old_add", known([4, 1, 0, 0, 0, 0, 1, 2])),
                ("old_ptr", known([6, 2, 1, 0, 0, 1, 2, 1])),
                ("old_bare", known([1, 1, 0, 0, 0, 0, 1, 1])),
                ("old_t", known([1, 1, 0, 0, 0, 0, 1, 1])),
            ],
            file: [Int(4), Int(5), Int(2), Real(1.25), Int(6), Real(3.0)],
            density: (Real(0.0), 0, 12),
        },
        // function_shapes README: proto_macros
        Case {
            path: "function_shapes/proto_macros.c",
            functions: vec![("after_protos", known([1, 1, 0, 0, 0, 0, 1, 0]))],
            file: [Int(1), Int(1), Int(1), Real(1.0), Int(1), Real(1.0)],
            density: (Real(16.0 / 26.0), 16, 26),
        },
        // function_shapes README: pack_struct
        Case {
            path: "function_shapes/pack_struct.c",
            functions: vec![("after_pack", known([2, 1, 0, 0, 0, 0, 1, 0]))],
            file: [Int(1), Int(1), Int(1), Real(1.0), Int(2), Real(2.0)],
            density: (Real(0.0), 0, 6),
        },
        // function_shapes README: wrapped_type
        Case {
            path: "function_shapes/wrapped_type.c",
            functions: vec![
                ("plain", known([1, 1, 0, 0, 0, 0, 1, 0])),
                ("text", known([6, 2, 1, 0, 0, 1, 2, 1])),
                ("empty", known([1, 1, 0, 0, 0, 0, 0, 0])),
                ("marked", known([1, 2, 0, 0, 1, 0, 1, 2])),
                ("pooled", known([1, 1, 0, 0, 0, 0, 1, 0])),
            ],
            file: [Int(5), Int(7), Int(2), Real(1.4), Int(6), Real(2.0)],
            density: (Real(2.0 / 14.0), 2, 14),
        },
        // function_shapes README: not_wrapped_type
        Case {
            path: "function_shapes/not_wrapped_type.c",
            functions: vec![
                ("listed", known([1, 1, 0, 0, 0, 0, 1, 1])),
                ("listed_after", known([1, 1, 0, 0, 0, 0, 1, 1])),
                ("plain_old", known([1, 1, 0, 0, 0, 0, 1, 1])),
                ("after", known([1, 1, 0, 0, 0, 0, 1, 0])),
            ],
            file: [Unknown("unproven_source_structure"); 6],
            density: (Real(0.0), 0, 14),
        },
        // function_shapes README: macro_pair
        Case {
            path: "function_shapes/macro_pair.c",
            functions: vec![("OPTION", known([1, 1, 0, 0, 0, 0, 0, 0]))],
            file: [Int(1), Int(1), Int(1), Real(1.0), Int(1), Real(1.0)],
            density: (Real(0.0), 0, 1),
        },
        // ADR-025 R1 (functions README: linkage_block): the braces of
        // `extern "C"` are transparent, also when `{` and `}` sit in different
        // `#ifdef __cplusplus` groups; nothing is ambiguous.
        Case {
            path: "functions/linkage_block.c",
            functions: vec![
                ("before", known([1, 1, 0, 0, 0, 0, 1, 0])),
                ("inside", known([4, 2, 1, 0, 0, 1, 2, 1])),
                ("helper", known([1, 1, 0, 0, 0, 0, 1, 0])),
                ("after", known([1, 1, 0, 0, 0, 0, 1, 0])),
                ("plain", known([1, 1, 0, 0, 0, 0, 1, 0])),
                ("last", known([1, 1, 0, 0, 0, 0, 1, 0])),
            ],
            file: [Int(6), Int(7), Int(2), Real(7.0 / 6.0), Int(4), Real(1.5)],
            density: (Real(4.0 / 15.0), 4, 15),
        },
        // ADR-025 R1: the one `}` after the `extern "C" {` block's own `}` has
        // nothing to close and stays a stray closer, so the file's function set
        // is not established (functions README: linkage_stray).
        Case {
            path: "functions/linkage_stray.c",
            functions: vec![
                ("ok", known([1, 1, 0, 0, 0, 0, 1, 0])),
                ("broken", known([3, 1, 0, 0, 0, 0, 1, 0])),
                ("after", known([1, 1, 0, 0, 0, 0, 1, 0])),
            ],
            file: [Unknown("ambiguous_source_range"); 6],
            density: (Real(4.0 / 12.0), 4, 12),
        },
        // ADR-019: the structure-state limit stops the scan, so which functions
        // follow `kept` is unknown and no aggregate over them is claimed.
        Case {
            path: "functions/state_limit.c",
            functions: vec![("kept", known([1, 1, 0, 0, 0, 0, 1, 0]))],
            file: [Unknown("analysis_limit_exceeded"); 6],
            density: (Real(39.0 / 73.0), 39, 73),
        },
        // ADR-019: `hidden` is open to the end of the file, so the function set
        // is not established; `kept` (line 4) is certain.
        Case {
            path: "functions/macro_boundary.c",
            functions: vec![("kept", known([1, 1, 0, 0, 0, 0, 1, 0]))],
            file: [Unknown("ambiguous_source_range"); 6],
            density: (Real(3.0 / 8.0), 3, 8),
        },
        // functions README: leading_word (ADR-001 leading words keep the common
        // head as the start; ADR-025 R3 starts the other heads at the first
        // token of any arm)
        Case {
            path: "functions/leading_word.c",
            functions: vec![
                ("found", known([1, 1, 0, 0, 0, 0, 1, 0])),
                ("not_word", known([3, 1, 0, 0, 0, 0, 1, 0])),
                ("type_arms", known([5, 1, 0, 0, 0, 0, 1, 0])),
                ("common", known([3, 1, 0, 0, 0, 0, 1, 1])),
                ("packed_after", known([1, 1, 0, 0, 0, 0, 1, 0])),
            ],
            file: [Int(5), Int(5), Int(1), Real(1.0), Int(5), Real(13.0 / 5.0)],
            density: (Real(14.0 / 28.0), 14, 28),
        },
        // ADR-019: any function without a record makes the file's function
        // aggregates unknown, for the first loss in the file. ADR-025 R2: the
        // (`{`, `}`) pairs of `different_end` and `different_start` are four
        // functions; the arm that only a block left open can enter is not.
        Case {
            path: "functions/ambiguous.c",
            functions: vec![
                ("different_end", known([3, 1, 0, 0, 0, 0, 1, 0])),
                ("different_end", known([5, 1, 0, 0, 0, 0, 1, 0])),
                ("independent", known([1, 1, 0, 0, 0, 0, 1, 0])),
                ("different_start", known([6, 1, 0, 0, 0, 0, 1, 0])),
                ("different_start", known([4, 1, 0, 0, 0, 0, 1, 1])),
                ("second", known([1, 1, 0, 0, 0, 0, 1, 0])),
                // ADR-025 R3: one `{`, a group inside the parameter list.
                (
                    "split",
                    [
                        Int(7),
                        Int(1),
                        Int(0),
                        Int(0),
                        Int(0),
                        Int(0),
                        Int(1),
                        Unknown("ambiguous_source_range"),
                    ],
                ),
                ("third", known([1, 1, 0, 0, 0, 0, 1, 0])),
                ("implicit_alternative", known([6, 1, 0, 0, 0, 0, 1, 0])),
            ],
            file: [Unknown("ambiguous_source_range"); 6],
            density: (Real(11.0 / 29.0), 11, 29),
        },
        Case {
            path: "functions/unsupported.c",
            functions: vec![
                ("attributed", known([1, 1, 0, 0, 0, 0, 1, 0])),
                ("old", known([3, 1, 0, 0, 0, 0, 1, 1])),
                ("unknown", known([1, 1, 0, 0, 0, 0, 1, 1])),
                ("independent", known([1, 1, 0, 0, 0, 0, 1, 0])),
            ],
            file: [Unknown("unproven_source_structure"); 6],
            density: (Real(0.0), 0, 8),
        },
        // The unsupported declarator on line 1 comes before the ambiguous
        // arm of lines 3-3: its reason is the file's reason.
        Case {
            path: "functions/first_loss.c",
            functions: vec![("kept", known([1, 1, 0, 0, 0, 0, 1, 1]))],
            file: [Unknown("unproven_source_structure"); 6],
            density: (Real(2.0 / 5.0), 2, 5),
        },
        // ADR-025 R2, functions README: the pair fixtures. Every function whose
        // range holds a block that only some arms open or close has an unproven
        // S; the file's function set is known unless an arm is lost.
        Case {
            path: "functions/pairs_do_while.c",
            functions: vec![
                ("guarded", known([11, 2, 0, 1, 0, 1, 1, 1])),
                ("after", known([1, 1, 0, 0, 0, 0, 1, 0])),
            ],
            file: [Int(2), Int(3), Int(2), Real(1.5), Int(11), Real(6.0)],
            density: (Real(4.0 / 12.0), 4, 12),
        },
        Case {
            path: "functions/pairs_elif_blocks.c",
            functions: vec![
                ("pick", known([12, 4, 3, 0, 0, 1, 2, 1])),
                ("after", known([1, 1, 0, 0, 0, 0, 1, 0])),
            ],
            file: [Int(2), Int(5), Int(4), Real(2.5), Int(12), Real(6.5)],
            density: (Real(4.0 / 13.0), 4, 13),
        },
        Case {
            path: "functions/pairs_shared_tail.c",
            functions: vec![
                ("send", known([4, 1, 0, 0, 0, 0, 1, 1])),
                ("send", known([8, 1, 0, 0, 0, 0, 1, 1])),
                ("send_chk", known([4, 1, 0, 0, 0, 0, 1, 2])),
                ("after", known([1, 1, 0, 0, 0, 0, 1, 0])),
            ],
            file: [Int(4), Int(4), Int(1), Real(1.0), Int(8), Real(4.25)],
            density: (Real(2.0 / 9.0), 2, 9),
        },
        Case {
            path: "functions/pairs_dead_arm.c",
            functions: vec![
                ("check", known([9, 2, 1, 0, 0, 1, 2, 1])),
                ("after", known([1, 1, 0, 0, 0, 0, 1, 0])),
            ],
            file: [Unknown("ambiguous_source_range"); 6],
            density: (Real(2.0 / 10.0), 2, 10),
        },
        Case {
            path: "functions/stray_paren.c",
            functions: vec![
                ("before", known([1, 1, 0, 0, 0, 0, 1, 0])),
                ("after", known([1, 1, 0, 0, 0, 0, 1, 0])),
            ],
            file: [Unknown("ambiguous_source_range"); 6],
            density: (Real(2.0 / 5.0), 2, 5),
        },
        // function_shapes README: check_framework
        Case {
            path: "function_shapes/check_framework.c",
            functions: vec![
                ("START_TEST", known([4, 1, 0, 0, 0, 0, 0, 1])),
                ("START_TEST", known([5, 2, 1, 0, 0, 1, 0, 1])),
            ],
            file: [Int(2), Int(3), Int(2), Real(1.5), Int(5), Real(4.5)],
            density: (Real(0.0), 0, 10),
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
            // owned by function_p_metrics.rs); HALSTEAD_VOLUME and MAINTAINABILITY_INDEX
            // follow them (owned by halstead.rs).
            // STATEMENT_COUNT, COGNITIVE_COMPLEXITY and CONTINUATION_COUNT follow
            // PARAMETER_COUNT (their numbers are owned by statement_count.rs,
            // cognitive_complexity.rs and continuation_count.rs).
            let (s_ids, p_ids) = ids.split_at(FUNCTION_METRICS.len() + 3);
            assert_eq!(s_ids[..FUNCTION_METRICS.len()], FUNCTION_METRICS, "{name}");
            assert_eq!(s_ids[FUNCTION_METRICS.len()], "STATEMENT_COUNT", "{name}");
            assert_eq!(
                s_ids[FUNCTION_METRICS.len() + 1],
                "COGNITIVE_COMPLEXITY",
                "{name}"
            );
            assert_eq!(
                s_ids[FUNCTION_METRICS.len() + 2],
                "CONTINUATION_COUNT",
                "{name}"
            );
            assert_eq!(
                p_ids,
                [
                    "PP_BRANCH_COUNT",
                    "PP_ELIF_COUNT",
                    "PP_DEPTH",
                    "P_COMPLEXITY",
                    "HALSTEAD_VOLUME",
                    "MAINTAINABILITY_INDEX"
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

/// ADR-108, derived by hand in `function_shapes/README.md`: a `{` that has a head in
/// one combination of the arms is not a body without one.
#[test]
fn a_block_with_a_head_in_some_arm_is_not_reported() {
    let envelope = analyze(&["function_shapes/guarded_head.c".to_owned()]);
    assert_eq!(envelope["diagnostics"], json!([]));
    let functions = &envelope["result"]["files"][0]["functions"];
    assert_eq!(functions.as_array().unwrap().len(), 1);
    assert_eq!(functions[0]["name"], "guarded");
}

/// ADR-101 and ADR-108, derived by hand in `function_shapes/README.md`: a head that
/// does not meet the conditions of a wrapped return type keeps its diagnostic, and a
/// body whose head is not read gets it instead of a guessed name or nothing.
#[test]
fn heads_that_wrap_no_return_type_stay_unsupported() {
    let envelope = analyze(&["function_shapes/not_wrapped_type.c".to_owned()]);
    let found: Vec<_> = envelope["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            (
                d["code"].as_str().unwrap(),
                d["source_range"]["start"][0].as_i64().unwrap(),
            )
        })
        .collect();
    let expected: Vec<_> = [1, 2, 3, 4, 5, 7, 8, 9, 10, 14]
        .into_iter()
        .map(|line| ("unsupported_source_function_declarator", line))
        .collect();
    assert_eq!(found, expected);
}
