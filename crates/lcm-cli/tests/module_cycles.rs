//! ADR-057: `CIRCULAR_DEPENDENCY_COUNT` of `lcm report --group-by module`, built from the
//! stored include, call and `address`/`data` edges. The expected values are hand-derived
//! in `tests/fixtures/c/module_cycles/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;
#[path = "support/csv_table.rs"]
mod csv_table;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

fn project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/module_cycles")
}

/// A compilation database of `files`.
fn database(tree: &Fixture, name: &str, files: &[&str]) -> String {
    let entries: Vec<Value> = files
        .iter()
        .map(|file| {
            json!({
                "directory": project().to_str().unwrap(),
                "file": file,
                "arguments": ["clang", "-I.", "-c", file],
            })
        })
        .collect();
    tree.write(
        &format!("{name}/compile_commands.json"),
        serde_json::to_string(&entries).unwrap().as_bytes(),
    )
    .to_str()
    .unwrap()
    .to_owned()
}

fn lcm(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap()
}

/// The three profiles of the fixture analyzed into a database: `a` has every file but
/// `bad/bad.c`; `b` lacks also `call_b/b.c`; `c` has the two include modules and `bad/bad.c`,
/// whose header is missing.
fn analyzed(tree: &Fixture) -> String {
    let everything = [
        "inc_a/a.c",
        "inc_b/b.c",
        "call_a/a.c",
        "call_b/b.c",
        "x/x.c",
        "y/y.c",
        "z/z.c",
        "top/t.c",
        "leaf/l.c",
        "lone/n.c",
        "p/p.c",
        "u/u.c",
        "q/q.c",
    ];
    let a = database(tree, "a", &everything);
    let b = database(
        tree,
        "b",
        &everything
            .iter()
            .copied()
            .filter(|file| *file != "call_b/b.c")
            .collect::<Vec<_>>(),
    );
    let c = database(tree, "c", &["inc_a/a.c", "inc_b/b.c", "bad/bad.c"]);
    let db = tree.0.join("m.sqlite");
    let out = lcm(&[
        "analyze",
        "--cache-dir",
        tree.0.join("cache").to_str().unwrap(),
        "--root",
        project().to_str().unwrap(),
        "--db",
        db.to_str().unwrap(),
        "--compile-commands",
        &format!("a={a}"),
        "--compile-commands",
        &format!("b={b}"),
        "--compile-commands",
        &format!("c={c}"),
    ]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    db.to_str().unwrap().to_owned()
}

fn report(db: &str, extra: &[&str]) -> Output {
    let config = project().join("lcm.toml");
    let mut all = vec![
        "report",
        "--db",
        db,
        "--group-by",
        "module",
        "--config",
        config.to_str().unwrap(),
        "--metric",
        "CIRCULAR_DEPENDENCY_COUNT",
    ];
    all.extend(extra);
    lcm(&all)
}

/// `module profile | count | cycle modules | edges`, the edges as `to:kind+kind`.
fn summary(row: &Value) -> String {
    let strings = |value: &Value| -> Vec<String> {
        value
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item.as_str().unwrap().to_owned())
            .collect()
    };
    let evidence = &row["evidence"];
    let cycle = if evidence["cycle_modules"].is_null() {
        "-".to_owned()
    } else {
        format!("[{}]", strings(&evidence["cycle_modules"]).join(","))
    };
    let edges: Vec<String> = evidence["edges"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|edge| {
            format!(
                "{}:{}",
                edge["module"].as_str().unwrap(),
                strings(&edge["kinds"]).join("+")
            )
        })
        .collect();
    format!(
        "{} {} | {} | {cycle} | {}",
        row["group"]["module"].as_str().unwrap(),
        row["group"]["build_profile_id"].as_str().unwrap(),
        row["stats"]["sum"],
        edges.join(" "),
    )
    .trim_end()
    .to_owned()
}

/// The hand-derived rows: per module, `count | [cycle modules] | edges` in the profiles a and b.
const DERIVED: [(&str, &str, &str); 13] = [
    ("bad", "0 | [] |", "0 | [] |"),
    ("call_a", "1 | [call_a,call_b] | call_b:call", "0 | [] |"),
    ("call_b", "1 | [call_a,call_b] | call_a:call", "0 | [] |"),
    (
        "inc_a",
        "1 | [inc_a,inc_b] | inc_b:include",
        "1 | [inc_a,inc_b] | inc_b:include",
    ),
    (
        "inc_b",
        "1 | [inc_a,inc_b] | inc_a:include",
        "1 | [inc_a,inc_b] | inc_a:include",
    ),
    ("leaf", "0 | [] |", "0 | [] |"),
    ("lone", "0 | [] |", "0 | [] |"),
    ("p", "0 | [] |", "0 | [] |"),
    ("q", "0 | [] | p:call", "0 | [] | p:call"),
    (
        "top",
        "0 | [] | leaf:include+call",
        "0 | [] | leaf:include+call",
    ),
    ("x", "2 | [x,y,z] | y:data", "2 | [x,y,z] | y:data"),
    ("y", "2 | [x,y,z] | z:address", "2 | [x,y,z] | z:address"),
    ("z", "2 | [x,y,z] | x:data", "2 | [x,y,z] | x:data"),
];

/// 契約: ADR-057。構成ごとのモジュールのグラフで、同じ強連結成分にあるほかのモジュールの数。
/// 循環は、include（`inc_a`と`inc_b`）、call（`call_a`と`call_b`）、data・addressを経る3モジュール
/// （`x`→`y`: data、`y`→`z`: address、`z`→`x`: data）。循環のないモジュールは0（`top`→`leaf`は
/// includeとcallの2種類の辺）。どのモジュールにも属さない`u/u.c`を経る`p`→`u`→`q`→`p`は辺に
/// ならず、`q`→`p`だけが残る。`missing_build_profile`の`call_b/b.c`がない構成`b`は、その
/// callの辺がなく、値は`unknown`にならない。`missing_header`の`bad/bad.c`がある構成`c`は、
/// すべてのモジュールが`unknown/incomplete_dependency_graph`で、辺も循環も出さない。
#[test]
fn modules_in_a_cycle_count_the_others_of_their_component() {
    let tree = Fixture::new();
    let db = analyzed(&tree);
    let out = report(&db, &[]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(envelope["status"], "complete");
    assert_eq!(
        envelope["diagnostics"][0]["message"],
        "1 files belong to no module and are in no group; the first is u/u.c"
    );
    let rows = envelope["result"]["rows"].as_array().unwrap();
    let expected: Vec<String> = DERIVED
        .iter()
        .flat_map(|(module, a, b)| {
            [
                format!("{module} a | {a}"),
                format!("{module} b | {b}"),
                format!("{module} c | null | - |"),
            ]
        })
        .collect();
    assert_eq!(rows.iter().map(summary).collect::<Vec<_>>(), expected);
    for row in rows {
        assert_eq!(row["group"]["scope"], "I");
        assert_eq!(row["group"]["entity"], "module");
        assert_eq!(row["group"]["path"], Value::Null);
        let profile = row["group"]["build_profile_id"].as_str().unwrap();
        let evidence = &row["evidence"];
        // The files of the modules in the profile: the measured ones, the one the profile cannot
        // build and the ones it does not list (`bad/bad.c` and `call_b/b.c` are not in `a`/`b`).
        let counts = (
            &evidence["measured_count"],
            &evidence["not_available_count"],
            &evidence["excluded_count"],
        );
        match profile {
            "a" => assert_eq!(counts, (&json!(15), &json!(0), &json!(1)), "{row}"),
            "b" => assert_eq!(counts, (&json!(14), &json!(0), &json!(2)), "{row}"),
            _ => {
                assert_eq!(counts, (&json!(4), &json!(1), &json!(11)), "{row}");
                assert_eq!(row["availability"], "unknown");
                assert_eq!(row["unavailable_reason"], "incomplete_dependency_graph");
                assert_eq!(row["stats"], json!({"entity_count": null, "sum": null}));
            }
        }
    }

    // `--worst-profile` takes the module's own greatest value; the profile `c` has none.
    let worst = report(&db, &["--worst-profile"]);
    let worst: Value = serde_json::from_slice(&worst.stdout).unwrap();
    for row in worst["result"]["rows"].as_array().unwrap() {
        assert_eq!(
            row["worst_profile"],
            json!([{
                "metric_id": "CIRCULAR_DEPENDENCY_COUNT",
                "stat": "sum",
                "value": null,
                "availability": "unknown",
                "unavailable_reason": "incomplete_dependency_graph",
                "build_profile_id": "c",
            }])
        );
    }

    // The CSV keeps the arrays as JSON text in the two evidence columns.
    let csv = report(&db, &["--format", "csv"]);
    assert_eq!(csv.status.code(), Some(0), "{csv:?}");
    let table = csv_table::parse(&csv.stdout);
    let at = |module: &str, profile: &str| {
        table
            .column("group_module")
            .iter()
            .zip(table.column("build_profile_id"))
            .position(|(m, p)| *m == module && p == profile)
            .unwrap()
    };
    let cycles = table.column("CIRCULAR_DEPENDENCY_COUNT_evidence_cycle_modules");
    let edges = table.column("CIRCULAR_DEPENDENCY_COUNT_evidence_edges");
    assert_eq!(cycles[at("x", "a")], r#"["x","y","z"]"#);
    assert_eq!(
        edges[at("top", "a")],
        r#"[{"kinds":["include","call"],"module":"leaf"}]"#
    );
    assert_eq!(cycles[at("x", "c")], "");
    assert_eq!(edges[at("x", "c")], "");
}
