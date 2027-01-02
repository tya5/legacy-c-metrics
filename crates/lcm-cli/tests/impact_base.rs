//! ADR-119: `lcm impact --base`. Expected values are derived by hand from the two
//! versions of the sources in each test.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

fn lcm(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap()
}

/// A version of a project: (path, text).
type Sources<'a> = &'a [(&'a str, &'a str)];
/// A profile: its name and compiler options.
type Profiles<'a> = &'a [(&'a str, &'a [&'a str])];

const P: Profiles = &[("p", &[])];

/// Analyze `sources` under `profiles` as the next snapshot of the database of
/// `tree`, in the directory `version`.
fn snapshot(tree: &Fixture, version: &str, sources: Sources, profiles: Profiles) {
    let root = tree.0.join(version).to_str().unwrap().to_owned();
    for (path, text) in sources {
        tree.write(&format!("{version}/{path}"), text.as_bytes());
    }
    let db = database(tree);
    let mut args: Vec<String> = [
        "analyze",
        "--no-cache",
        "--summary",
        "--root",
        &root,
        "--db",
        &db,
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    for (name, options) in profiles {
        let entries: Vec<Value> = sources
            .iter()
            .filter(|(path, _)| path.ends_with(".c"))
            .map(|(file, _)| {
                let mut arguments = vec!["clang"];
                arguments.extend(*options);
                arguments.extend(["-c", file]);
                json!({"directory": root, "file": file, "arguments": arguments})
            })
            .collect();
        let path = tree.write(
            &format!("{version}.{name}/compile_commands.json"),
            serde_json::to_string(&entries).unwrap().as_bytes(),
        );
        args.push("--compile-commands".to_owned());
        args.push(format!("{name}={}", path.to_str().unwrap()));
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = lcm(&args);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
}

fn database(tree: &Fixture) -> String {
    tree.0.join("s.sqlite").to_str().unwrap().to_owned()
}

/// Snapshots 1 and 2 of the two versions.
fn versions(before: Sources, after: Sources, profiles: Profiles) -> Fixture {
    let tree = Fixture::new();
    snapshot(&tree, "v1", before, profiles);
    snapshot(&tree, "v2", after, profiles);
    tree
}

fn run(tree: &Fixture, options: &[&str]) -> Output {
    let db = database(tree);
    let mut args = vec!["impact", "--db", &db];
    args.extend(options);
    lcm(&args)
}

fn result(tree: &Fixture, options: &[&str]) -> Value {
    let out = run(tree, options);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let mut json: Value = serde_json::from_slice(&out.stdout).unwrap();
    json["result"].take()
}

fn based(tree: &Fixture) -> Value {
    result(tree, &["--base", "1"])
}

fn list(value: &Value) -> &[Value] {
    value.as_array().unwrap()
}

fn word(value: &Value) -> &str {
    value.as_str().unwrap_or("-")
}

fn words(value: &Value) -> String {
    list(value).iter().map(word).collect::<Vec<_>>().join(",")
}

/// `ENTITY PATH:SYMBOL HOW PROFILES`.
fn changes(result: &Value) -> Vec<String> {
    list(&result["changes"])
        .iter()
        .map(|one| {
            format!(
                "{} {}:{} {} {}",
                word(&one["entity"]),
                word(&one["path"]),
                word(&one["symbol"]),
                words(&one["how"]),
                words(&one["build_profile_ids"])
            )
        })
        .collect()
}

/// `PROFILE CHANGED <- RELATION PATH:SYMBOL SIDES`, sorted.
fn rows(result: &Value) -> Vec<String> {
    let mut rows: Vec<String> = list(&result["rows"])
        .iter()
        .map(|row| {
            format!(
                "{} {} <- {} {}:{} {}",
                word(&row["build_profile_id"]),
                word(&row["changed"]["symbol"]),
                word(&row["relation"]),
                word(&row["path"]),
                word(&row["symbol"]),
                words(&row["sides"])
            )
        })
        .collect();
    rows.sort();
    rows
}

/// `SIDE PATH KIND SYMBOL`.
fn unfollowed(result: &Value) -> Vec<String> {
    list(&result["unfollowed"])
        .iter()
        .map(|one| {
            format!(
                "{} {} {} {}",
                word(&one["side"]),
                word(&one["path"]),
                word(&one["kind"]),
                word(&one["symbol"])
            )
        })
        .collect()
}

/// The rows as `--function` or `--variable` gives them: without what only `--base` adds.
fn plain_rows(result: &Value) -> Vec<Value> {
    list(&result["rows"])
        .iter()
        .map(|row| {
            let mut row = row.clone();
            row["changed"] = Value::Null;
            row["sides"] = Value::Null;
            row
        })
        .collect()
}

const USERS: &str = "\
int state;
int limit = 10;
void set(void) { state = 1; }
int get(void) { return state; }
void run(void) { set(); }
int over(int n) { return n > limit; }
";

#[test]
fn a_changed_body_has_the_rows_of_the_function() {
    let after = USERS.replace("state = 1", "state = 2");
    let tree = versions(&[("a.c", USERS)], &[("a.c", &after)], P);
    let result = based(&tree);
    assert_eq!(result["base_snapshot_id"], 1);
    assert_eq!(result["snapshot_id"], 2);
    assert_eq!(changes(&result), ["function a.c:set written,compiled p"]);
    assert_eq!(
        rows(&result),
        [
            "p set <- caller a.c:run base,head",
            "p set <- variable a.c:get base,head",
        ]
    );
    assert!(unfollowed(&result).is_empty(), "{result}");
    let alone = self::result(&tree, &["--function", "set"]);
    assert_eq!(plain_rows(&result), *list(&alone["rows"]));
    // Without `--base` what it adds is null.
    for key in ["base_snapshot_id", "changes", "unfollowed"] {
        assert_eq!(alone[key], Value::Null, "{key}");
    }
    for row in list(&alone["rows"]) {
        assert_eq!(
            (&row["changed"], &row["sides"]),
            (&Value::Null, &Value::Null)
        );
    }
}

#[test]
fn a_changed_initializer_has_the_rows_of_the_variable() {
    let after = USERS.replace("limit = 10", "limit = 20");
    let tree = versions(&[("a.c", USERS)], &[("a.c", &after)], P);
    let result = based(&tree);
    assert_eq!(changes(&result), ["variable a.c:limit compiled p"]);
    assert_eq!(rows(&result), ["p limit <- variable a.c:over base,head"]);
    // The definition is in `changes`, so it is not in `unfollowed` too.
    assert!(unfollowed(&result).is_empty(), "{result}");
    let alone = self::result(&tree, &["--variable", "limit"]);
    assert_eq!(plain_rows(&result), *list(&alone["rows"]));
}

#[test]
fn a_changed_macro_changes_the_functions_that_expand_it() {
    let source = "#include \"h.h\"\nint f(void) { return STEP; }\nint g(void) { return f(); }\n";
    let tree = versions(
        &[("a.c", source), ("h.h", "#define STEP 1\n")],
        &[("a.c", source), ("h.h", "#define STEP 2\n")],
        P,
    );
    let result = based(&tree);
    assert_eq!(changes(&result), ["function a.c:f compiled p"]);
    assert_eq!(rows(&result), ["p f <- caller a.c:g base,head"]);
    assert_eq!(
        unfollowed(&result),
        ["base h.h macro STEP", "head h.h macro STEP"]
    );
}

#[test]
fn a_removed_function_and_a_removed_write_reach_what_depended_on_them() {
    let before = "\
int state;
int mode;
void init(void) { state = 1; }
void tune(void) { mode = 1; }
int get(void) { return state; }
int which(void) { return mode; }
void boot(void) { init(); tune(); }
";
    let after = "\
int state;
int mode;
void tune(void) { }
int get(void) { return state; }
int which(void) { return mode; }
void boot(void) { tune(); }
";
    let tree = versions(&[("a.c", before)], &[("a.c", after)], P);
    let result = based(&tree);
    assert_eq!(
        changes(&result),
        [
            "function a.c:tune written,compiled p",
            "function a.c:init removed p",
            "function a.c:boot written,compiled p",
        ]
    );
    assert_eq!(
        rows(&result),
        [
            // `boot` still exists and called the removed function.
            "p init <- caller a.c:boot base",
            "p init <- variable a.c:get base",
            "p tune <- caller a.c:boot base,head",
            // Only before the change did `tune` write what `which` reads.
            "p tune <- variable a.c:which base",
        ]
    );
}

#[test]
fn an_initializer_that_still_uses_the_name_of_a_removed_variable() {
    let user = "extern int x;\nint *p = &x;\n";
    let tree = versions(
        &[("a.c", "int x;\n"), ("b.c", user)],
        &[("a.c", "\n"), ("b.c", user)],
        P,
    );
    let result = based(&tree);
    assert_eq!(changes(&result), ["variable a.c:x removed p"]);
    let rows = list(&result["rows"]);
    assert_eq!(rows.len(), 1, "{result}");
    assert_eq!(rows[0]["path"], "b.c");
    assert_eq!(rows[0]["entity_id"], Value::Null);
    assert_eq!(rows[0]["variable"], "x");
}

#[test]
fn comments_spaces_and_moved_lines_change_nothing() {
    let before = "\
void fail(const char *file, int line);
#define assert(x) ((x) ? (void)0 : fail(__FILE__, __LINE__))
int f(int n) { assert(n); return n; }
";
    let after = "\
void fail(const char *file, int line);
#define assert(x) ((x) ? (void)0 : fail(__FILE__, __LINE__))

// A comment moves the lines below it.
int f(int n) {
    assert(n);   /* and spaces */
    return n;
}
";
    let tree = versions(&[("a.c", before)], &[("a.c", after)], P);
    let result = based(&tree);
    assert!(changes(&result).is_empty(), "{result}");
    assert!(rows(&result).is_empty(), "{result}");
    assert!(unfollowed(&result).is_empty(), "{result}");
}

#[test]
fn changes_outside_functions_and_variables_are_unfollowed() {
    let before = "\
struct s { int a; };
enum e { A };
typedef int number;
#if 1
#endif
int keep(void) { return 0; }
";
    let after = "\
struct s { int a; int b; };
enum e { A, B };
typedef long number;
#if 2
#endif
int keep(void) { return 0; }
";
    let tree = versions(&[("a.c", before)], &[("a.c", after)], P);
    let result = based(&tree);
    assert!(changes(&result).is_empty(), "{result}");
    assert_eq!(
        unfollowed(&result),
        [
            "base a.c record s",
            "base a.c enum e",
            "base a.c other -",
            "base a.c other -",
            "head a.c record s",
            "head a.c enum e",
            "head a.c other -",
            "head a.c other -",
        ]
    );
}

#[test]
fn a_file_only_one_snapshot_has() {
    let keep = "int keep(void) { return 0; }\n";
    let tree = versions(
        &[("a.c", keep)],
        &[
            ("a.c", keep),
            ("c.c", "#define M 1\nint fresh(void) { return M; }\n"),
        ],
        P,
    );
    let result = based(&tree);
    assert_eq!(changes(&result), ["function c.c:fresh added p"]);
    assert_eq!(unfollowed(&result), ["head c.c macro M"]);
}

#[test]
fn only_the_profile_whose_compiled_text_changed_has_rows() {
    let before = "\
int f(void) {
#ifdef EXTRA
    return 1;
#else
    return 0;
#endif
}
int g(void) { return f(); }
";
    let after = before.replace("return 1", "return 2");
    let profiles: Profiles = &[("p", &[]), ("q", &["-DEXTRA"])];
    let tree = versions(&[("a.c", before)], &[("a.c", &after)], profiles);
    let result = based(&tree);
    assert_eq!(changes(&result), ["function a.c:f written,compiled q"]);
    assert_eq!(rows(&result), ["q f <- caller a.c:g base,head"]);
}

#[test]
fn the_profiles_and_options_that_cannot_be_compared() {
    let source = [("a.c", "int keep(void) { return 0; }\n")];
    let tree = Fixture::new();
    snapshot(&tree, "v1", &source, &[("p", &[]), ("old", &[])]);
    snapshot(&tree, "v2", &source, P);
    snapshot(&tree, "v3", &source, &[("q", &[])]);
    let result = result(&tree, &["--base", "1", "--snapshot", "2"]);
    let limit = list(&result["limits"])
        .iter()
        .find(|limit| limit["reason"] == "profile_in_one_snapshot")
        .unwrap();
    assert_eq!(limit["build_profile_id"], "old");
    assert_eq!(limit["side"], "base");
    for (options, exit, code) in [
        (
            &["--base", "2", "--snapshot", "3"][..],
            32,
            "base_snapshot_mismatch",
        ),
        (
            &["--base", "1", "--variable", "x"],
            10,
            "conflicting_options",
        ),
        (&["--base", "9"], 10, "snapshot_not_found"),
    ] {
        let out = run(&tree, options);
        assert_eq!(out.status.code(), Some(exit), "{out:?}");
        let json: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(json["error"]["code"], code, "{json}");
    }
}
