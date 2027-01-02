//! ADR-091 (Issue #93): a database entry whose file cannot be analyzed fails
//! only itself, and counts as a unit of its profile that is not complete. The
//! values are derived by hand from `A_C`: `f` has one caller, `caller` has one
//! callee, `struct s` has no user, nothing includes anything, and `read_both`
//! alone uses the variables `counter` (external) and `hidden` (internal).

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

const A_C: &str = "struct s { int x; };\n\
                   int f(void) { return 1; }\n\
                   int caller(void) { return f(); }\n\
                   int counter;\n\
                   static int hidden;\n\
                   int read_both(void) { return counter + hidden; }\n";

/// The project `root/a.c`, a file `outside.c` beside the root, and a database
/// of the entries `files`, relative to the root.
fn project(files: &[&str]) -> Fixture {
    let tree = Fixture::new();
    tree.write("root/a.c", A_C.as_bytes());
    tree.write("outside.c", b"int g(void) { return 0; }\n");
    let directory = tree.0.join("root").canonicalize().unwrap();
    let entries: Vec<Value> = files
        .iter()
        .map(|file| {
            json!({
                "directory": directory.to_str().unwrap(),
                "file": file,
                "arguments": ["clang", "-c", file],
            })
        })
        .collect();
    tree.write(
        "root/db/compile_commands.json",
        serde_json::to_string(&entries).unwrap().as_bytes(),
    );
    tree
}

fn lcm(tree: &Fixture, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .current_dir(tree.0.join("root"))
        .args(args)
        .output()
        .unwrap()
}

fn analyze(tree: &Fixture, more: &[&str]) -> Output {
    let mut args = vec![
        "analyze",
        "--no-cache",
        "--root",
        ".",
        "--compile-commands",
        "p=db/compile_commands.json",
    ];
    args.extend(more);
    lcm(tree, &args)
}

fn envelope(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|err| panic!("{err}: {out:?}"))
}

/// `(availability, value or reason)` of the metric in the profile's `scope`.
fn value(owner: &Value, metric: &str, scope: &str) -> (String, Value) {
    let value = owner["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|value| value["metric_id"] == metric && value["scope"] == scope)
        .unwrap_or_else(|| panic!("no {metric} in {scope}"));
    let availability = value["availability"].as_str().unwrap().to_owned();
    let found = if availability == "available" {
        value["value"].clone()
    } else {
        value["unavailable_reason"].clone()
    };
    (availability, found)
}

fn available(number: u64) -> (String, Value) {
    ("available".to_owned(), json!(number))
}

fn unavailable(availability: &str, reason: &str) -> (String, Value) {
    (availability.to_owned(), json!(reason))
}

/// The values of `a.c` that show whether every unit was analyzed: `FAN_IN` of
/// `f`, `INCLUDE_FAN_IN` of the file and `TYPE_FAN_IN` of `struct s`.
fn every_unit_values(result: &Value) -> [(String, Value); 3] {
    let file = &result["files"][0];
    let f = file["functions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|function| function["name"] == "f")
        .unwrap();
    [
        value(f, "FAN_IN", "I"),
        value(file, "INCLUDE_FAN_IN", "I"),
        value(&file["records"][0], "TYPE_FAN_IN", "I"),
    ]
}

#[test]
fn every_entry_usable_gives_every_value() {
    let tree = project(&["a.c"]);
    let out = analyze(&tree, &["--require-complete"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let envelope = envelope(&out);
    assert_eq!(envelope["status"], "complete");
    assert_eq!(
        every_unit_values(&envelope["result"]),
        [available(1), available(0), available(0)]
    );
    assert_eq!(users(&envelope["result"], "counter"), available(1));
}

#[test]
fn an_unusable_entry_fails_only_itself() {
    let tree = project(&["a.c", "gone.c", "../outside.c"]);
    let out = analyze(&tree, &["--db", "db/lcm.db"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let envelope = envelope(&out);
    assert_eq!(envelope["status"], "partial");

    let files: Vec<&str> = envelope["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["path"].as_str().unwrap())
        .collect();
    assert_eq!(files, ["a.c"]);

    let mut found: Vec<(&str, &str, &str, &str, &str)> = envelope["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            let message = d["message"].as_str().unwrap();
            (
                d["path"].as_str().unwrap(),
                d["severity"].as_str().unwrap(),
                d["code"].as_str().unwrap(),
                d["build_profile_id"].as_str().unwrap(),
                message.split_once(':').unwrap().0,
            )
        })
        .collect();
    found.sort_unstable();
    assert_eq!(
        found,
        [
            (
                "../outside.c",
                "error",
                "source_path_invalid",
                "p",
                "outside_root"
            ),
            ("gone.c", "error", "source_path_invalid", "p", "missing"),
        ]
    );

    let function = &envelope["result"]["files"][0]["functions"][1];
    assert_eq!(function["name"], "caller");
    assert_eq!(value(function, "E_COMPLEXITY", "E"), available(1));
    assert_eq!(value(function, "FAN_OUT", "I"), available(1));
    assert_eq!(
        every_unit_values(&envelope["result"]),
        [
            unavailable("unknown", "incomplete_call_graph"),
            unavailable("unknown", "incomplete_translation_unit"),
            unavailable("unknown", "incomplete_dependency_graph"),
        ]
    );

    // What is read back from the stored snapshot says the same.
    tree.write(
        "root/modules.toml",
        b"[[modules]]\nid = \"m\"\npaths = [\"*.c\"]\n",
    );
    let report = lcm(
        &tree,
        &[
            "report",
            "--db",
            "db/lcm.db",
            "--group-by",
            "module",
            "--config",
            "modules.toml",
            "--metric",
            "CIRCULAR_DEPENDENCY_COUNT",
        ],
    );
    assert_eq!(report.status.code(), Some(0), "{report:?}");
    let row = &self::envelope(&report)["result"]["rows"][0];
    assert_eq!(row["availability"], "unknown");
    assert_eq!(row["unavailable_reason"], "incomplete_dependency_graph");

    let summary = analyze(&tree, &["--db", "db/lcm.db", "--summary"]);
    assert_eq!(summary.status.code(), Some(0), "{summary:?}");
    let summary = self::envelope(&summary);
    assert_eq!(summary["status"], "partial");
    // ADR-106: the first is the one the envelope without the summary begins with.
    assert_eq!(
        summary["result"]["diagnostics"],
        json!([{
            "build_profile_id": "p", "severity": "error", "code": "source_path_invalid",
            "count": 2, "first": envelope["diagnostics"][0],
        }])
    );
}

/// `VARIABLE_FUNCTION_COUNT` of the variable of `a.c`.
fn users(result: &Value, name: &str) -> (String, Value) {
    let variable = result["files"][0]["variables"]
        .as_array()
        .unwrap()
        .iter()
        .find(|variable| variable["name"] == name)
        .unwrap();
    value(variable, "VARIABLE_FUNCTION_COUNT", "I")
}

#[test]
fn an_unusable_entry_may_use_an_external_variable() {
    let tree = project(&["a.c", "gone.c"]);
    let out = analyze(&tree, &["--db", "db/lcm.db"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let result = &envelope(&out)["result"];
    assert_eq!(
        users(result, "counter"),
        unavailable("unknown", "incomplete_symbol_references")
    );
    // Only a unit that reads the definition can use an internal one.
    assert_eq!(users(result, "hidden"), available(1));

    let impact = lcm(
        &tree,
        &["impact", "--db", "db/lcm.db", "--variable", "counter"],
    );
    assert_eq!(impact.status.code(), Some(0), "{impact:?}");
    assert_eq!(
        envelope(&impact)["result"]["limits"],
        json!([{
            "build_profile_id": "p",
            "reason": "incomplete_translation_unit",
            "path": "gone.c",
            "entity_id": null,
            "symbol": null,
            "variable": null,
            "side": null,
        }])
    );
}

#[test]
fn require_complete_refuses_a_profile_with_an_unusable_entry() {
    let tree = project(&["a.c", "gone.c"]);
    let out = analyze(&tree, &["--require-complete"]);
    assert_eq!(out.status.code(), Some(30), "{out:?}");
    let envelope = envelope(&out);
    assert_eq!(envelope["error"]["code"], "incomplete_result");
    assert_eq!(
        envelope["error"]["details"]["unusable_profiles"],
        json!(["p"])
    );
}

/// Issue #99: a file without read permission is unusable (`io`).
#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_read_is_unusable() {
    use std::fs::{Permissions, set_permissions};
    use std::os::unix::fs::PermissionsExt;

    /// Gives the permission back, also when an assertion fails.
    struct Unreadable(std::path::PathBuf);
    impl Drop for Unreadable {
        fn drop(&mut self) {
            set_permissions(&self.0, Permissions::from_mode(0o644)).unwrap();
        }
    }

    let tree = project(&["a.c", "secret.c"]);
    tree.write("root/secret.c", b"int h(void) { return 0; }\n");
    let secret = Unreadable(tree.0.join("root/secret.c"));
    set_permissions(&secret.0, Permissions::from_mode(0o000)).unwrap();

    let out = analyze(&tree, &[]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let chosen = envelope(&out);
    assert_eq!(chosen["status"], "partial");
    let diagnostics = chosen["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0]["code"], "source_path_invalid");
    assert_eq!(diagnostics[0]["path"], "secret.c");
    let message = diagnostics[0]["message"].as_str().unwrap();
    assert!(message.starts_with("io: "), "{message}");
    let result = &chosen["result"];
    assert_eq!(result["files"].as_array().unwrap().len(), 1);
    let function = &result["files"][0]["functions"][1];
    assert_eq!(function["name"], "caller");
    assert_eq!(value(function, "E_COMPLEXITY", "E"), available(1));
    assert_eq!(value(function, "FAN_OUT", "I"), available(1));

    let out = analyze(&tree, &["--require-complete"]);
    assert_eq!(out.status.code(), Some(30), "{out:?}");

    let out = analyze(&tree, &["a.c", "secret.c"]);
    assert_eq!(out.status.code(), Some(10), "{out:?}");
    let error = &envelope(&out)["error"];
    assert_eq!(error["code"], "source_path_invalid");
    assert_eq!(error["details"]["reason"], "io");
}

#[test]
fn a_named_file_or_a_database_without_a_usable_entry_is_refused() {
    let tree = project(&["a.c", "gone.c"]);
    tree.write("root/sources.txt", b"a.c\ngone.c\n");
    let refused = |out: Output| {
        assert_eq!(out.status.code(), Some(10), "{out:?}");
        let envelope = envelope(&out);
        assert_eq!(envelope["error"]["code"], "source_path_invalid");
        assert_eq!(envelope["error"]["details"]["reason"], "missing");
    };
    refused(analyze(&tree, &["a.c", "gone.c"]));
    refused(analyze(&project(&["gone.c"]), &[]));

    // A list's own error for a line it cannot read, as without this decision.
    let list = lcm(
        &tree,
        &["analyze", "--root", ".", "--source-list", "sources.txt"],
    );
    assert_eq!(list.status.code(), Some(10), "{list:?}");
    assert_eq!(envelope(&list)["error"]["code"], "source_list_io");
}

#[test]
fn an_excluded_unusable_entry_is_no_gap() {
    let tree = project(&["a.c", "gone.c"]);
    tree.write("root/lcm.toml", b"[analysis]\nexclude = [\"gone.c\"]\n");
    let out = analyze(&tree, &["--config", "lcm.toml", "--require-complete"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(envelope(&out)["diagnostics"], json!([]));
}
