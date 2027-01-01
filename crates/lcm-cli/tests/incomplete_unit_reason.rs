//! ADR-115 (Issue #120): a macro or include value that another unit's failure
//! withholds says `incomplete_translation_unit`; one the file's own unit's
//! failure withholds keeps that failure's reason. The summary counts the units
//! that are not complete. Every expected value is derived by hand from the
//! sources written here.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

const H_H: &str = "#define SHARED 1\n";
const GOOD: &str = "#include \"h.h\"\n\
                    #define OWN_A 1\n\
                    int a(void) { return SHARED + OWN_A; }\n";
/// A semantic error: the unit fails, but records every file it reads.
const BAD: &str = "#include \"h.h\"\n\
                   #define OWN_B 1\n\
                   int b(void) { return OWN_B + missing; }\n";

/// An entry of a database: the file and the options before it.
type Entry<'a> = (&'a str, &'a [&'a str]);

/// `(the envelope of the analysis, the envelope of its summary)` of the
/// `files` analyzed in the profiles, each with its entries.
fn analyze(files: &[(&str, &str)], profiles: &[(&str, &[Entry])]) -> (Value, Value) {
    let tree = Fixture::new();
    for (name, source) in files {
        tree.write(&format!("root/{name}"), source.as_bytes());
    }
    let root = tree.0.join("root").canonicalize().unwrap();
    let mut args = vec![
        "analyze".to_owned(),
        "--no-cache".into(),
        "--root".into(),
        ".".into(),
    ];
    for (profile, entries) in profiles {
        let entries: Vec<Value> = entries
            .iter()
            .map(|(file, options)| {
                let mut arguments = vec!["clang", "-c"];
                arguments.extend(*options);
                arguments.push(file);
                json!({"directory": root, "file": file, "arguments": arguments})
            })
            .collect();
        let database = tree.write(
            &format!("{profile}/compile_commands.json"),
            serde_json::to_string(&entries).unwrap().as_bytes(),
        );
        args.push("--compile-commands".into());
        args.push(format!("{profile}={}", database.display()));
    }
    let run = |more: &[&str]| -> Value {
        let out = Command::new(env!("CARGO_BIN_EXE_lcm"))
            .current_dir(&root)
            .args(&args)
            .args(more)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let db = tree.0.join("s.sqlite");
    (run(&[]), run(&["--db", db.to_str().unwrap(), "--summary"]))
}

fn named<'a>(list: &'a Value, key: &str, name: &str) -> &'a Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|entry| entry[key] == name)
        .unwrap_or_else(|| panic!("no {name}"))
}

/// The value of the metric in the profile, or why it has none.
fn value(owner: &Value, metric: &str, profile: &str) -> Value {
    let value = owner["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|value| value["metric_id"] == metric && value["build_profile_id"] == profile)
        .unwrap_or_else(|| panic!("no {metric}"));
    match value["availability"].as_str().unwrap() {
        "available" => value["value"].clone(),
        availability => json!(format!(
            "{availability}/{}",
            value["unavailable_reason"].as_str().unwrap()
        )),
    }
}

fn file<'a>(analysis: &'a Value, path: &str) -> &'a Value {
    named(&analysis["result"]["files"], "path", path)
}

/// `M_UNUSED_COUNT` of the file and `M_REFERENCE_COUNT` of its macro.
fn macros(analysis: &Value, path: &str, name: &str, profile: &str) -> [Value; 2] {
    let file = file(analysis, path);
    [
        value(file, "M_UNUSED_COUNT", profile),
        value(
            named(&file["macros"], "name", name),
            "M_REFERENCE_COUNT",
            profile,
        ),
    ]
}

/// The include values of the file: the two that the units that read it agree
/// on, then those that need every unit.
fn includes(analysis: &Value, path: &str, profile: &str) -> [Value; 6] {
    [
        "INCLUDE_COUNT",
        "INCLUDE_FAN_OUT",
        "RECURSIVE_INCLUDE_COUNT",
        "INCLUDE_FAN_IN",
        "CIRCULAR_INCLUDE_COUNT",
        "HEADER_COUPLING",
    ]
    .map(|metric| value(file(analysis, path), metric, profile))
}

const FRONTEND: &str = "not_available/frontend_error";
const HEADER: &str = "not_available/missing_header";
const OTHER: &str = "unknown/incomplete_translation_unit";

fn incomplete(count: u64, first: &str) -> Value {
    json!([{"build_profile_id": "p", "count": count, "first": first}])
}

/// The failed unit's own file keeps its reason; what its failure withholds of
/// the other file and of the header it read says that another unit failed. The
/// counts of the header's own directives are of the units that read it, and keep
/// their reason.
#[test]
fn another_units_failure_has_a_reason_of_its_own() {
    let (found, summary) = analyze(
        &[("h.h", H_H), ("a.c", GOOD), ("b.c", BAD)],
        &[("p", &[("a.c", &[]), ("b.c", &[])])],
    );
    assert_eq!(macros(&found, "b.c", "OWN_B", "p"), [FRONTEND; 2]);
    assert_eq!(includes(&found, "b.c", "p"), [FRONTEND; 6]);
    assert_eq!(macros(&found, "h.h", "SHARED", "p"), [OTHER; 2]);
    assert_eq!(
        includes(&found, "h.h", "p"),
        [FRONTEND, FRONTEND, OTHER, OTHER, OTHER, OTHER]
    );
    // `a.c` is read by its own unit alone; only the whole graph is not known.
    assert_eq!(macros(&found, "a.c", "OWN_A", "p"), [json!(0), json!(1)]);
    assert_eq!(
        includes(&found, "a.c", "p"),
        [
            json!(1),
            json!(1),
            json!(OTHER),
            json!(OTHER),
            json!(OTHER),
            json!(OTHER)
        ]
    );
    assert_eq!(
        summary["result"]["incomplete_translation_units"],
        incomplete(1, "b.c")
    );
}

/// A file that another unit also read, and failed in first: its own unit's
/// reason wins.
#[test]
fn the_files_own_failure_wins_over_another_units() {
    let (found, summary) = analyze(
        &[
            ("a.c", "#include \"z.c\"\nint x = missing;\n"),
            (
                "z.c",
                "#define Z 1\n#ifdef OWN\n#include \"nope.h\"\n#endif\n",
            ),
        ],
        &[("p", &[("a.c", &[]), ("z.c", &["-DOWN"])])],
    );
    assert_eq!(macros(&found, "z.c", "Z", "p"), [HEADER; 2]);
    // The directive counts are the first failed reader's (ADR-035).
    assert_eq!(
        includes(&found, "z.c", "p"),
        [FRONTEND, FRONTEND, HEADER, HEADER, HEADER, HEADER]
    );
    assert_eq!(
        summary["result"]["incomplete_translation_units"],
        incomplete(2, "a.c")
    );
}

/// A database entry that cannot be analyzed is another unit for every file.
#[test]
fn an_unusable_entry_is_another_unit() {
    let (found, summary) = analyze(
        &[("h.h", H_H), ("a.c", GOOD)],
        &[("p", &[("a.c", &[]), ("gone.c", &[])])],
    );
    assert_eq!(macros(&found, "h.h", "SHARED", "p"), [OTHER; 2]);
    assert_eq!(macros(&found, "a.c", "OWN_A", "p"), [json!(0), json!(1)]);
    assert_eq!(value(file(&found, "a.c"), "INCLUDE_FAN_IN", "p"), OTHER);
    assert_eq!(
        summary["result"]["incomplete_translation_units"],
        incomplete(1, "gone.c")
    );
}

/// A unit that may not have recorded every file it read (ADR-093): the header it
/// is not known to have read is not known to be unused by it.
#[test]
fn a_unit_that_did_not_read_everything_is_another_unit() {
    let (found, _) = analyze(
        &[
            ("h.h", H_H),
            ("a.c", GOOD),
            ("b.c", "#define OWN_B 1\n#include \"nope.h\"\n"),
        ],
        &[("p", &[("a.c", &[]), ("b.c", &[])])],
    );
    assert_eq!(macros(&found, "h.h", "SHARED", "p"), [OTHER; 2]);
    assert_eq!(macros(&found, "b.c", "OWN_B", "p"), [HEADER; 2]);
}

/// Without a failure no value has the reason and the list is empty; with one in
/// one profile, only that profile has it and is listed.
#[test]
fn only_the_profile_with_a_failure_has_the_reason() {
    let either = "#include \"h.h\"\n\
                  #ifdef BREAK\n\
                  int c = missing;\n\
                  #endif\n";
    let (found, summary) = analyze(
        &[("h.h", H_H), ("a.c", GOOD), ("b.c", either)],
        &[
            ("p", &[("a.c", &[]), ("b.c", &[])]),
            ("q", &[("a.c", &[]), ("b.c", &["-DBREAK"])]),
        ],
    );
    assert_eq!(macros(&found, "h.h", "SHARED", "p"), [json!(0), json!(1)]);
    assert_eq!(macros(&found, "h.h", "SHARED", "q"), [OTHER; 2]);
    assert_eq!(
        summary["result"]["incomplete_translation_units"],
        json!([{"build_profile_id": "q", "count": 1, "first": "b.c"}])
    );

    let (found, summary) = analyze(&[("h.h", H_H), ("a.c", GOOD)], &[("p", &[("a.c", &[])])]);
    assert_eq!(summary["result"]["incomplete_translation_units"], json!([]));
    assert!(!found.to_string().contains("incomplete_translation_unit"));
}

/// `first` is the first in input order, which is the order of the database.
#[test]
fn the_first_unit_is_the_first_in_input_order() {
    let (_, summary) = analyze(
        &[("h.h", H_H), ("b.c", BAD), ("c.c", "int d = missing;\n")],
        &[("p", &[("c.c", &[]), ("b.c", &[])])],
    );
    assert_eq!(
        summary["result"]["incomplete_translation_units"],
        incomplete(2, "c.c")
    );
}
