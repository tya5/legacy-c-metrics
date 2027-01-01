//! ADR-117: `lcm impact --callers`. Expected values are derived by hand from the
//! sources below.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

// `state` is used by `reader` (which `middle` calls twice, and `top` calls
// `middle`), by `pong` (which calls `ping`, which calls `pong`) and by `cb`
// (only stored in `hook`). Only the profile `q` has `extra`, a caller of `top`.
const A: &str = "\
int state;
static void reader(void) { int x = state; (void)x; }
void middle(void) { reader(); reader(); }
void top(void) { middle(); }
void ping(int n);
void pong(int n) { state = n; ping(n); }
void ping(int n) { if (n) pong(n - 1); }
void cb(void) { state = 0; }
void (*hook)(void) = cb;
#ifdef EXTRA
void extra(void) { top(); }
#endif
";
// Another `reader`, which is not the one of a.c.
const B: &str = "\
static void reader(void) {}
void other(void) { reader(); }
";
const C: &str = "\
void top(void);
#if 0
void disabled(void) { top(); }
#endif
";

fn lcm(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap()
}

/// The project analyzed in the profiles `p` and `q`; the database.
fn analyzed(tree: &Fixture) -> String {
    let root = tree.0.to_str().unwrap().to_owned();
    for (name, text) in [("a.c", A), ("b.c", B), ("c.c", C)] {
        tree.write(name, text.as_bytes());
    }
    let mut profiles = Vec::new();
    for (name, options) in [("p", &[][..]), ("q", &["-DEXTRA"][..])] {
        let entries: Vec<Value> = ["a.c", "b.c", "c.c"]
            .iter()
            .map(|file| {
                let mut arguments = vec!["clang"];
                arguments.extend(options);
                arguments.extend(["-c", file]);
                json!({"directory": root, "file": file, "arguments": arguments})
            })
            .collect();
        let path = tree.write(
            &format!("{name}/compile_commands.json"),
            serde_json::to_string(&entries).unwrap().as_bytes(),
        );
        profiles.push(format!("{name}={}", path.to_str().unwrap()));
    }
    let db = tree.0.join("s.sqlite").to_str().unwrap().to_owned();
    let out = lcm(&[
        "analyze",
        "--no-cache",
        "--summary",
        "--root",
        &root,
        "--db",
        &db,
        "--compile-commands",
        &profiles[0],
        "--compile-commands",
        &profiles[1],
    ]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    db
}

fn impact(db: &str, options: &[&str]) -> Value {
    let mut args = vec!["impact", "--db", db];
    args.extend(options);
    let out = lcm(&args);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let mut json: Value = serde_json::from_slice(&out.stdout).unwrap();
    json["result"].take()
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap()
}

/// `PROFILE STEP PATH:SYMBOL <- CALLERS [uncompiled files]`, in the order of the
/// result within a step by symbol.
fn followed(result: &Value) -> Vec<String> {
    let list = result["callers"].as_array().unwrap();
    let order: Vec<(&str, u64, &str)> = list
        .iter()
        .map(|one| {
            let step = one["step"].as_u64().unwrap();
            (text(&one["build_profile_id"]), step, text(&one["path"]))
        })
        .collect();
    assert!(order.is_sorted(), "{order:?}");
    let mut lines: Vec<String> = list
        .iter()
        .map(|one| {
            let mut callers: Vec<String> = one["callers"]
                .as_array()
                .unwrap()
                .iter()
                .map(|caller| format!("{}:{}", text(&caller["path"]), text(&caller["symbol"])))
                .collect();
            callers.sort();
            let files: Vec<&str> = one["uncompiled_files"]
                .as_array()
                .unwrap()
                .iter()
                .map(text)
                .collect();
            format!(
                "{} {} {}:{} <- {} [{}]",
                text(&one["build_profile_id"]),
                one["step"],
                text(&one["path"]),
                text(&one["symbol"]),
                callers.join(" "),
                files.join(" ")
            )
        })
        .collect();
    lines.sort();
    lines
}

/// `PROFILE SYMBOL of the entity` of each `called_through_pointer`.
fn pointers(result: &Value) -> Vec<String> {
    let limits = result["limits"].as_array().unwrap();
    limits
        .iter()
        .filter(|limit| limit["reason"] == "called_through_pointer")
        .map(|limit| {
            let id: Value = serde_json::from_str(text(&limit["entity_id"])).unwrap();
            assert_eq!(id[0], "a.c");
            format!(
                "{} {} line {}",
                text(&limit["build_profile_id"]),
                text(&limit["symbol"]),
                id[1][0]
            )
        })
        .collect()
}

#[test]
fn the_callers_of_the_functions_of_a_variable_to_the_top() {
    let tree = Fixture::new();
    let db = analyzed(&tree);
    let result = impact(&db, &["--variable", "state", "--callers"]);
    assert_eq!(
        followed(&result),
        [
            "p 0 a.c:cb <-  []",
            "p 0 a.c:pong <- a.c:ping []",
            "p 0 a.c:reader <- a.c:middle []",
            "p 1 a.c:middle <- a.c:top []",
            "p 1 a.c:ping <- a.c:pong []",
            "p 2 a.c:top <-  [c.c]",
            "q 0 a.c:cb <-  []",
            "q 0 a.c:pong <- a.c:ping []",
            "q 0 a.c:reader <- a.c:middle []",
            "q 1 a.c:middle <- a.c:top []",
            "q 1 a.c:ping <- a.c:pong []",
            "q 2 a.c:top <- a.c:extra [c.c]",
            "q 3 a.c:extra <-  []",
        ]
    );
    assert_eq!(pointers(&result), ["p cb line 8", "q cb line 8"]);
    // Without `--callers` there is none, and the rest is the same.
    let plain = impact(&db, &["--variable", "state"]);
    assert_eq!(plain["callers"], Value::Null);
    assert_eq!(plain["rows"], result["rows"]);
    assert_eq!(plain["counts"], result["counts"]);
    assert_eq!(plain["uncompiled"], result["uncompiled"]);
}

#[test]
fn the_callers_of_a_function_to_the_top() {
    let tree = Fixture::new();
    let db = analyzed(&tree);
    let result = impact(&db, &["--function", "a.c:reader", "--callers"]);
    assert_eq!(
        followed(&result),
        [
            "p 0 a.c:reader <- a.c:middle []",
            "p 1 a.c:middle <- a.c:top []",
            "p 2 a.c:top <-  [c.c]",
            "q 0 a.c:reader <- a.c:middle []",
            "q 1 a.c:middle <- a.c:top []",
            "q 2 a.c:top <- a.c:extra [c.c]",
            "q 3 a.c:extra <-  []",
        ]
    );
    // The ID of the function a pointer may call, with and without `--callers`.
    for options in [
        &["--function", "cb", "--callers"][..],
        &["--function", "cb"],
    ] {
        let result = impact(&db, options);
        assert_eq!(pointers(&result), ["p cb line 8", "q cb line 8"]);
    }
}

#[test]
fn callers_in_html_and_not_in_csv() {
    let tree = Fixture::new();
    let db = analyzed(&tree);
    let args = ["impact", "--db", &db, "--variable", "state", "--callers"];
    let out = lcm(&[&args[..], &["--format", "html"]].concat());
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let html = String::from_utf8(out.stdout).unwrap();
    let table = html.split("<table id=\"callers\">").nth(1).unwrap();
    let table = table.split("</table>").next().unwrap();
    assert!(
        table.contains("<td>[]</td><td>called_through_pointer: used in a.c</td>"),
        "{table}"
    );
    assert!(table.contains("<td>uncompiled: c.c</td>"), "{table}");

    let out = lcm(&[&args[..], &["--format", "csv"]].concat());
    assert_eq!(out.status.code(), Some(10), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["error"]["code"], "conflicting_options");
}
