//! ADR-100 (Issue #101): a function whose head the pre-expansion scan cannot read
//! (`effective_only`: its ID is only positions) is the same function on both sides
//! when its Clang name is. The expected values are derived by hand: `E_COMPLEXITY`
//! is 1 plus the `if`s and `?:`s of the body.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

/// Three wrapped public functions; `first` has the lines `body` before its return.
fn wrapped(body: &str, second: &str) -> String {
    format!(
        "#define API\n#define PUBLIC(type) type\n\n\
         API PUBLIC(int) first(int x)\n{{\n{body}    return 0;\n}}\n\n\
         API PUBLIC(int) {second}(int x)\n{{\n    if (x) {{ return 1; }}\n    return 0;\n}}\n\n\
         API PUBLIC(int) third(void)\n{{\n    return 0;\n}}\n"
    )
}

const ONE_IF: &str = "    if (x) { return 1; }\n";
const TWO_IFS: &str = "    if (x) { return 1; }\n    if (x > 1) { return 2; }\n";
const THREE_IFS: &str =
    "    if (x) { return 1; }\n    if (x > 1) { return 2; }\n    if (x > 2) { return 3; }\n";

/// One database with a snapshot of `code.c` per source, in order, analyzed once for
/// each `(profile, define)`.
fn snapshots(profiles: &[(&str, &str)], sources: &[&str]) -> (Fixture, String) {
    let tree = Fixture::new();
    let db = tree.0.join("m.sqlite").to_str().unwrap().to_owned();
    for (number, source) in sources.iter().enumerate() {
        let side = format!("side{number}");
        tree.write(&format!("{side}/code.c"), source.as_bytes());
        let root = tree.0.join(&side).canonicalize().unwrap();
        let mut args: Vec<String> = ["analyze", "--no-cache", "--db", &db, "--root"]
            .map(str::to_owned)
            .to_vec();
        args.push(root.to_str().unwrap().to_owned());
        for (profile, define) in profiles {
            let database = tree.write(
                &format!("{side}-{profile}.json"),
                json!([{
                    "directory": root.to_str().unwrap(),
                    "file": "code.c",
                    "arguments": ["clang", define, "-c", "code.c"],
                }])
                .to_string()
                .as_bytes(),
            );
            args.push("--compile-commands".to_owned());
            args.push(format!("{profile}={}", database.to_str().unwrap()));
        }
        let out = lcm(&args.iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!(out.status.code(), Some(0), "{out:?}");
    }
    (tree, db)
}

fn lcm(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap()
}

/// The `E_COMPLEXITY` rows of snapshot `head` against snapshot 1.
fn compared(db: &str, head: &str) -> Vec<Value> {
    let out = lcm(&[
        "compare",
        "--db",
        db,
        "--base",
        "1",
        "--head",
        head,
        "--metric",
        "E_COMPLEXITY",
    ]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    envelope["result"]["rows"].as_array().unwrap().clone()
}

/// (symbol, delta type, base value, head value) of each row.
fn short(rows: &[Value]) -> Vec<(&str, &str, Value, Value)> {
    rows.iter()
        .map(|row| {
            (
                row["symbol"].as_str().unwrap(),
                row["delta_type"].as_str().unwrap(),
                row["base_value"].clone(),
                row["head_value"].clone(),
            )
        })
        .collect()
}

#[test]
fn moved_wrapped_functions_are_compared_with_themselves() {
    let (tree, db) = snapshots(
        &[("p", "-DP")],
        &[
            &wrapped(TWO_IFS, "second"),
            &wrapped(ONE_IF, "second"),
            &wrapped(THREE_IFS, "second"),
        ],
    );
    // One `if` less or more: only `first` is a row, though every ID below moved.
    assert_eq!(
        short(&compared(&db, "2")),
        [("first", "modified", json!(3), json!(2))]
    );
    assert_eq!(
        short(&compared(&db, "3")),
        [("first", "modified", json!(3), json!(4))]
    );

    let config = tree.write(
        "lcm.toml",
        b"[[gate.rules]]\nmetric = \"E_COMPLEXITY\"\nentity = \"function\"\nmax = 0\n",
    );
    let gate = |head: &str, exit: i32| -> Vec<(String, String)> {
        let out = lcm(&[
            "gate",
            "--db",
            &db,
            "--config",
            config.to_str().unwrap(),
            "--snapshot",
            head,
            "--base",
            "1",
        ]);
        assert_eq!(out.status.code(), Some(exit), "{out:?}");
        let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
        let mut found: Vec<(String, String)> = envelope["result"]["violations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|violation| {
                let text = |key: &str| violation[key].as_str().unwrap().to_owned();
                (text("symbol"), text("status"))
            })
            .collect();
        // Their order is that of the IDs, which hold the line numbers.
        found.sort();
        found
    };
    let statuses = |first: &str| {
        [
            ("first", first),
            ("second", "existing"),
            ("third", "existing"),
        ]
        .map(|(symbol, status)| (symbol.to_owned(), status.to_owned()))
    };
    assert_eq!(gate("2", 0), statuses("existing"));
    assert_eq!(gate("3", 30), statuses("worsened"));
}

#[test]
fn another_name_at_the_same_position_is_another_function() {
    // `second` and `other` have one ID; the head's row of it comes first.
    let (_tree, db) = snapshots(
        &[("p", "-DP")],
        &[&wrapped(ONE_IF, "second"), &wrapped(ONE_IF, "other")],
    );
    assert_eq!(
        short(&compared(&db, "2")),
        [
            ("other", "added", Value::Null, json!(2)),
            ("second", "removed", json!(2), Value::Null),
        ]
    );
}

#[test]
fn the_functions_one_macro_makes_are_matched_each_by_its_name() {
    let source = "#define PAIR(a, b) int a(void) { return 0; } \\\n    \
                  int b(int x) { return x ? 1 : 0; }\nPAIR(left, right)\n";
    // With two profiles each function has a record per profile.
    for profiles in [&[("a", "-DA")][..], &[("a", "-DA"), ("b", "-DB")]] {
        let (_tree, db) = snapshots(profiles, &[source, &format!("\n{source}")]);
        assert_eq!(compared(&db, "2"), Vec::<Value>::new(), "{profiles:?}");
    }
}

#[test]
fn a_name_two_functions_have_is_not_matched() {
    let source = "#define API\n#define PUBLIC(type) type\n\
                  #ifdef A\nAPI PUBLIC(int) pick(void)\n{\n    return 1;\n}\n\
                  #else\nAPI PUBLIC(int) pick(void)\n{\n    return 2;\n}\n#endif\n";
    let (_tree, db) = snapshots(
        &[("a", "-DA"), ("b", "-DB")],
        &[source, &format!("\n{source}")],
    );
    let rows = compared(&db, "2");
    // Two records, each with a value in both profiles, removed and added.
    assert_eq!(rows.len(), 8, "{rows:?}");
    for row in &rows {
        assert_eq!(row["ambiguous"], true, "{row}");
        assert_eq!(row["candidates"].as_array().unwrap().len(), 2, "{row}");
    }
}

/// 契約: ADR-120。同じ名前を2つの条件アームが定義し、両方の頭が変われば、どれがどれか決まら
/// ないので`removed`と`added`（相手側の2つが候補）。片方の頭だけが変われば、残った一つずつを
/// 名前で対応させる。
#[test]
fn arms_of_one_name_are_matched_only_when_one_is_left() {
    let arms = |first: &str, second: &str, body: &str| {
        format!(
            "#ifdef A\n{first}(int x) {{ if (x) {{ return 1; }} {body}return 0; }}\n\
             #else\n{second}(int x) {{ {body}return 0; }}\n#endif\n"
        )
    };
    let more = "if (x > 1) { return 2; } ";
    let (_tree, db) = snapshots(
        &[("p", "-DA")],
        &[
            &arms("int pick", "short pick", ""),
            &arms("long pick", "char pick", more),
            &arms("long pick", "short pick", more),
        ],
    );
    // (delta type, base value, head value, number of candidates), sorted.
    let rows = |head: &str| {
        let out = lcm(&[
            "compare",
            "--db",
            &db,
            "--base",
            "1",
            "--head",
            head,
            "--metric",
            "S_COMPLEXITY",
        ]);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
        let mut rows: Vec<String> = envelope["result"]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["entity"] == "function")
            .map(|row| {
                format!(
                    "{} {} {} {}",
                    row["delta_type"].as_str().unwrap(),
                    row["base_value"],
                    row["head_value"],
                    row["candidates"].as_array().map_or(0, Vec::len)
                )
            })
            .collect();
        rows.sort();
        rows
    };
    assert_eq!(
        rows("2"),
        [
            "added null 2 2",
            "added null 3 2",
            "removed 1 null 2",
            "removed 2 null 2",
        ]
    );
    assert_eq!(rows("3"), ["modified 1 2 0", "modified 2 3 0"]);
}
