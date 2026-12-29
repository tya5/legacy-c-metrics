//! ADR-093 (Issue #96): after a unit that may not have recorded every file it
//! read, what the units known to read a header decide is not known there. The
//! values are derived by hand: `a.h` is read by `a.c` and `b.c` and its `LIMIT`
//! is used by `b.c` alone (the example of the Issue). `b.h` is read by `a.c`
//! alone, which uses `OTHER`, `helper` and `state` of it once each, never
//! `SPARE`, and skips `SKIPPED`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

const A_H: &str = "#define LIMIT 8\n";
const B_H: &str = "#define OTHER 2\n\
                   #define SPARE 3\n\
                   #if 0\n\
                   #define SKIPPED 4\n\
                   #endif\n\
                   static int state;\n\
                   static inline int helper(void) { return 0; }\n";
const A_C: &str = "#include \"a.h\"\n\
                   #include \"b.h\"\n\
                   int use_a(void) { return OTHER + helper() + state; }\n";
const B_C: &str = "#include \"a.h\"\n\
                   int use_b(void) { return LIMIT; }\n";

/// How the entry of `b.c` comes out.
#[derive(Clone, Copy)]
enum Second<'a> {
    /// `b.c` with this text.
    Source(&'a str),
    /// Its compile directory does not exist.
    NoDirectory,
    /// The entry names a file that does not exist.
    NoFile,
}

/// The result of analyzing `a.c` and the second entry.
fn analyze(second: Second) -> Value {
    let tree = Fixture::new();
    let text = match second {
        Second::Source(text) => text,
        Second::NoDirectory | Second::NoFile => B_C,
    };
    for (name, content) in [("a.h", A_H), ("b.h", B_H), ("a.c", A_C), ("b.c", text)] {
        tree.write(&format!("root/{name}"), content.as_bytes());
    }
    let root = tree.0.join("root").canonicalize().unwrap();
    let entry = |directory: &str, file: &str| json!({"directory": directory, "file": file, "arguments": ["clang", "-c", file]});
    let here = root.to_str().unwrap();
    let other = match second {
        Second::Source(_) => entry(here, "b.c"),
        Second::NoDirectory => entry(
            root.join("gone").to_str().unwrap(),
            root.join("b.c").to_str().unwrap(),
        ),
        Second::NoFile => entry(here, "gone.c"),
    };
    tree.write(
        "root/db/compile_commands.json",
        serde_json::to_string(&[entry(here, "a.c"), other])
            .unwrap()
            .as_bytes(),
    );
    let out = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .current_dir(&root)
        .args([
            "analyze",
            "--no-cache",
            "--root",
            ".",
            "--compile-commands",
            "p=db/compile_commands.json",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    serde_json::from_slice::<Value>(&out.stdout).unwrap()["result"].clone()
}

fn named<'a>(list: &'a Value, key: &str, name: &str) -> &'a Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|entry| entry[key] == name)
        .unwrap_or_else(|| panic!("no {name}"))
}

/// The value of the metric, or why it has none.
fn value(owner: &Value, metric: &str) -> Value {
    let value = owner["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|value| value["metric_id"] == metric && value["build_profile_id"] == "p")
        .unwrap_or_else(|| panic!("no {metric}"));
    match value["availability"].as_str().unwrap() {
        "available" => value["value"].clone(),
        _ => value["unavailable_reason"].clone(),
    }
}

/// `M_UNUSED_COUNT` of `a.h` and `M_REFERENCE_COUNT` of its `LIMIT`.
fn of_a_h(result: &Value) -> [Value; 2] {
    let file = named(&result["files"], "path", "a.h");
    [
        value(file, "M_UNUSED_COUNT"),
        value(named(&file["macros"], "name", "LIMIT"), "M_REFERENCE_COUNT"),
    ]
}

/// What `b.h` has that only the units known to read it decide:
/// `M_UNUSED_COUNT`, `M_REFERENCE_COUNT` of `OTHER` and of the skipped
/// `SKIPPED`, `FAN_IN` of `helper` and `VARIABLE_FUNCTION_COUNT` of `state`.
fn of_b_h(result: &Value) -> [Value; 5] {
    let file = named(&result["files"], "path", "b.h");
    let reference = |name| value(named(&file["macros"], "name", name), "M_REFERENCE_COUNT");
    [
        value(file, "M_UNUSED_COUNT"),
        reference("OTHER"),
        reference("SKIPPED"),
        value(named(&file["functions"], "name", "helper"), "FAN_IN"),
        value(
            named(&file["variables"], "name", "state"),
            "VARIABLE_FUNCTION_COUNT",
        ),
    ]
}

fn all_known() -> [Value; 5] {
    [
        json!(1),
        json!(1),
        json!("not_applicable"),
        json!(1),
        json!(1),
    ]
}

/// `b.h` after a unit that may not have recorded every file, for `reason`.
fn unseen(reason: &str) -> [Value; 5] {
    [
        json!(reason),
        json!(reason),
        json!(reason),
        json!("incomplete_call_graph"),
        json!("incomplete_symbol_references"),
    ]
}

#[test]
fn every_unit_analyzed_gives_every_value() {
    let result = analyze(Second::Source(B_C));
    assert_eq!(of_a_h(&result), [json!(0), json!(1)]);
    assert_eq!(of_b_h(&result), all_known());
}

#[test]
fn a_unit_that_read_nothing_known_hides_the_uses_of_every_header() {
    for second in [Second::NoDirectory, Second::NoFile] {
        let result = analyze(second);
        assert_eq!(
            of_a_h(&result),
            [json!("frontend_error"), json!("frontend_error")]
        );
        assert_eq!(of_b_h(&result), unseen("frontend_error"));
    }
}

#[test]
fn a_missing_header_or_a_preprocessor_error_hides_the_uses_too() {
    for (first_line, reason) in [
        ("#include \"nothere.h\"\n", "missing_header"),
        ("#include NOT_DEFINED\n", "frontend_error"),
    ] {
        let result = analyze(Second::Source(&format!("{first_line}{B_C}")));
        assert_eq!(of_a_h(&result), [json!(reason), json!(reason)]);
        assert_eq!(of_b_h(&result), unseen(reason));
    }
}

#[test]
fn an_error_after_every_file_was_read_stays_with_those_files() {
    let result = analyze(Second::Source(&format!("{B_C}int broken( {{\n")));
    assert_eq!(
        of_a_h(&result),
        [json!("frontend_error"), json!("frontend_error")]
    );
    assert_eq!(of_b_h(&result), all_known());
}
