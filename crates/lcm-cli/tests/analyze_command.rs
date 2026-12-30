#[path = "support/capture_fixture.rs"]
mod capture_fixture;
// Only the code section of the builder is used here.
#[allow(dead_code)]
#[path = "support/elf.rs"]
mod elf_file;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::{Command, Output};

use serde_json::{Value, json};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/c/lines")
}

fn analyze(args: &[&str]) -> Output {
    let cache_tree = capture_fixture::Fixture::new();
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(["analyze", "--cache-dir", cache_tree.0.to_str().unwrap()])
        .args(args)
        .current_dir(fixtures())
        .output()
        .unwrap()
}

fn analyze_ok(args: &[&str]) -> Value {
    let output = analyze(args);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

fn metric(file: &Value, id: &str) -> i64 {
    file["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|value| value["metric_id"] == id)
        .unwrap_or_else(|| panic!("{id} is missing"))["value"]
        .as_i64()
        .unwrap()
}

/// 契約: ADR-004「基本行・関数カウント」の期待値（`tests/fixtures/c/lines/README.md`に手導出を記す）。
/// 入力ハッシュはfixtureのバイト列に対する `shasum -a 256` の値。
#[test]
fn line_metrics_match_hand_derived_values() {
    // (file, input_hash, LOC, BLOC, CLOC, SLOC)
    let cases = [
        (
            "mixed.c",
            "sha256:f3af3aa10b525ee46cb82cc1c30293c35aa1118025afd0e1744f80ef71ab1a65",
            [10, 8, 6, 4],
        ),
        (
            "crlf.c",
            "sha256:d20901bd3112066d7361eb69c97edeb59b69927025f96ca6d991e2c3556d8d5f",
            [4, 3, 1, 2],
        ),
        (
            "splices.c",
            "sha256:16b40cff89a25315378101169065d610bae4bd55bd9ef3c710b52c2800beb1df",
            [4, 3, 0, 2],
        ),
        (
            "empty.c",
            "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            [0, 0, 0, 0],
        ),
    ];
    let names: Vec<&str> = cases.iter().map(|case| case.0).collect();
    let json = analyze_ok(&names);
    let files = json["result"]["files"].as_array().unwrap();
    assert_eq!(files.len(), cases.len());
    for (file, (name, hash, expected)) in files.iter().zip(cases) {
        assert_eq!(file["path"], name);
        assert_eq!(file["input_hash"], hash, "{name}");
        assert_eq!(file["analysis_status"], "complete", "{name}");
        let actual = ["LOC", "BLOC", "CLOC", "SLOC"].map(|id| metric(file, id));
        assert_eq!(actual, expected, "{name}: LOC, BLOC, CLOC, SLOC");
    }
}

/// 契約: FR-036の封筒とbasic-design §6のスナップショット・値レコードの形。
#[test]
fn analyze_prints_envelope_with_snapshot() {
    let json = analyze_ok(&["empty.c"]);
    assert_eq!(json["lcm_output_version"], 1);
    assert_eq!(json["command"], "analyze");
    assert_eq!(json["status"], "complete");
    assert_eq!(json["diagnostics"], json!([]));
    assert!(json["error"].is_null());

    let snapshot = &json["result"];
    assert_eq!(snapshot["snapshot_schema_version"], 44);
    assert_eq!(snapshot["profiles"], json!([]));
    assert_eq!(
        snapshot["tool"],
        json!({
            "lcm_version": env!("CARGO_PKG_VERSION"),
            "engine_abi_version": 1,
            "clang_version": "18.1.8"
        })
    );
    assert_eq!(
        snapshot["files"][0]["values"][0],
        json!({
            "metric_id": "LOC",
            "scope": "S",
            "entity_kind": "file",
            "entity_id": "empty.c",
            "build_profile_id": null,
            "value": 0,
            "formula_version": "LOC/v1",
            "availability": "available",
            "unavailable_reason": null
        })
    );
}

/// 契約: ADR-045。`--db`で保存したときだけ`result.snapshot_id`に保存したスナップショットのIDが入る。
/// 封筒で`snapshot_id`というキーは`result`のこの1か所だけ（スクリプトが文字列として読める）。
#[test]
fn analyze_reports_the_stored_snapshot_id() {
    let dir = std::env::temp_dir().join(format!("lcm-snapshot-id-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("c.sqlite");
    let root = fixtures();
    let run = |extra: &[&str]| {
        let out = analyze(&[&["--root", root.to_str().unwrap(), "empty.c"], extra].concat());
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    for expected in [1, 2] {
        let text = run(&["--db", db.to_str().unwrap()]);
        assert_eq!(text.matches("\"snapshot_id\"").count(), 1);
        let parsed: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed["result"]["snapshot_id"], expected);
    }
    let without: Value = serde_json::from_str(&run(&[])).unwrap();
    assert!(without["result"]["snapshot_id"].is_null());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// 契約: FR-011。`lcm analyze` が出すmetric IDの集合は、カタログのimplementedの集合と一致する。
/// ビルド構成がなければS/P、構成があれば関数ごとにE/Dが加わる（ADR-016）。
#[test]
fn emitted_metrics_equal_the_implemented_catalog_set() {
    let file_path = fixtures().join("../functions/ordinary.c");
    let root = fixtures().join("..");
    let json = analyze_ok(&[
        "--root",
        root.to_str().unwrap(),
        file_path.to_str().unwrap(),
    ]);
    let file = &json["result"]["files"][0];
    let assert_values =
        |entity: &Value, kind: &str, entity_id: &Value, expected: &[(&str, &str)]| {
            let mut ids = BTreeSet::new();
            for value in entity["values"].as_array().unwrap() {
                let id = value["metric_id"].as_str().unwrap();
                assert!(ids.insert(id.to_owned()), "duplicate {id} for {entity_id}");
                let (_, scope) = expected.iter().find(|(key, _)| *key == id).unwrap();
                assert_eq!(value["scope"], *scope);
                assert_eq!(value["entity_kind"], kind);
                assert_eq!(&value["entity_id"], entity_id);
            }
            assert_eq!(ids.len(), expected.len());
            ids
        };
    let mut emitted = assert_values(
        file,
        "file",
        &file["path"],
        &[
            ("LOC", "S"),
            ("BLOC", "S"),
            ("CLOC", "S"),
            ("SLOC", "S"),
            ("PP_BRANCH_COUNT", "P"),
            ("PP_ELIF_COUNT", "P"),
            ("PP_DEPTH", "P"),
            ("P_COMPLEXITY", "P"),
            ("PP_DEPENDENCY_COUNT", "P"),
            ("M_DEFINITION_COUNT", "M"),
            ("FUNCTION_COUNT", "S"),
            ("RECORD_TYPE_COUNT", "S"),
            ("S_TOTAL", "S"),
            ("S_MAX", "S"),
            ("S_AVERAGE", "S"),
            ("MAX_FUNCTION_LOC", "S"),
            ("AVG_FUNCTION_LOC", "S"),
            ("PP_DIRECTIVE_DENSITY", "P"),
            ("PP_CONDITIONAL_RATIO", "P"),
        ],
    );
    let functions = file["functions"].as_array().unwrap();
    assert!(!functions.is_empty());
    for function in functions {
        emitted.extend(assert_values(
            function,
            "function",
            &function["id"],
            &[
                ("FUNCTION_LOC", "S"),
                ("S_COMPLEXITY", "S"),
                ("S_BRANCH_COUNT", "S"),
                ("S_LOOP_COUNT", "S"),
                ("S_CONDITION_COUNT", "S"),
                ("NESTING_DEPTH", "S"),
                ("RETURN_COUNT", "S"),
                ("PARAMETER_COUNT", "S"),
                ("STATEMENT_COUNT", "S"),
                ("COGNITIVE_COMPLEXITY", "S"),
                ("CONTINUATION_COUNT", "S"),
                ("PP_BRANCH_COUNT", "P"),
                ("PP_ELIF_COUNT", "P"),
                ("PP_DEPTH", "P"),
                ("P_COMPLEXITY", "P"),
                ("HALSTEAD_VOLUME", "S"),
                ("MAINTAINABILITY_INDEX", "C"),
            ],
        ));
    }
    let empty = analyze_ok(&["empty.c"]);
    assert_eq!(empty["result"]["files"][0]["functions"], json!([]));
    assert_eq!(empty["result"]["files"][0]["macros"], json!([]));
    // ADR-026: each macro definition carries its S value without a profile.
    let macros_root = fixtures().join("../macros/project");
    let macros_file = macros_root.join("main.c");
    let macros = analyze_ok(&[
        "--root",
        macros_root.to_str().unwrap(),
        macros_file.to_str().unwrap(),
    ]);
    let definitions = macros["result"]["files"][0]["macros"].as_array().unwrap();
    assert!(!definitions.is_empty());
    for definition in definitions {
        emitted.extend(assert_values(
            definition,
            "macro",
            &definition["id"],
            &[
                ("M_PARAMETER_COUNT", "M"),
                ("M_MULTIPLE_EVALUATION_COUNT", "M"),
            ],
        ));
    }
    // ADR-054: each struct/union definition carries its S values without a profile.
    let records_root = fixtures().join("../records");
    let records_file = records_root.join("shapes.c");
    let records = analyze_ok(&[
        "--root",
        records_root.to_str().unwrap(),
        records_file.to_str().unwrap(),
    ]);
    let definitions = records["result"]["files"][0]["records"].as_array().unwrap();
    assert!(!definitions.is_empty());
    for definition in definitions {
        emitted.extend(assert_values(
            definition,
            "record",
            &definition["id"],
            &[
                ("TYPE_MEMBER_COUNT", "S"),
                ("TYPE_POINTER_INDIRECTION_MAX", "S"),
                ("TYPE_ARRAY_DIMENSION_MAX", "S"),
            ],
        ));
    }
    let implemented: BTreeSet<String> = lcm_core::catalog()
        .metrics
        .iter()
        .filter(|metric| metric.has_snapshot_values())
        .map(|metric| metric.id.clone())
        .collect();
    let effective = [
        "E_COMPLEXITY",
        "E_SOURCE",
        "E_MACRO_BODY",
        "E_BUILTIN_OR_GENERATED",
        "E_UNRESOLVED",
        "E_CONDITIONAL_ACTIVE_COUNT",
        "D_COMPLEXITY",
        // ADR-053.
        "D_MACRO_SHARE",
        "D_CONDITION_SHARE",
        "MACRO_TRACE_COVERAGE",
        "PP_ACTIVE_BRANCH_COUNT",
        // ADR-044: measured only in E.
        "STATE_MUTATION_COUNT",
        "POINTER_DEREFERENCE_COUNT",
        "GLOBAL_ACCESS_COUNT",
        // ADR-049: measured only in E.
        "LOCAL_VARIABLE_COUNT",
        // ADR-061: measured only in E.
        "EXIT_POINT_COUNT",
        // ADR-064: measured only in E.
        "BITWISE_EXPRESSION_COUNT",
        // ADR-065: measured only in E.
        "VOLATILE_ACCESS_COUNT",
        "REGISTER_ACCESS_COUNT",
        // ADR-068: E_COMPLEXITY of an interrupt handler.
        "ISR_COMPLEXITY",
        // ADR-046: from the profile's call graph.
        "FAN_OUT",
        "FAN_IN",
        // ADR-066: from the same graph's strongly connected components.
        "RECURSIVE_CALL_COUNT",
        // ADR-067: the calls whose callee's name is in a list.
        "HEAP_API_COUNT",
        "BLOCKING_CALL_COUNT",
        // ADR-074: from the profile's `.su` files; a function is given a value
        // also where there are none (`missing_evidence`).
        "STACK_ALLOCATION_ESTIMATE",
        // ADR-077: from the profile's LCOV tracefiles, likewise.
        "COVERAGE_LINES",
        "COVERAGE_BRANCHES",
        // ADR-075: the longest paths of the call graph.
        "CALL_CHAIN_DEPTH",
        "REALTIME_PATH_DEPTH",
        // ADR-078: the deepest stack along the same paths.
        "STACK_PATH_ESTIMATE",
    ];
    // Per file and profile, beside the file's S/P values, with their scope.
    let file_effective = [
        "M_UNRESOLVED_EXPANSION_COUNT",
        "PP_ACTIVE_BRANCH_COUNT",
        // ADR-063.
        "PP_VARIANT_COUNT",
        "PP_UNDEFINED_MACRO_COUNT",
        "M_REDEFINITION_COUNT",
        "M_UNUSED_COUNT",
        "INCLUDE_COUNT",
        "INCLUDE_FAN_OUT",
        "RECURSIVE_INCLUDE_COUNT",
        "INCLUDE_FAN_IN",
        "CIRCULAR_INCLUDE_COUNT",
        // ADR-051.
        "PUBLIC_API_COUNT",
        "STATIC_FUNCTION_RATIO",
        // ADR-055.
        "EXTERNAL_SYMBOL_COUNT",
        "DATA_COUPLING",
        "CONTROL_COUPLING",
        // ADR-060.
        "HEADER_COUPLING",
        "MACRO_COUPLING",
        // ADR-062.
        "TYPE_CYCLE_COUNT",
        // ADR-064.
        "FIXED_WIDTH_TYPE_RATIO",
        // ADR-068.
        "ISR_COUNT",
        // ADR-077.
        "COVERAGE_LINES",
        "COVERAGE_BRANCHES",
    ];
    // ADR-059: per struct/union definition and profile; the other record
    // values are in E too, beside their S values. ADR-062: the type graph's
    // record values, in I.
    let record_effective = [
        "TYPE_NESTING_DEPTH",
        "BIT_FIELD_COUNT",
        "TYPE_FAN_OUT",
        "TYPE_FAN_IN",
    ];
    // Per macro definition and profile (ADR-026, ADR-029, ADR-030, ADR-032),
    // with the two above.
    let macro_effective = [
        "M_REFERENCE_COUNT",
        "M_UNRESOLVED_EXPANSION_COUNT",
        "MACRO_TRACE_COVERAGE",
        "M_EXPANSION_TOKENS",
        "M_SOURCE_EXPANSION_RATIO",
        "M_EXPANSION_DEPTH",
        "M_CONTROL_CONTRIBUTION",
        "M_STATEMENT_CONTRIBUTION",
        "M_EXPRESSION_CONTRIBUTION",
        "M_SIDE_EFFECT_COUNT",
        "M_CONTINUATION_CONTRIBUTION",
    ];
    // Cross-profile statistics are output only on request (--profile-stats).
    let statistics = [
        "E_MAX",
        "E_MIN",
        "E_AVERAGE",
        "E_RANGE",
        "E_CONFIG_COUNT",
        "D_POSITIVE_COUNT",
        "D_NEGATIVE_COUNT",
    ];
    // ADR-079: per linked ELF file and profile.
    let artifact = ["TEXT_SIZE", "DATA_SIZE", "BSS_SIZE", "BINARY_SIZE"];
    // ADR-085: per file-scope variable and profile.
    let variable = [
        "VARIABLE_FUNCTION_COUNT",
        "VARIABLE_FILE_COUNT",
        "VARIABLE_WRITER_FILE_COUNT",
    ];
    assert!(variable.iter().all(|id| implemented.contains(*id)));
    assert!(artifact.iter().all(|id| implemented.contains(*id)));
    assert!(effective.iter().all(|id| implemented.contains(*id)));
    assert!(file_effective.iter().all(|id| implemented.contains(*id)));
    assert!(macro_effective.iter().all(|id| implemented.contains(*id)));
    assert!(statistics.iter().all(|id| implemented.contains(*id)));
    assert!(record_effective.iter().all(|id| implemented.contains(*id)));
    let source_only: BTreeSet<String> = implemented
        .iter()
        .filter(|id| {
            !effective.contains(&id.as_str())
                && !file_effective.contains(&id.as_str())
                && !macro_effective.contains(&id.as_str())
                && !record_effective.contains(&id.as_str())
                && !statistics.contains(&id.as_str())
                && !artifact.contains(&id.as_str())
                && !variable.contains(&id.as_str())
        })
        .cloned()
        .collect();
    assert_eq!(emitted, source_only);

    // With a build profile each function also carries E and D.
    let tree = capture_fixture::Fixture::new();
    let entry = json!([{
        "directory": root.canonicalize().unwrap().join("functions").to_str().unwrap(),
        "file": "ordinary.c",
        "arguments": ["clang", "-c", "ordinary.c"],
    }]);
    let database = tree.write("p/compile_commands.json", entry.to_string().as_bytes());
    let profiled = analyze_ok(&[
        "--root",
        root.to_str().unwrap(),
        "--compile-commands",
        database.to_str().unwrap(),
    ]);
    let file = &profiled["result"]["files"][0];
    let mut all = emitted.clone();
    for value in file["values"].as_array().unwrap() {
        let id = value["metric_id"].as_str().unwrap();
        if file_effective.contains(&id) {
            let scope = if matches!(
                id,
                "PP_UNDEFINED_MACRO_COUNT" | "M_REDEFINITION_COUNT" | "M_UNUSED_COUNT"
            ) {
                "M"
            } else if id.contains("INCLUDE")
                || matches!(
                    id,
                    "PUBLIC_API_COUNT"
                        | "STATIC_FUNCTION_RATIO"
                        | "EXTERNAL_SYMBOL_COUNT"
                        | "DATA_COUPLING"
                        | "CONTROL_COUPLING"
                        | "HEADER_COUPLING"
                        | "MACRO_COUPLING"
                        | "TYPE_CYCLE_COUNT"
                )
            {
                "I"
            } else if id.starts_with("COVERAGE_") {
                "EXT"
            } else {
                "E"
            };
            assert_eq!(value["scope"], scope, "{id}");
            assert_eq!(value["build_profile_id"], "p");
            all.insert(id.to_owned());
        }
    }
    for function in file["functions"].as_array().unwrap() {
        for value in function["values"].as_array().unwrap() {
            let id = value["metric_id"].as_str().unwrap();
            if effective.contains(&id) {
                let scope = match id {
                    "D_COMPLEXITY" | "D_MACRO_SHARE" | "D_CONDITION_SHARE" => "D",
                    "FAN_OUT"
                    | "FAN_IN"
                    | "RECURSIVE_CALL_COUNT"
                    | "HEAP_API_COUNT"
                    | "BLOCKING_CALL_COUNT"
                    | "CALL_CHAIN_DEPTH" => "I",
                    "REALTIME_PATH_DEPTH" => "EMB",
                    "STACK_ALLOCATION_ESTIMATE"
                    | "STACK_PATH_ESTIMATE"
                    | "COVERAGE_LINES"
                    | "COVERAGE_BRANCHES" => "EXT",
                    _ => "E",
                };
                assert_eq!(value["scope"], scope, "{id}");
                assert_eq!(value["build_profile_id"], "p");
                all.insert(id.to_owned());
            }
        }
    }
    let macro_entry = json!([{
        "directory": macros_root.canonicalize().unwrap().to_str().unwrap(),
        "file": "main.c",
        "arguments": ["clang", "-DCMD=1", "-Iinclude", "-I../outside", "-c", "main.c"],
    }]);
    let macro_database = tree.write(
        "m/compile_commands.json",
        macro_entry.to_string().as_bytes(),
    );
    let profiled_macros = analyze_ok(&[
        "--root",
        macros_root.to_str().unwrap(),
        "--compile-commands",
        macro_database.to_str().unwrap(),
        macros_file.to_str().unwrap(),
    ]);
    for definition in profiled_macros["result"]["files"][0]["macros"]
        .as_array()
        .unwrap()
    {
        for value in definition["values"].as_array().unwrap() {
            let id = value["metric_id"].as_str().unwrap();
            assert_eq!(value["scope"], "M", "{id}");
            assert_eq!(value["entity_kind"], "macro", "{id}");
            if macro_effective.contains(&id) {
                assert_eq!(value["build_profile_id"], "m");
                all.insert(id.to_owned());
            }
        }
    }
    // ADR-059: with a build profile each struct/union definition has its E.
    let shapes_root = root.join("record_shapes");
    let shapes_entry = json!([{
        "directory": shapes_root.canonicalize().unwrap().to_str().unwrap(),
        "file": "shapes.c",
        "arguments": ["clang", "-c", "shapes.c"],
    }]);
    let shapes_database = tree.write(
        "r/compile_commands.json",
        shapes_entry.to_string().as_bytes(),
    );
    // ADR-079: the sizes come from a linked ELF file of the profile.
    let image = tree.write(
        "image.elf",
        &elf_file::elf(
            2,
            &[(
                ".text",
                elf_file::PROGBITS,
                elf_file::ALLOC | elf_file::EXEC,
                4,
            )],
        ),
    );
    let profiled_records = analyze_ok(&[
        "--root",
        shapes_root.to_str().unwrap(),
        "--compile-commands",
        shapes_database.to_str().unwrap(),
        "--artifact",
        &format!("r={}", image.display()),
    ]);
    for value in profiled_records["result"]["artifacts"][0]["values"]
        .as_array()
        .unwrap()
    {
        let id = value["metric_id"].as_str().unwrap();
        assert_eq!(value["entity_kind"], "artifact", "{id}");
        assert_eq!(value["build_profile_id"], "r", "{id}");
        if artifact.contains(&id) {
            all.insert(id.to_owned());
        }
    }
    for definition in profiled_records["result"]["files"][0]["records"]
        .as_array()
        .unwrap()
    {
        for value in definition["values"].as_array().unwrap() {
            let id = value["metric_id"].as_str().unwrap();
            assert_eq!(value["entity_kind"], "record", "{id}");
            if value["scope"] == "E" || value["scope"] == "I" {
                assert_eq!(value["build_profile_id"], "r", "{id}");
                if record_effective.contains(&id) {
                    all.insert(id.to_owned());
                }
            } else {
                assert_eq!(value["scope"], "S", "{id}");
                assert_eq!(value["build_profile_id"], Value::Null, "{id}");
            }
        }
    }
    let variables_root = root.join("variables");
    let uses_entry = json!([{
        "directory": variables_root.canonicalize().unwrap().to_str().unwrap(),
        "file": "uses.c",
        "arguments": ["clang", "-c", "uses.c"],
    }]);
    let uses_database = tree.write("u/compile_commands.json", uses_entry.to_string().as_bytes());
    let profiled_variables = analyze_ok(&[
        "--root",
        variables_root.to_str().unwrap(),
        "--compile-commands",
        uses_database.to_str().unwrap(),
    ]);
    for value in profiled_variables["result"]["files"][0]["variables"][0]["values"]
        .as_array()
        .unwrap()
    {
        assert_eq!(value["build_profile_id"], "u");
        all.insert(value["metric_id"].as_str().unwrap().to_owned());
    }
    let without_statistics: BTreeSet<String> = implemented
        .iter()
        .filter(|id| !statistics.contains(&id.as_str()))
        .cloned()
        .collect();
    assert_eq!(all, without_statistics);

    let requested = analyze_ok(&[
        "--root",
        root.to_str().unwrap(),
        "--compile-commands",
        database.to_str().unwrap(),
        "--profile-stats",
    ]);
    for function in requested["result"]["files"][0]["functions"]
        .as_array()
        .unwrap()
    {
        for value in function["values"].as_array().unwrap() {
            let id = value["metric_id"].as_str().unwrap();
            if statistics.contains(&id) {
                // They span the profiles: no build profile.
                assert_eq!(value["build_profile_id"], Value::Null, "{id}");
                all.insert(id.to_owned());
            }
        }
    }
    assert_eq!(all, implemented);
}

/// 契約: docs/agent-integration.md §2.3。存在しないファイル、ルート外のファイル、
/// ファイル未指定は入力・使用法エラー（終了コード10）。
#[test]
fn bad_inputs_exit_with_10() {
    let outside = format!("{}/../../README.md", fixtures().display());
    let cases: [&[&str]; 3] = [&["no-such-file.c"], &[outside.as_str()], &[]];
    for args in cases {
        assert_eq!(analyze(args).status.code(), Some(10), "{args:?}");
    }
}

#[test]
fn retired_profile_input_option_is_not_exposed_by_the_cli() {
    let help = analyze(&["--help"]);
    assert!(help.status.success());
    let help = String::from_utf8(help.stdout).unwrap();
    assert!(help.contains("--source-list"));
    assert!(help.contains("--compile-commands"));
    assert!(!help.contains("--profile-inputs"));
    let rejected = analyze(&["--profile-inputs", "one.json", "main.c"]);
    assert_eq!(rejected.status.code(), Some(10));
    assert!(!rejected.stderr.is_empty());
}

/// `--jobs` takes a positive number (a usage error otherwise, exit 10, one error
/// envelope); the value does not change the result.
#[test]
fn jobs_must_be_a_positive_number() {
    for bad in ["0", "-1", "many", ""] {
        let output = analyze(&["--jobs", bad, "crlf.c"]);
        assert_eq!(output.status.code(), Some(10), "--jobs {bad:?}: {output:?}");
        let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(envelope["status"], "error");
        assert_eq!(envelope["error"]["code"], "usage_error");
    }
    let sequential = analyze(&["--jobs", "1", "crlf.c"]);
    let parallel = analyze(&["--jobs", "3", "crlf.c"]);
    assert_eq!(sequential.status.code(), Some(0), "{sequential:?}");
    assert!(sequential.stdout == parallel.stdout);
}
